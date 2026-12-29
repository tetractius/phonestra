#if PHONESTRA_CORE
// The phone, through the Rust core's UniFFI API (crates/phonestra-ffi/src/lib.rs, D-019).
// Compiled only when Package.swift links the bindings (PHONESTRA_CORE, see Package.swift).
import Foundation
import PhonestraBindings
import PhonestraKit

final class CoreStreamSource: StreamSource, @unchecked Sendable {
    let kind = "core"

    private let core: PhonestraCore
    private let lock = NSLock()
    private var session: FfiSession?
    private var lastTransport: PhoneTransport?
    private var lastDeviceId: String?
    private static let logForwarder = CoreLogForwarder()
    /// Input calls run here, in order, so the main thread never waits on the core (D-020 says
    /// they're cheap; this keeps a stalled control socket from freezing the UI all the same).
    private let inputQueue = DispatchQueue(label: "io.filtri.phonestra.input", qos: .userInteractive)
    /// Failed input calls (inputQueue only), for rate-limited logging.
    private var inputFailures = 0

    /// Blocks (locates adb, repairs leftover phone settings): call off the main thread.
    init(stateDir: URL, bundleResourcesDir: String?) throws {
        setLogListener(listener: Self.logForwarder)
        try FileManager.default.createDirectory(at: stateDir, withIntermediateDirectories: true)
        do {
            core = try PhonestraCore(bundleResourcesDir: bundleResourcesDir, stateDir: stateDir.path)
        } catch {
            throw StreamError(core: error)
        }
        Log.shared.info("core \(coreVersion()): \(core.resourcesDescription())", tag: "core")
        let corePresets = builtinPresets().map { Preset(width: Int($0.width), height: Int($0.height), dpi: Int($0.dpi)) }
        if corePresets != Preset.builtin {
            Log.shared.warn("the core's presets \(corePresets) differ from the app's \(Preset.builtin)", tag: "core")
        }
    }

