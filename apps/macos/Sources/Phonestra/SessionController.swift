import AppKit
import PhonestraKit

/// Owns the stream source and the session state; the only place that starts and stops sessions.
/// Main thread. Blocking source calls run on a global queue; source callbacks come back through
/// `ListenerBridge`.
@MainActor
final class SessionController {
    enum State: Equatable {
        case idle, connecting, streaming, stopping
    }

    private(set) var state: State = .idle {
        didSet { if state != oldValue { onStateChange?() } }
    }
    /// State, device or frame-rate changes (the menu-bar icon, the shortcut capture).
    var onStateChange: (() -> Void)?
    private let renderer: VideoRenderer
    private let window: MainWindowController
    private let makeSource: () throws -> StreamSource
    /// Keyboard, pointer and clipboard while streaming (D-020).
    let input = InputForwarder()
    /// The current session's input options (from connect until it ends).
    private var inputOptions: InputOptions?

    /// Created on first connect and reused (the core locates adb and repairs settings once).
    private var source: StreamSource?
    /// Bumped per connect; callbacks and completions of older sessions are ignored.
    private var generation = 0
    private var cancelRequested = false
    private var stopWaiters: [() -> Void] = []
    /// Background `source.stop()` calls that haven't returned. The core's stop restores the
    /// phone's settings *after* it has delivered `onEnded`, so quit/disconnect waiters wait for
    /// these, not for `onEnded` (otherwise a quit could exit mid-restore).
    private var stopsInFlight = 0

    private var statsTimer: Timer?
    private var subtitleSampler = RateSampler()
    private var logSampler = RateSampler()
    private var ticks = 0
    static let statsLogInterval = 5 // seconds

    init(renderer: VideoRenderer, window: MainWindowController, makeSource: @escaping () throws -> StreamSource) {
        self.renderer = renderer
        self.window = window
        self.makeSource = makeSource
        window.videoInput = input
        input.switcherUI = window
        window.onSwitcherChoice = { [weak self] index in self?.input.chooseWindow(at: index) }
        window.onDropFiles = { [weak self] urls in self?.pushFiles(urls) }
        renderer.onNeedsKeyFrame = { [weak self] in
            onMainRunLoop {
                guard let self, self.state == .streaming, let source = self.source else { return }
                DispatchQueue.global(qos: .userInitiated).async { source.requestKeyFrame() }
            }
        }
    }

    var fileSource: FileStreamSource? { source as? FileStreamSource }
    /// The current session's bridge (debug: corrupt frames from any source).
    private(set) var bridge: ListenerBridge?
    /// Phase 4d: the current session's sound, when Settings.playSound.
    private var audioPlayer: AudioPlayer?

    // MARK: - Connect / disconnect

    /// `userInitiated: false` (launch): "no phone" stays a quiet placeholder instead of an alert.
    /// `transport`: `.auto` is USB if plugged in, else Wi-Fi. Windows kept from a lost or
    /// switched session are restored (D-023).
    func connect(userInitiated: Bool, transport: ConnectOptions.Transport = .auto, deviceId: String? = nil) {
        guard state == .idle else { return }
        if userInitiated { autoConnect.wifiPaused = false }
        generation += 1
        let gen = generation
        cancelRequested = false
        state = .connecting
        if reconnectDeadline != nil {
            window.showConnecting(Self.reconnectingText, action: { [weak self] in self?.cancelReconnect() })
        } else {
            window.showConnecting()
        }
        let preset = Settings.preset
        let options = input.sessionOptions()
        inputOptions = options
        // Windows kept from the last session belong to its phone: reconnect to that one.
        let phone = deviceId ?? (keptWindows.isEmpty && reconnectDeadline == nil ? nil : lastDeviceId)
        // DeX windows come back only on a DeX desktop. The phone's own screen leaves them where
        // they are (D-027) and they wait for the next DeX session, so DeX → phone → DeX keeps them.
        let restore = Settings.screenMode == .desktop ? keptWindows : []
        restoreRequested = restore
        let connection = ConnectOptions(transport: transport, wifiBitRateMbps: Settings.wifiBitRateMbps, restoreTasks: restore, deviceId: phone,
                                        sound: Settings.playSound, screen: Settings.screenMode)
        // ⌥Tab: Phonestra's switcher for DeX windows; on the phone's screen it goes to the phone
        // (Android's own Alt+Tab).
        input.switcherEnabled = connection.screen == .desktop
        if !restore.isEmpty {
            Log.shared.info("restoring \(restore.count) window(s) from the last session", tag: "session")
        } else if !keptWindows.isEmpty {
            Log.shared.info("\(keptWindows.count) DeX window(s) wait for the next DeX session (showing the phone's screen)", tag: "session")
        }
        audioPlayer?.stop()
        let player = connection.sound ? AudioPlayer() : nil
        audioPlayer = player
        let bridge = ListenerBridge(renderer: renderer, audio: player) { [weak self] event in
            // Ordered hops to the main thread (a Task per event would not keep the order).
            onMainRunLoop { self?.handle(event, generation: gen) }
        }
        self.bridge = bridge
        let existing = source
        let makeSource = makeSource
        Log.shared.info("connecting (preset \(preset))", tag: "session")
        DispatchQueue.global(qos: .userInitiated).async {
            var created: StreamSource? = existing
            let result: Result<Void, Error> = Result {
                let source = try existing ?? makeSource()
                created = source
                try source.start(preset: preset, input: options, connection: connection, listener: bridge)
            }
            onMainRunLoop { self.started(result, source: created, generation: gen, userInitiated: userInitiated) }
        }
    }

