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
    private static let logForwarder = CoreLogForwarder()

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

    func start(preset: Preset, listener: StreamListener) throws {
        let devices: [FfiDevice]
        do { devices = try core.devices() } catch { throw StreamError(core: error) }
        Log.shared.info("devices: \(devices.map { "\($0.model) [\($0.id)] " + $0.endpoints.map { "\($0.transport)=\($0.state)" }.joined(separator: ",") })", tag: "core")

        // Phase 1: the first phone with a usable endpoint (USB is preferred by the core).
        guard let device = devices.first(where: { $0.endpoints.contains { $0.state == "ready" } }) else {
            if let waiting = devices.first(where: { $0.endpoints.contains { $0.state == "unauthorized" } }) {
                throw StreamError.deviceUnauthorized(message: "\(waiting.model) is waiting for you to allow USB debugging.")
            }
            throw StreamError.deviceNotFound(message: devices.isEmpty ? "No phone is connected." : "No phone is ready (\(devices.map(\.model).joined(separator: ", "))).")
        }
        let options = FfiSessionOptions(preset: FfiPreset(preset), codec: .h265, bitRate: 8_000_000, maxFps: 0, jitterBufferMs: 0)
        do {
            let session = try core.startSession(deviceId: device.id, options: options, listener: ListenerAdapter(listener))
            lock.withLock { self.session = session }
        } catch {
            throw StreamError(core: error)
        }
    }

    func setPreset(_ preset: Preset) throws {
        guard let session = lock.withLock({ session }) else { return }
        do { try session.setPreset(preset: FfiPreset(preset)) } catch { throw StreamError(core: error) }
    }

    func requestKeyFrame() {
        guard let session = lock.withLock({ session }) else { return }
        do { try session.requestKeyFrame() } catch { Log.shared.warn("key frame request: \(error)", tag: "core") }
    }

    func stop() {
        let session = lock.withLock { () -> FfiSession? in
            defer { self.session = nil }
            return self.session
        }
        session?.stop()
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