    func start(preset: Preset, input: InputOptions, connection: ConnectOptions, listener: StreamListener) throws {
        var devices: [FfiDevice]
        do { devices = try core.devices() } catch { throw StreamError(core: error) }
        // Phones on Wi-Fi ▸ Connect for a paired phone adb's mDNS hasn't connected yet (D-024).
        if let id = connection.deviceId, connection.transport == .only(.wifi),
           !devices.contains(where: { $0.id == id && $0.endpoints.contains { $0.transport == .wifi && $0.state == "ready" } }) {
            do {
                try connectWifiPhone(deviceId: id)
                for _ in 0..<10 {
                    devices = (try? core.devices()) ?? devices
                    if devices.contains(where: { $0.id == id && $0.endpoints.contains { $0.transport == .wifi && $0.state == "ready" } }) { break }
                    Thread.sleep(forTimeInterval: 0.3)
                }
            } catch {
                Log.shared.warn("adb connect for \(id): \(error)", tag: "core")
            }
        }
        Log.shared.info("devices: \(devices.map { "\($0.model) [\($0.id)] " + $0.endpoints.map { "\($0.transport)=\($0.state)" }.joined(separator: ",") })", tag: "core")

        // The first phone with a usable endpoint on the wanted transport (the core picks the
        // endpoint: USB first on auto, D-023).
        var wanted: FfiTransport?
        if case .only(let transport) = connection.transport { wanted = FfiTransport(transport) }
        func usable(_ e: FfiEndpoint) -> Bool { e.state == "ready" && (wanted == nil || e.transport == wanted) }
        // No phone the network announced: the paired phone's last address, if it still answers
        // there (D-026; one short probe, never a scan).
        if wanted != .usb, !devices.contains(where: { (connection.deviceId == nil || $0.id == connection.deviceId) && $0.endpoints.contains(where: usable) }),
           let reached = try? core.reconnectRemembered(deviceId: connection.deviceId) {
            Log.shared.info("reached \(reached.model ?? reached.deviceId) at its last address", tag: "core")
            for _ in 0..<10 {
                devices = (try? core.devices()) ?? devices
                if devices.contains(where: { $0.id == reached.deviceId && $0.endpoints.contains(where: usable) }) { break }
                Thread.sleep(forTimeInterval: 0.3)
            }
        }
        if let id = connection.deviceId, !devices.contains(where: { $0.id == id && $0.endpoints.contains(where: usable) }) {
            throw StreamError.deviceNotFound(message: wanted == .wifi
                ? "That phone isn't reachable over Wi-Fi yet. On the phone: Settings › Developer options › Wireless debugging: On, on the same Wi-Fi as this Mac."
                : "That phone isn't connected any more.")
        }
        guard let device = devices.first(where: { (connection.deviceId == nil || $0.id == connection.deviceId) && $0.endpoints.contains(where: usable) }) else {
            if let waiting = devices.first(where: { $0.endpoints.contains { $0.state == "unauthorized" } }) {
                throw StreamError.deviceUnauthorized(message: "\(waiting.model) is waiting for you to allow USB debugging.")
            }
            if wanted == .wifi {
                throw StreamError.deviceNotFound(message: "No phone is reachable over Wi-Fi. On the phone: Settings › Developer options › Wireless debugging: On, on the same Wi-Fi as this Mac.")
            }
            if wanted == .usb {
                throw StreamError.deviceNotFound(message: "No phone is plugged in over USB.")
            }
            throw StreamError.deviceNotFound(message: devices.isEmpty ? "No phone is connected." : "No phone is ready (\(devices.map(\.model).joined(separator: ", "))).")
        }
        // H.265 for the DeX desktop (FINDINGS §3); H.264 for the phone's screen: every Android
        // encoder does it at full size, where some H.265 encoders get the picture shrunk to their
        // limits (the emulator's: 230×512 instead of 1080×2400, FINDINGS §19). D-027.
        let codec: FfiCodec = connection.screen == .phone ? .h264 : .h265
        let options = FfiSessionOptions(preset: FfiPreset(preset), codec: codec, bitRate: 8_000_000, maxFps: 0, jitterBufferMs: 0,
                                        keyboard: FfiKeyboardConfig(input.keyboard), clipboardSync: input.clipboardSync,
                                        imageClipboard: input.imageClipboard, screenOff: input.screenOff,
                                        // The window list feeds the ⌥Tab switcher: DeX windows only (D-027).
                                        appInfo: connection.screen == .desktop,
                                        transport: wanted.map { $0 == .usb ? .usb : .wifi } ?? .auto,
                                        wifiBitRate: UInt32(max(1, connection.wifiBitRateMbps)) * 1_000_000,
                                        wifiJitterBufferMs: nil, keepWindowsOnLoss: true, restoreTasks: connection.restoreTasks,
                                        audio: connection.sound,
                                        screen: connection.screen == .phone ? .phone : .desktop)
        do {
            let session = try core.startSession(deviceId: device.id, options: options, listener: ListenerAdapter(listener))
            let transport = PhoneTransport(session.transport())
            Log.shared.info("session over \(transport.rawValue) (\(session.serial()), \(session.screenMode() == .phone ? "phone screen" : "DeX desktop"), \(session.tunnel()) tunnel, \(session.bitRate() / 1000) kbit/s, buffer \(session.jitterBufferMs()) ms\(connection.sound ? ", sound" : "")\(connection.restoreTasks.isEmpty ? "" : ", restoring \(connection.restoreTasks.count) window(s)"))", tag: "core")
            lock.withLock {
                self.session = session
                self.lastTransport = transport
                self.lastDeviceId = device.id
            }
        } catch {
            throw StreamError(core: error)
        }
    }

    var transport: PhoneTransport? { lock.withLock { lastTransport } }
    var deviceId: String? { lock.withLock { lastDeviceId } }

    /// After a drop or for a transport switch: the windows stay on the phone (D-023).
    func stopKeepingWindows() -> [Int32] {
        let session = lock.withLock { () -> FfiSession? in
            defer { self.session = nil }
            return self.session
        }
        guard let session else { return [] }
        return session.stopKeepingWindows()
    }