    /// Stops the session (off the main thread); `completion` runs once it has ended. `byUser`:
    /// the phone's Wi-Fi coming back later doesn't reconnect by itself (D-023).
    func disconnect(byUser: Bool = false, completion: (() -> Void)? = nil) {
        if byUser {
            autoConnect.wifiPaused = true
            if reconnectDeadline != nil { endReconnect() }
        }
        if let completion { stopWaiters.append(completion) }
        switch state {
        case .idle:
            flushStopWaiters()
        case .connecting:
            // start() is still blocking; started() stops the session it returns.
            cancelRequested = true
            state = .stopping
            window.showDisconnecting()
        case .streaming:
            state = .stopping
            input.detach() // no input into a session being torn down
            window.setCapturing(false)
            window.showDisconnecting()
            stopSource(generation: generation)
        case .stopping:
            break
        }
    }

    /// Keyboard ▸ Phone Layout. Saved; a running session switches at once.
    func selectPhoneLayout(_ layout: PhoneLayout) {
        guard layout != Settings.phoneLayout else { return }
        Settings.phoneLayout = layout
        Log.shared.info("phone layout: \(layout.menuTitle)", tag: "session")
        input.setPhoneLayout(layout)
    }

    func selectPreset(_ preset: Preset) {
        guard preset != Settings.preset, Settings.screenMode == .desktop else { return }
        Settings.preset = preset
        Log.shared.info("preset: \(preset)", tag: "session")
        switch state {
        case .streaming:
            guard let source else { return }
            DispatchQueue.global(qos: .userInitiated).async {
                do {
                    try source.setPreset(preset)
                } catch {
                    onMainRunLoop {
                        Log.shared.error("preset switch failed: \(error)", tag: "session")
                        ErrorAlert.present(error, title: "Couldn't switch to \(preset.sizeLabel)", window: self.window.window, retry: nil)
                    }
                }
            }
        case .idle:
            window.setIdlePixels(preset.pixelSize)
        case .connecting, .stopping:
            break // the next session uses it
        }
    }

    // MARK: - Source events

    private func started(_ result: Result<Void, Error>, source created: StreamSource?, generation gen: Int, userInitiated: Bool) {
        if let created { source = created }
        guard gen == generation else { return }
        switch result {
        case .success:
            if cancelRequested {
                Log.shared.info("started after cancel; stopping", tag: "session")
                stopSource(generation: gen)
                return
            }
            // The session may already have ended (onEnded overtook this completion).
            guard state == .connecting else { return }
            currentTransport = source?.transport
            if let transport = currentTransport { audioPlayer?.setTransport(transport) }
            if let id = source?.deviceId {
                if id != lastDeviceId { keptWindows = [] } // another phone: those windows aren't its
                lastDeviceId = id
            }
            let restoring = !restoreRequested.isEmpty
            if restoring { keptWindows = [] }
            restoreRequested = []
            endReconnect()
            state = .streaming
            Log.shared.info("started (\(source?.kind ?? "?")\(currentTransport.map { ", \($0.rawValue)" } ?? ""))", tag: "session")
            if currentTransport == .wifi, let name = deviceName { Settings.wifiPhoneName = name }
            if currentTransport == .usb {
                // Once adb's mDNS had its chance (it connects paired phones within ~2–8 s).
                scheduleOnMain(after: Self.cableWifiDelay) { [weak self] _ in
                    guard let self, gen == self.generation else { return }
                    self.prepareWifiOverCable()
                }
            }
            startStatsTimer()
            if restoring { checkRestore(generation: gen) }
            if let source, let inputOptions {
                input.attach(source, options: inputOptions)
                window.setCapturing(true)
            }
        case .failure(let error):
            Log.shared.error("start failed: \(error)", tag: "session")
            let wasCancelled = cancelRequested
            sessionEnded()
            if case .adbNotFound? = error as? StreamError, SourceFactory.adbOffer != nil, !wasCancelled {
                endReconnect()
                showAdbMissing()
                return
            }
            if reconnectDeadline != nil, !wasCancelled {
                // Still waiting for the phone: the reconnect timer tries again.
                window.showConnecting(Self.reconnectingText, action: { [weak self] in self?.cancelReconnect() })
                return
            }
            window.showMessage(wasCancelled ? MainWindowController.connectHint : Self.message(for: error))
            let quiet = wasCancelled || (!userInitiated && Self.isNoDevice(error))
            if !quiet {
                ErrorAlert.present(error, title: nil, window: window.window) { [weak self] in self?.connect(userInitiated: true) }
            }
        }
    }

    private func handle(_ event: ListenerBridge.Event, generation gen: Int) {
        guard gen == generation else { return }
        switch event {
        case .connected(let name, let displayId):
            Log.shared.info("connected to \(name), display \(displayId)", tag: "session")
            window.setDeviceName(name)
            deviceName = name
            onStateChange?()
        case .config(let codec, let width, let height):
            guard state == .connecting || state == .streaming else { return }
            window.setVideoSize(width: width, height: height)
            window.showVideo()
            videoSize = (width, height)
            Log.shared.info("window follows video \(codec.rawValue) \(width)×\(height)", tag: "ui")
        case .configFailed(let message):
            Log.shared.error("config rejected: \(message)", tag: "video")
        case .clipboard(let text):
            input.receivedClipboard(text)
        case .clipboardImage(let image):
            input.receivedClipboardImage(image)
        case .audioUnavailable(let reason):
            Log.shared.warn("no sound this session: \(reason)", tag: "audio")
        case .ended(let reason):
            Log.shared.info("ended (\(reason))", tag: "session")
            guard state != .idle else { return }
            // Ended by the phone side (cable pulled, server gone): still run the core's stop so it
            // restores what it can and releases the session. Idempotent in the core.
            let endedByPhone = state == .streaming
            let lost = currentTransport
            sessionEnded()
            // Keep the windows (they move to the phone's own display) for the next session.
            if endedByPhone { stopSource(generation: generation, keepWindows: true) }
            switch reason {
            case EndReason.stopped:
                window.showMessage(MainWindowController.connectHint)
            case EndReason.disconnected where endedByPhone && lost == .wifi:
                beginReconnect()
            case EndReason.disconnected where endedByPhone && lost == .usb && phoneReady(over: .wifi):
                window.showMessage("The USB cable was unplugged. Your windows are kept.", button: "Continue over Wi-Fi") { [weak self] in
                    self?.connect(userInitiated: true, transport: .only(.wifi))
                }
            case EndReason.disconnected:
                window.showMessage("The phone disconnected.\n" + MainWindowController.connectHint)
            default:
                window.showMessage("The session ended: \(reason)")
                ErrorAlert.present(StreamError.failed(message: reason), title: "The session ended", window: window.window) { [weak self] in
                    self?.connect(userInitiated: true)
                }
            }
        }
    }

    /// `keepWindows`: the session ended by itself; keep its windows for the next one (D-023).
    private func stopSource(generation gen: Int, keepWindows: Bool = false) {
        guard let source else {
            sessionEnded()
            return
        }
        Log.shared.info("stopping\(keepWindows ? " (keeping windows)" : "")", tag: "session")
        stopsInFlight += 1
        DispatchQueue.global(qos: .userInitiated).async {
            // Blocks up to ~3.5 s; onEnded arrives before it returns.
            let kept = keepWindows ? source.stopKeepingWindows() : { source.stop(); return [Int32]() }()
            onMainRunLoop {
                if !kept.isEmpty {
                    self.keptWindows = kept
                    Log.shared.info("kept \(kept.count) window(s) for the next session", tag: "session")
                }
                self.stopsInFlight -= 1
                Log.shared.info("stop finished", tag: "session")
                // Normally onEnded already got us here; this covers a source that didn't call it.
                if gen == self.generation, self.state != .idle {
                    self.sessionEnded()
                    self.window.showMessage(MainWindowController.connectHint)
                }
                if self.stopsInFlight == 0 { self.flushStopWaiters() }
            }
        }
    }

    private func sessionEnded() {
        currentTransport = nil
        window.hideBanner()
        deviceName = nil
        videoSize = nil
        fps = nil
        kbps = nil
        state = .idle
        cancelRequested = false
        input.detach()
        inputOptions = nil
        window.setCapturing(false)
        stopStatsTimer()
        audioPlayer?.stop()
        audioPlayer = nil
        renderer.clear()
        window.reset(idlePixels: Settings.preset.pixelSize)
        if stopsInFlight == 0 { flushStopWaiters() }
    }