    /// The restore asked for with `ConnectOptions.restoreTasks`, once it has finished.
    func windowRestore() -> WindowRestore? {
        guard let report = lock.withLock({ session })?.lastRestore() else { return nil }
        return WindowRestore(requested: report.requested.count, back: report.restoredByDex.count + report.moved.count,
                             closed: report.gone.count, stayed: report.failed.count)
    }

    func setPreset(_ preset: Preset) throws {
        guard let session = lock.withLock({ session }) else { return }
        do { try session.setPreset(preset: FfiPreset(preset)) } catch { throw StreamError(core: error) }
    }

    func requestKeyFrame() {
        guard let session = lock.withLock({ session }) else { return }
        do { try session.requestKeyFrame() } catch { Log.shared.warn("key frame request: \(error)", tag: "core") }
    }

    // MARK: Input (D-020)

    func key(_ event: KeyEvent) {
        send("key") { try $0.key(event: FfiKeyEvent(event)) }
    }

    func releaseInput() {
        send("release") { try $0.releaseInput() }
    }

    func mouseMove(x: Float, y: Float) {
        send("mouse move") { try $0.mouseMove(x: x, y: y) }
    }

    func mouseButton(_ button: MouseButton, down: Bool, x: Float, y: Float) {
        send("mouse button") { try $0.mouseButton(button: FfiMouseButton(button), down: down, x: x, y: y) }
    }

    func scroll(x: Float, y: Float, dx: Float, dy: Float) {
        send("scroll") { try $0.scroll(x: x, y: y, dx: dx, dy: dy) }
    }

    func setClipboard(_ text: String) {
        send("clipboard") { try $0.setClipboard(text: text) }
    }

    /// On the input queue like keys: the core returns once the phone has the image (≤ 2 s), so a
    /// ⌘V queued right after pastes it (D-021).
    func setClipboardImage(_ image: ClipImage) {
        send("clipboard image") { try $0.setClipboardImage(mime: image.mime, data: image.data) }
    }

    func setKeyboardConfig(_ config: KeyboardConfig) {
        send("keyboard config") { try $0.setKeyboardConfig(config: FfiKeyboardConfig(config)) }
    }

    // MARK: Phase 4 (D-022)

    func windows() throws -> [PhoneWindow] {
        guard let session = lock.withLock({ session }) else { return [] }
        do {
            return try session.windows().map {
                PhoneWindow(taskId: $0.taskId, package: $0.package, component: $0.component, label: $0.label, icon: $0.iconPng)
            }
        } catch {
            throw StreamError(core: error)
        }
    }

    /// Not on the input queue: an adb round trip (~130 ms) mustn't hold up the keys behind it.
    func activateWindow(_ window: PhoneWindow) {
        guard let session = lock.withLock({ session }) else { return }
        let info = FfiWindowInfo(taskId: window.taskId, package: window.package, component: window.component,
                                 label: window.label, iconPng: window.icon)
        DispatchQueue.global(qos: .userInteractive).async {
            do { try session.activateWindow(window: info) } catch { Log.shared.warn("activate window: \(error)", tag: "core") }
        }
    }

    /// On the input queue: it must reach the core before ⌘'s key-up.
    func cancelCommandTap() {
        send("cancel ⌘ tap") { $0.cancelCommandTap() }
    }

    func pushFile(_ url: URL) throws -> String {
        guard let session = lock.withLock({ session }) else { throw StreamError.failed(message: "Not connected.") }
        do { return try session.pushFile(path: url.path) } catch { throw StreamError(core: error) }
    }

    func setScreenOff(_ on: Bool) {
        guard let session = lock.withLock({ session }) else { return }
        do { try session.setScreenOff(off: on) } catch { Log.shared.warn("screen off: \(error)", tag: "core") }
    }

    /// The core's device watcher (`adb track-devices`), on the same core.
    func watchDevices(_ onChange: @escaping @Sendable ([PhoneDevice]) -> Void) throws -> FfiDeviceWatcher {
        do { return try core.watchDevices(listener: DeviceListenerAdapter(onChange)) } catch { throw StreamError(core: error) }
    }