    private func flushStopWaiters() {
        let waiters = stopWaiters
        stopWaiters = []
        waiters.forEach { $0() }
    }

    // MARK: - Wi-Fi (Phase 4b, D-023)

    /// The running session's transport.
    private(set) var currentTransport: PhoneTransport?
    /// Root tasks of a lost or switched session, restored by the next DeX connect.
    private var keptWindows: [Int32] = []
    /// What the connect in progress asked the core to restore (empty on the phone's screen).
    private var restoreRequested: [Int32] = []
    /// While set, a Wi-Fi drop is being recovered (every 3 s until then).
    private var reconnectDeadline: TimeInterval?
    private var reconnectTimer: Timer?
    private var usbOfferShown = false
    private var lastDevices: [PhoneDevice] = []
    static let reconnectSeconds: TimeInterval = 120
    static let reconnectingText = "The Wi-Fi connection dropped.\nReconnecting… Your windows are kept."

    func phoneReady(over transport: PhoneTransport) -> Bool {
        lastDevices.contains { $0.isReady(over: transport) }
    }

    private func beginReconnect() {
        Log.shared.info("Wi-Fi dropped: reconnecting for up to \(Int(Self.reconnectSeconds)) s", tag: "session")
        reconnectDeadline = ProcessInfo.processInfo.systemUptime + Self.reconnectSeconds
        window.showConnecting(Self.reconnectingText, action: { [weak self] in self?.cancelReconnect() })
        reconnectTimer?.invalidate()
        reconnectTimer = scheduleOnMain(after: 3, repeats: true) { [weak self] _ in self?.tryReconnect() }
    }

    private func tryReconnect() {
        guard let deadline = reconnectDeadline else { return }
        if ProcessInfo.processInfo.systemUptime > deadline {
            Log.shared.warn("Wi-Fi reconnect gave up", tag: "session")
            endReconnect()
            if state == .idle { window.showMessage("Couldn't reconnect.\n" + wifiHint) }
            return
        }
        // Only when adb has the phone back (mDNS re-adds Wi-Fi 1.4–8 s after it returns), or the
        // phone answers at its last address (a network without announcements, D-026).
        guard state == .idle, stopsInFlight == 0 else { return }
        guard phoneReady(over: .usb) || phoneReady(over: .wifi) else {
            tryRememberedAddress()
            return
        }
        connect(userInitiated: false)
    }

    private var rememberedTryRunning = false
    private var rememberedTriedAt: TimeInterval = 0

    /// One short probe of the phone's last `ip:port` (never a scan), at most every 6 s. If the
    /// phone is there, adb connects it, the watcher reports it, and the reconnect goes ahead.
    private func tryRememberedAddress() {
        let now = ProcessInfo.processInfo.systemUptime
        guard !rememberedTryRunning, now - rememberedTriedAt >= 6, let reacher = SourceFactory.makeReacher() else { return }
        rememberedTryRunning = true
        rememberedTriedAt = now
        let id = lastDeviceId
        DispatchQueue.global(qos: .utility).async {
            let reached = reacher.reconnectRemembered(deviceId: id)
            onMainRunLoop {
                self.rememberedTryRunning = false
                if reached != nil { Log.shared.info("the phone answered at its last address", tag: "session") }
            }
        }
    }

    // MARK: - Wi-Fi through the cable (D-026)

    /// Seconds into a USB session before looking: adb's own mDNS goes first.
    static let cableWifiDelay: TimeInterval = 8
    private var cablePreparedFor = -1
    private var cablePreparing = false

    /// On USB, if adb has no Wi-Fi link to the phone (its announcements don't reach this Mac),
    /// connect Wireless debugging through the cable, with the port the phone reports, so that
    /// unplugging continues over Wi-Fi. Once per session, quietly; nothing happens if Wireless
    /// debugging is off. `force` (dev action): now, even if done already.
    func prepareWifiOverCable(force: Bool = false) {
        guard state == .streaming, currentTransport == .usb, let id = source?.deviceId else { return }
        guard force || (cablePreparedFor != generation && !phoneReady(over: .wifi)) else { return }
        guard !cablePreparing, let reacher = SourceFactory.makeReacher() else { return }
        cablePreparedFor = generation
        cablePreparing = true
        DispatchQueue.global(qos: .utility).async {
            let result = Result { try reacher.connectOverCable(deviceId: id) }
            onMainRunLoop {
                self.cablePreparing = false
                switch result {
                case .success(let serial?): Log.shared.info("Wi-Fi ready through the cable (\(serial))", tag: "session")
                case .success(nil): Log.shared.info("Wi-Fi through the cable: Wireless debugging is off", tag: "session")
                case .failure(let error): Log.shared.warn("Wi-Fi through the cable: \(error)", tag: "session")
                }
            }
        }
    }

    /// The core brings the kept windows back in the background (~1–3 s); say so if some are gone.
    private func checkRestore(generation gen: Int, attempt: Int = 0) {
        _ = scheduleOnMain(after: 1.5) { [weak self] _ in
            guard let self, gen == self.generation, self.state == .streaming, let source = self.source else { return }
            guard let result = source.windowRestore() else {
                if attempt < 8 { self.checkRestore(generation: gen, attempt: attempt + 1) }
                return
            }
            Log.shared.info("windows back: \(result.back) of \(result.requested), \(result.closed) closed meanwhile, \(result.stayed) left on the phone's screen", tag: "session")
            if let notice = result.notice { self.window.showNotice(notice, seconds: 8) }
        }
    }

    private func cancelReconnect() {
        Log.shared.info("reconnect cancelled", tag: "session")
        endReconnect()
        autoConnect.wifiPaused = true
        switch state {
        case .connecting: disconnect()
        case .idle: window.showMessage(MainWindowController.connectHint)
        default: break
        }
    }

    private func endReconnect() {
        reconnectDeadline = nil
        reconnectTimer?.invalidate()
        reconnectTimer = nil
    }

    /// Stops the session keeping its windows and connects again over `transport` (a switch, or
    /// a new Wi-Fi bit rate).
    func reconnect(over transport: PhoneTransport) {
        guard state == .streaming, let source else { return }
        Log.shared.info("reconnecting over \(transport.rawValue), keeping windows", tag: "session")
        let gen = generation
        state = .stopping
        input.detach()
        window.setCapturing(false)
        window.showDisconnecting(currentTransport == transport ? "Reconnecting…" : "Switching to \(transport.rawValue)…")
        stopsInFlight += 1
        DispatchQueue.global(qos: .userInitiated).async {
            let kept = source.stopKeepingWindows()
            onMainRunLoop {
                self.stopsInFlight -= 1
                // A phone-screen session keeps nothing: don't let it drop DeX windows still waiting.
                if !kept.isEmpty { self.keptWindows = kept }
                if gen == self.generation, self.state != .idle { self.sessionEnded() }
                if self.stopsInFlight == 0 { self.flushStopWaiters() }
                self.connect(userInitiated: true, transport: .only(transport))
            }
        }
    }

    /// Quality ▸ Wi-Fi Bit Rate: saved; a Wi-Fi session reconnects with it (windows kept).
    func setWifiBitRate(_ mbps: Int) {
        guard mbps != Settings.wifiBitRateMbps else { return }
        Settings.wifiBitRateMbps = mbps
        Log.shared.info("Wi-Fi bit rate: \(mbps) Mbit/s", tag: "session")
        if state == .streaming, currentTransport == .wifi { reconnect(over: .wifi) }
    }

    private var wifiHint: String {
        let name = Settings.wifiPhoneName ?? "your phone"
        return "Plug \(name) in with USB, or turn on Wireless debugging: on the phone, Settings › Developer options › Wireless debugging (same Wi-Fi as this Mac)."
    }

    // MARK: - Phones on Wi-Fi (D-024)

    /// The phone of the last session that started (`ro.serialno`): reconnects and transport
    /// switches go back to it.
    private var lastDeviceId: String?

    /// The running session's phone.
    var sessionDeviceId: String? { state == .streaming ? source?.deviceId : nil }

    /// The scanner's Connect buttons work now (not halfway through a connect or stop).
    var canSwitchPhones: Bool { state == .idle || state == .streaming }

    /// Phones on Wi-Fi ▸ Connect: this phone over Wi-Fi. The same phone on USB switches (windows
    /// kept); another phone's session ends first. A paired phone adb hasn't connected yet is
    /// connected by the core (`connectWifiPhone`).
    func connectOverWifi(deviceId: String) {
        switch state {
        case .idle:
            connect(userInitiated: true, transport: .only(.wifi), deviceId: deviceId)
        case .streaming where source?.deviceId == deviceId:
            if currentTransport != .wifi { reconnect(over: .wifi) }
        case .streaming:
            Log.shared.info("switching to another phone", tag: "session")
            disconnect { [weak self] in self?.connect(userInitiated: true, transport: .only(.wifi), deviceId: deviceId) }
        case .connecting, .stopping:
            break
        }
    }

    // MARK: - adb from Google (D-024)