    /// Runs `call` on the input queue against the current session; nothing when none runs.
    private func send(_ what: String, _ call: @escaping (FfiSession) throws -> Void) {
        guard let session = lock.withLock({ session }) else { return }
        inputQueue.async { [self] in
            do {
                try call(session)
            } catch {
                inputFailures += 1
                if inputFailures <= 5 || inputFailures % 500 == 0 {
                    Log.shared.warn("\(what) failed (\(inputFailures) so far): \(error)", tag: "core")
                }
            }
        }
    }

    func stop() {
        let session = lock.withLock { () -> FfiSession? in
            defer { self.session = nil }
            return self.session
        }
        session?.stop()
    }
}

// MARK: Wi-Fi pairing (D-023)

extension CoreStreamSource: WirelessPairing {
    func qrPairingPayload() throws -> (name: String, password: String, qrText: String) {
        do {
            let offer = try core.qrPairingPayload()
            return (offer.serviceName, offer.password, offer.qrText)
        } catch {
            throw StreamError(core: error)
        }
    }

    func findPairingService(name: String?) -> String? {
        do { return try core.findPairingService(name: name) } catch {
            Log.shared.debug("pairing service lookup: \(error)", tag: "core")
            return nil
        }
    }

    func pair(hostPort: String, code: String) throws -> (pairedTo: String, deviceId: String?) {
        do {
            let result = try core.pair(hostPort: hostPort, password: code)
            // The guid is adb-<ro.serialno>-<suffix>.
            let deviceId = result.guid.flatMap { guid -> String? in
                guard guid.hasPrefix("adb-"), let dash = guid.lastIndex(of: "-") else { return nil }
                let id = guid[guid.index(guid.startIndex, offsetBy: 4)..<dash]
                return id.isEmpty ? nil : String(id)
            }
            return (result.pairedTo, deviceId)
        } catch {
            throw StreamError(core: error)
        }
    }
}

// MARK: Phones on Wi-Fi (D-024)

extension CoreStreamSource: WifiScanning {
    func scanWifiPhones() throws -> [WifiPhone] {
        do {
            return try core.scanWifiPhones().map {
                WifiPhone(deviceId: $0.deviceId, hostPort: $0.hostPort, paired: $0.paired, connected: $0.connected,
                          model: $0.model, pairingHostPort: $0.pairingHostPort, announced: $0.announced, lastAddress: $0.lastAddress)
            }
        } catch {
            throw StreamError(core: error)
        }
    }

    func connectWifiPhone(deviceId: String) throws {
        do { _ = try core.connectWifiPhone(deviceId: deviceId) } catch { throw StreamError(core: error) }
    }
}

// MARK: Wi-Fi without announcements (D-026)

extension CoreStreamSource: WifiReaching {
    func rememberedAddress(deviceId: String?) -> RememberedAddress? {
        core.rememberedAddress(deviceId: deviceId).map {
            RememberedAddress(deviceId: $0.deviceId, ip: $0.ip, port: Int($0.port), model: $0.model,
                              seen: Date(timeIntervalSince1970: TimeInterval($0.seen)))
        }
    }

    func connectAddress(_ hostPort: String, expect deviceId: String?) throws -> String {
        do { return try core.connectAddress(hostPort: hostPort, expectDeviceId: deviceId).deviceId } catch { throw StreamError(core: error) }
    }

    func connectOverCable(deviceId: String) throws -> String? {
        do { return try core.connectOverCable(deviceId: deviceId)?.serial } catch { throw StreamError(core: error) }
    }

    func reconnectRemembered(deviceId: String?) -> String? {
        do { return try core.reconnectRemembered(deviceId: deviceId)?.deviceId } catch {
            Log.shared.debug("remembered address: \(error)", tag: "core")
            return nil
        }
    }

    func findByScanning(deviceId: String, progress: @escaping @Sendable (Double) -> Void,
                        cancelled: @escaping @Sendable () -> Bool) throws -> PortScanResult {
        do {
            let result = try core.findByScanning(deviceId: deviceId, listener: ScanProgress(progress: progress, cancelled: cancelled))
            if let found = result.found { return .found(deviceId: found.deviceId) }
            return result.cancelled ? .cancelled : .notFound
        } catch {
            throw StreamError(core: error)
        }
    }
}