    /// Runs after a downloaded adb is installed (the app starts its device watcher).
    var onAdbInstalled: (() -> Void)?
    private var adbDownloader: AdbDownloader?

    private func showAdbMissing() {
        window.showMessage("Phonestra talks to the phone through adb, Android's debugging tool, and it isn't on this Mac.",
                           button: "Download adb…") { [weak self] in self?.downloadAdb() }
    }

    /// `confirmed`: skip the question (dev action `downloadAdb`).
    func downloadAdb(confirmed: Bool = false) {
        guard adbDownloader == nil else { return }
        let cancel: () -> Void = { [weak self] in self?.adbDownloader?.cancel() }
        adbDownloader = AdbDownloader.confirmAndStart(
            confirmed: confirmed,
            progress: { [weak self] fraction in
                self?.window.showConnecting(String(format: "Downloading adb from Google… %.0f%%", fraction * 100), action: cancel)
            },
            completion: { [weak self] result in
                guard let self else { return }
                adbDownloader = nil
                switch result {
                case .success:
                    window.showConnecting("adb is installed. Looking for the phone…")
                    onAdbInstalled?()
                case .failure(let error) where error is CancellationError:
                    showAdbMissing()
                case .failure(let error):
                    let message = (error as? StreamError)?.message ?? error.localizedDescription
                    window.showMessage("Couldn't download adb: \(message)", button: "Try Again") { [weak self] in self?.downloadAdb() }
                }
            })
        if adbDownloader != nil { window.showConnecting("Downloading adb from Google…", action: cancel) }
    }

    // MARK: - Phones (D-022)

    private var autoConnect = AutoConnect()
    private(set) var deviceSummary: AutoConnect.Summary = .noPhone
    private var deviceName: String?
    private var videoSize: (width: Int, height: Int)?
    private var fps: Double?
    private var kbps: Double?

    /// The core's device watcher reported (plug-in, unplug, authorisation).
    func devicesChanged(_ devices: [PhoneDevice]) {
        let (becameReady, summary) = autoConnect.update(devices)
        let changed = summary != deviceSummary
        deviceSummary = summary
        lastDevices = devices
        if let wifi = devices.first(where: { $0.isReady(over: .wifi) }) { Settings.wifiPhoneName = wifi.name }
        // On Wi-Fi and the cable goes in: offer USB (better latency), once per plug-in.
        if state == .streaming, currentTransport == .wifi, phoneReady(over: .usb) {
            if !usbOfferShown {
                usbOfferShown = true
                window.showBanner("Your phone is plugged in.", button: "Switch to USB") { [weak self] in self?.reconnect(over: .usb) }
            }
        } else if !phoneReady(over: .usb) {
            usbOfferShown = false
            if state == .streaming { window.hideBanner() }
        }
        if changed || becameReady {
            Log.shared.info("phones: \(devices.isEmpty ? "none" : devices.map { "\($0.model ?? "unknown model") (\($0.state))" }.joined(separator: ", "))", tag: "session")
        }
        onStateChange?()
        guard state == .idle else { return }
        if reconnectDeadline != nil {
            tryReconnect()
            return
        }
        if becameReady, Settings.connectAutomatically {
            connect(userInitiated: false)
            return
        }
        guard changed else { return }
        switch summary {
        case .noPhone:
            let text = Settings.wifiPhoneName == nil ? MainWindowController.connectHint : "No phone connected.\n" + wifiHint
            window.showMessage(text, button: "Phones on Wi-Fi…") { [weak self] in
                guard let self else { return }
                PhonesWindowController.show(session: self)
            }
        case .unauthorized: window.showMessage("Tap Allow on the phone's “Allow USB debugging?” prompt.")
        case .offline: window.showMessage("The phone is connected but not answering yet.\nUnlock it, or unplug and plug it in again.")
        case .ready(let name): window.showMessage("\(name) is ready.")
        }
    }

    /// One line for the menu-bar menu.
    var statusLine: String {
        switch state {
        case .streaming:
            var line = "Connected to \(deviceName ?? "the phone")" + (currentTransport.map { " over \($0.rawValue)" } ?? "")
            if let videoSize { line += " · \(videoSize.width)×\(videoSize.height)" }
            if let fps { line += String(format: " · %.0f fps", fps) }
            if currentTransport == .wifi, let kbps { line += String(format: " · %.1f Mbit/s", kbps / 1000) }
            return line
        case .connecting: return "Connecting…"
        case .stopping: return "Disconnecting…"
        case .idle:
            switch deviceSummary {
            case .noPhone: return "No phone connected"
            case .unauthorized: return "Allow USB debugging on the phone"
            case .offline: return "The phone isn't answering"
            case .ready(let name): return "\(name) ready"
            }
        }
    }