/// The core's scan listener, as two closures.
private final class ScanProgress: ScanListener, @unchecked Sendable {
    private let progress: @Sendable (Double) -> Void
    private let cancelled: @Sendable () -> Bool
    private var lastShown = -1.0

    init(progress: @escaping @Sendable (Double) -> Void, cancelled: @escaping @Sendable () -> Bool) {
        self.progress = progress
        self.cancelled = cancelled
    }

    func onProgress(tried: UInt32, total: UInt32) {
        guard total > 0 else { return }
        let fraction = Double(tried) / Double(total)
        // The core calls ~10 times a second, from one thread.
        if fraction - lastShown >= 0.005 || tried == total {
            lastShown = fraction
            progress(fraction)
        }
    }

    func isCancelled() -> Bool { cancelled() }
}

// MARK: adb from Google (D-024)

enum CoreAdbDownload {
    static func offer() -> AdbOffer? {
        platformToolsOffer().map { AdbOffer(version: $0.version, url: URL(string: $0.url)!, sizeBytes: Int64($0.sizeBytes), termsURL: URL(string: $0.termsUrl)!) }
    }

    /// Checks the zip and installs its adb into `stateDir`. Blocks ~1 s.
    static func install(zip: URL, stateDir: URL) throws -> String {
        do { return try installPlatformTools(zipPath: zip.path, stateDir: stateDir.path) } catch { throw StreamError(core: error) }
    }
}

private extension PhoneTransport {
    init(_ transport: FfiTransport) {
        self = transport == .usb ? .usb : .wifi
    }
}

private extension FfiTransport {
    init(_ transport: PhoneTransport) {
        self = transport == .usb ? .usb : .wifi
    }
}

/// The phone list, as the app sees it: one entry per phone, with its USB and Wi-Fi links.
private final class DeviceListenerAdapter: DeviceListener, @unchecked Sendable {
    private let onChange: @Sendable ([PhoneDevice]) -> Void

    init(_ onChange: @escaping @Sendable ([PhoneDevice]) -> Void) { self.onChange = onChange }

    func onDevices(devices: [FfiDevice]) {
        onChange(devices.map { device in
            func link(_ transport: FfiTransport) -> PhoneDevice.Link? {
                let states = device.endpoints.filter { $0.transport == transport }.map(\.state)
                if states.isEmpty { return nil }
                if states.contains("ready") { return .ready }
                if states.contains("unauthorized") { return .unauthorized }
                if states.contains("offline") { return .offline }
                return .other(states[0])
            }
            return PhoneDevice(serial: device.id, model: device.model.isEmpty ? nil : device.model, usb: link(.usb), wifi: link(.wifi))
        })
    }
}

/// Keeps the core's watcher alive (the app holds it as `AnyObject`).
final class CoreDeviceWatcher {
    private let lock = NSLock()
    private var watcher: FfiDeviceWatcher?
    private var stopped = false

    /// Starts in the background (creating the core may block). `onFailure` (main thread): no
    /// watcher (e.g. adb missing); the app then connects once, which explains the problem.
    static func start(onChange: @escaping @Sendable ([PhoneDevice]) -> Void, onFailure: @escaping @MainActor (Error) -> Void) -> CoreDeviceWatcher {
        let me = CoreDeviceWatcher()
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                guard let source = try SourceFactory.make() as? CoreStreamSource else { return }
                let watcher = try source.watchDevices(onChange)
                let keep = me.lock.withLock { () -> Bool in
                    guard !me.stopped else { return false }
                    me.watcher = watcher
                    return true
                }
                if !keep { watcher.stop() }
            } catch {
                Log.shared.warn("device watcher: \(error)", tag: "core")
                DispatchQueue.main.async { MainActor.assumeIsolated { onFailure(error) } }
            }
        }
        return me
    }

    func stop() {
        let watcher = lock.withLock { () -> FfiDeviceWatcher? in
            stopped = true
            defer { self.watcher = nil }
            return self.watcher
        }
        watcher?.stop()
    }
}