    var phoneAvailable: Bool {
        if case .ready = deviceSummary { return true }
        return false
    }

    /// Device ▸ Show DeX Desktop / Show Phone Screen (D-027): saved; a running session reconnects
    /// on the same link. Going to the phone's screen, the DeX windows stay open on the phone.
    func setScreenMode(_ mode: ScreenMode) {
        guard mode != Settings.screenMode else { return }
        Settings.screenMode = mode
        Log.shared.info("show: \(mode == .phone ? "phone screen" : "DeX desktop")", tag: "session")
        if state == .streaming, let transport = currentTransport { reconnect(over: transport) }
    }

    /// Device ▸ Play Phone Sound on This Mac (D-025): saved; a running session reconnects with
    /// it, keeping its windows (the server's audio is chosen at start).
    func setPlaySound(_ on: Bool) {
        Settings.playSound = on
        Log.shared.info("play phone sound on this Mac: \(on ? "on" : "off")", tag: "session")
        if state == .streaming, let transport = currentTransport { reconnect(over: transport) }
    }

    /// Phone screen off while connected: saved; a running session follows at once.
    func setScreenOff(_ on: Bool) {
        Settings.turnScreenOff = on
        Log.shared.info("phone screen off while connected: \(on ? "on" : "off")", tag: "session")
        guard state == .streaming, let source else { return }
        DispatchQueue.global(qos: .userInitiated).async { source.setScreenOff(on) }
    }

    // MARK: - Files (drag and drop, D-022)

    private let pushQueue = DispatchQueue(label: "io.filtri.phonestra.push")

    /// Copies dropped files to the phone's Download folder, one after the other.
    func pushFiles(_ urls: [URL]) {
        guard state == .streaming, let source else { return }
        let files = urls.filter { (try? $0.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true }
        let skipped = urls.count - files.count
        if skipped > 0 { Log.shared.info("drop: \(skipped) folder(s) or special file(s) skipped", tag: "session") }
        guard !files.isEmpty else {
            window.showNotice("Only files can be copied to the phone, not folders.")
            return
        }
        let total = files.count
        window.showNotice(total == 1 ? "Copying “\(files[0].lastPathComponent)” to the phone…" : "Copying \(total) files to the phone…", seconds: 3600)
        pushQueue.async {
            var copied: [String] = []
            var failed: [(String, String)] = []
            for (i, url) in files.enumerated() {
                if total > 1 {
                    onMainRunLoop { self.window.showNotice("Copying \(i + 1) of \(total) to the phone…", seconds: 3600) }
                }
                let started = ProcessInfo.processInfo.systemUptime
                do {
                    let name = try source.pushFile(url)
                    copied.append(name)
                    let ms = Int((ProcessInfo.processInfo.systemUptime - started) * 1000)
                    Log.shared.info("drop: copied a file to Download/\(name) in \(ms) ms", tag: "session")
                } catch {
                    failed.append((url.lastPathComponent, (error as? StreamError)?.message ?? error.localizedDescription))
                    Log.shared.error("drop: copying failed: \(error)", tag: "session")
                }
            }
            onMainRunLoop {
                if failed.isEmpty {
                    self.window.showNotice(copied.count == 1 ? "Copied “\(copied[0])” to Download" : "Copied \(copied.count) files to Download")
                } else {
                    self.window.showNotice("Copied \(copied.count) of \(total) files")
                    let detail = failed.map { "\($0.0): \($0.1)" }.joined(separator: "\n")
                    ErrorAlert.present(StreamError.failed(message: detail), title: "Couldn't copy to the phone", window: self.window.window, retry: nil)
                }
            }
        }
    }

    // MARK: - Stats

    private func startStatsTimer() {
        stopStatsTimer()
        subtitleSampler.reset()
        logSampler.reset()
        ticks = 0
        let now = ProcessInfo.processInfo.systemUptime
        _ = subtitleSampler.sample(renderer.snapshot(), at: now)
        _ = logSampler.sample(renderer.snapshot(resetMax: true), at: now)
        statsTimer = scheduleOnMain(after: 1, repeats: true) { [weak self] _ in self?.tick() }
    }

    private func stopStatsTimer() {
        statsTimer?.invalidate()
        statsTimer = nil
    }

    private func tick() {
        let now = ProcessInfo.processInfo.systemUptime
        if let rates = subtitleSampler.sample(renderer.snapshot(), at: now) {
            window.setSubtitle(WindowTitle.streaming(transport: currentTransport, fps: rates.fps, kbitPerSecond: rates.kbitPerSecond))
            fps = rates.fps
            kbps = rates.kbitPerSecond
        }
        ticks += 1
        guard ticks % Self.statsLogInterval == 0 else { return }
        input.logActivity(seconds: Double(Self.statsLogInterval))
        let stats = renderer.snapshot(resetMax: true)
        if let r = logSampler.sample(stats, at: now) {
            Log.shared.info(String(format: "%.1f fps, %.0f kbit/s, frames %llu (key %llu), dropped %llu, recoveries %llu, onVideoFrame avg %.0f µs max %.0f µs, renderer %@",
                                   r.fps, r.kbitPerSecond, stats.frames, stats.keyFrames, r.dropped, r.recoveries,
                                   r.averageCallbackMicros, Double(stats.maxCallbackNanos) / 1000, renderer.statusDescription),
                            tag: "video")
        }
    }

    // MARK: - Error text

    static func isNoDevice(_ error: Error) -> Bool {
        if case .deviceNotFound = error as? StreamError { return true }
        return false
    }

    static func message(for error: Error) -> String {
        switch error as? StreamError {
        case .adbNotFound?: "adb is not installed. Install it with:\nbrew install --cask android-platform-tools"
        case .deviceUnauthorized?: "Tap Allow on the phone's “Allow USB debugging?” prompt, then connect again."
        case .deviceNotFound?: MainWindowController.connectHint
        default: "Couldn't connect: \((error as? StreamError)?.message ?? error.localizedDescription)"
        }
    }
}

/// Adapts source callbacks (any thread) to the renderer (same thread, synchronously, so frames
/// that follow a config never race its flush) and to main-thread UI events.
final class ListenerBridge: StreamListener, @unchecked Sendable {
    enum Event {
        case connected(String, UInt32)
        case config(VideoCodec, Int, Int)
        case configFailed(String)
        case clipboard(String)
        case clipboardImage(ClipImage)
        case audioUnavailable(String)
        case ended(String)
    }

    private let renderer: VideoRenderer
    /// Phase 4d: the session's sound (nil: off). Audio calls come on the core's audio thread.
    private let audio: AudioPlayer?
    private let post: (Event) -> Void
    private let corruptLock = NSLock()
    private var framesToCorrupt = 0

    /// Debug: garble the next `count` frames (keeping NAL headers) to exercise decode-error
    /// recovery with any source, the phone included.
    func corruptNextFrames(_ count: Int) {
        corruptLock.withLock { framesToCorrupt = count }
    }

    init(renderer: VideoRenderer, audio: AudioPlayer? = nil, post: @escaping (Event) -> Void) {
        self.renderer = renderer
        self.audio = audio
        self.post = post
    }

    func onConnected(deviceName: String, displayId: UInt32) {
        post(.connected(deviceName, displayId))
    }

    func onVideoConfig(codec: VideoCodec, width: Int, height: Int, parameterSets: [Data]) {
        do {
            try renderer.configure(codec: codec, width: width, height: height, parameterSets: parameterSets)
            post(.config(codec, width, height))
        } catch {
            post(.configFailed("\(error)"))
        }
    }

    func onVideoFrame(data: Data, ptsUs: UInt64, keyFrame: Bool) {
        audio?.noteVideo(ptsUs: ptsUs)
        let corrupt = corruptLock.withLock { () -> Bool in
            guard framesToCorrupt > 0 else { return false }
            framesToCorrupt -= 1
            return true
        }
        guard corrupt, let units = NALUnits.split(lengthPrefixed: data) else {
            renderer.enqueue(data: data, ptsUs: ptsUs, keyFrame: keyFrame)
            return
        }
        let noisy = units.map { unit in
            Data(unit.prefix(2)) + Data((2..<max(2, unit.count)).map { _ in UInt8.random(in: 0...255) })
        }
        renderer.enqueue(data: NALUnits.lengthPrefixed(noisy), ptsUs: ptsUs, keyFrame: keyFrame)
    }

    func onClipboard(text: String) {
        post(.clipboard(text))
    }

    func onClipboardImage(mime: String, data: Data) {
        post(.clipboardImage(ClipImage(mime: mime, data: data)))
    }

    func onAudioConfig(codec: String, sampleRate: Int, channels: Int, config: Data) {
        guard let audio else { return }
        do {
            try audio.configure(codec: codec, sampleRate: sampleRate, channels: channels, config: config)
        } catch {
            post(.audioUnavailable("\(error)"))
        }
    }

    func onAudioPacket(data: Data, ptsUs: UInt64) {
        audio?.push(packet: data, ptsUs: ptsUs)
    }

    func onAudioUnavailable(reason: String) {
        post(.audioUnavailable(reason))
    }

    func onEnded(reason: String) {
        post(.ended(reason))
    }
}