/// The core's listener protocol, forwarded to the app's (same calls, Swift-side types).
private final class ListenerAdapter: SessionListener, @unchecked Sendable {
    private let target: StreamListener

    init(_ target: StreamListener) { self.target = target }

    func onConnected(deviceName: String, displayId: UInt32) {
        target.onConnected(deviceName: deviceName, displayId: displayId)
    }

    func onVideoConfig(codec: FfiCodec, width: UInt32, height: UInt32, parameterSets: [Data]) {
        target.onVideoConfig(codec: codec == .h264 ? .h264 : .h265, width: Int(width), height: Int(height), parameterSets: parameterSets)
    }

    func onVideoFrame(data: Data, ptsUs: UInt64, keyFrame: Bool) {
        target.onVideoFrame(data: data, ptsUs: ptsUs, keyFrame: keyFrame)
    }

    func onClipboardImage(mime: String, data: Data) {
        target.onClipboardImage(mime: mime, data: data)
    }

    func onClipboard(text: String) {
        target.onClipboard(text: text)
    }

    func onAudioConfig(codec: String, sampleRate: UInt32, channels: UInt32, config: Data) {
        target.onAudioConfig(codec: codec, sampleRate: Int(sampleRate), channels: Int(channels), config: config)
    }

    func onAudioPacket(data: Data, ptsUs: UInt64) {
        target.onAudioPacket(data: data, ptsUs: ptsUs)
    }

    func onAudioUnavailable(reason: String) {
        target.onAudioUnavailable(reason: reason)
    }

    func onEnded(reason: String) {
        target.onEnded(reason: reason)
    }
}

/// Core log lines go into the app's log file.
private final class CoreLogForwarder: LogListener, @unchecked Sendable {
    func onLog(level: String, message: String) {
        Log.shared.log(Log.Level(word: level), "core", message)
    }
}

private extension FfiPreset {
    init(_ preset: Preset) {
        self.init(width: UInt32(preset.width), height: UInt32(preset.height), dpi: UInt32(preset.dpi))
    }
}

private extension FfiKeyEvent {
    init(_ event: KeyEvent) {
        self.init(code: event.code, down: event.down, repeat: event.isRepeat, text: event.text,
                  shift: event.shift, control: event.control, option: event.option, command: event.command, capsLock: event.capsLock)
    }
}

private extension FfiMouseButton {
    init(_ button: MouseButton) {
        switch button {
        case .left: self = .left
        case .right: self = .right
        case .middle: self = .middle
        case .back: self = .back
        case .forward: self = .forward
        }
    }
}

private extension FfiKeyboardConfig {
    init(_ config: KeyboardConfig) {
        self.init(shape: FfiKeyboardShape(config.shape), phoneLayout: FfiPhoneLayout(config.phoneLayout),
                  command: FfiPhoneModifier(config.command), control: FfiPhoneModifier(config.control), option: FfiPhoneModifier(config.option))
    }
}

private extension FfiKeyboardShape {
    init(_ shape: KeyboardShape) {
        switch shape {
        case .ansi: self = .ansi
        case .iso: self = .iso
        case .jis: self = .jis
        }
    }
}

private extension FfiPhoneLayout {
    init(_ layout: PhoneLayout) {
        switch layout {
        case .englishUK: self = .englishUk
        case .englishUS: self = .englishUs
        }
    }
}

private extension FfiPhoneModifier {
    init(_ modifier: PhoneModifier) {
        switch modifier {
        case .ctrl: self = .ctrl
        case .alt: self = .alt
        case .meta: self = .meta
        case .none: self = .none
        }
    }
}

private extension StreamError {
    init(core error: Error) {
        switch error as? FfiError {
        case .AdbNotFound(let message)?: self = .adbNotFound(message: message)
        case .DeviceUnauthorized(let message)?: self = .deviceUnauthorized(message: message)
        case .DeviceNotFound(let message)?: self = .deviceNotFound(message: message)
        case .Failed(let message)?: self = .failed(message: message)
        case nil: self = .failed(message: error.localizedDescription)
        }
    }
}
#endif
