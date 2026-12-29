import Foundation

/// Video codecs the core can deliver (`FfiCodec`).
public enum VideoCodec: String, Sendable {
    case h264 = "H.264"
    case h265 = "H.265"
}

/// Receives a stream. Mirrors the core's `SessionListener` (crates/phonestra-ffi/src/lib.rs) so the
/// app runs the same code path for the phone (CoreStreamSource) and for a recording
/// (FileStreamSource).
///
/// Threading contract (same as the core's): calls arrive on a thread of the source, in order.
/// Video callbacks hand the data to the decoder and return; no UI work inside them.
public protocol StreamListener: AnyObject, Sendable {
    func onConnected(deviceName: String, displayId: UInt32)
    /// (Re)configure the decoder. Comes before the first frame and after every size change.
    /// `parameterSets`: H.264 [SPS, PPS], H.265 [VPS, SPS, PPS], without start codes.
    func onVideoConfig(codec: VideoCodec, width: Int, height: Int, parameterSets: [Data])
    /// One access unit as 4-byte big-endian length-prefixed NAL units (AVCC/HVCC sample format).
    func onVideoFrame(data: Data, ptsUs: UInt64, keyFrame: Bool)
    /// The phone's clipboard text changed (Phase 2): put it on the Mac pasteboard, don't echo it.
    func onClipboard(text: String)
    /// The phone's clipboard now holds an image (Phase 3): put it on the Mac pasteboard.
    func onClipboardImage(mime: String, data: Data)
    /// Phase 4d: the audio decoder's setup (`codec` "opus"; `config` the 19-byte OpusHead), before
    /// any packet. Audio calls arrive on their own thread, concurrently with video calls.
    func onAudioConfig(codec: String, sampleRate: Int, channels: Int, config: Data)
    /// About 20 ms of sound; `ptsUs` is on the same phone clock as video frames. Nothing arrives
    /// while the phone is silent.
    func onAudioPacket(data: Data, ptsUs: UInt64)
    /// No sound this session (the video goes on).
    func onAudioUnavailable(reason: String)
    /// Last call, exactly once. `reason`: `EndReason.stopped`, `EndReason.disconnected`, or an
    /// error text.
    func onEnded(reason: String)
}

extension StreamListener {
    public func onClipboard(text: String) {}
    public func onClipboardImage(mime: String, data: Data) {}
    public func onAudioConfig(codec: String, sampleRate: Int, channels: Int, config: Data) {}
    public func onAudioPacket(data: Data, ptsUs: UInt64) {}
    public func onAudioUnavailable(reason: String) {}
}

public enum EndReason {
    public static let stopped = "stopped"
    public static let disconnected = "disconnected"
}

/// The core's `FfiError` variants, so the app can pick the alert's advice.
public enum StreamError: Error, Equatable, CustomStringConvertible {
    case adbNotFound(message: String)
    case deviceUnauthorized(message: String)
    case deviceNotFound(message: String)
    case failed(message: String)

    public var message: String {
        switch self {
        case .adbNotFound(let m), .deviceUnauthorized(let m), .deviceNotFound(let m), .failed(let m): m
        }
    }

    public var description: String { message }
}

/// Something that produces a stream: the phone through the core, or a file in development.
///
/// `start`, `setPreset` and `stop` may block (adb round trips, server shutdown): call them off the
/// main thread. They throw `StreamError`.
public protocol StreamSource: AnyObject, Sendable {
    /// For logs: "core", "file".
    var kind: String { get }
    /// Starts streaming to `listener`; returns once the session runs (callbacks may already have
    /// started). Throws if no session could be started; `onEnded` is then never called.
    /// `connection`: transport, Wi-Fi bit rate and windows to restore (Phase 4b, D-023).
    func start(preset: Preset, input: InputOptions, connection: ConnectOptions, listener: StreamListener) throws
    /// The running (or last) session's transport; nil for sources without a phone.
    var transport: PhoneTransport? { get }
    /// The running (or last) session's phone (`ro.serialno`); nil for sources without a phone.
    var deviceId: String? { get }
    /// Stops like `stop()` but leaves the phone's windows alive (they move to the phone's own
    /// display) and returns their tasks, for the next session's `restoreTasks`. Also after the
    /// session ended by itself (Wi-Fi drop, cable pulled).
    func stopKeepingWindows() -> [Int32]
    /// The restore asked for with `ConnectOptions.restoreTasks`, once it has finished (nil
    /// before, or when none was asked for).
    func windowRestore() -> WindowRestore?
    /// Live preset switch (D-012). A new `onVideoConfig` follows.
    func setPreset(_ preset: Preset) throws
    /// Stops the session; `onEnded(reason: "stopped")` has been delivered when it returns.
    /// Does nothing when no session runs.
    func stop()
    /// Ask for a fresh key frame after a decode error (the core sends RESET_VIDEO; a new
    /// `onVideoConfig` and a key frame follow). Cheap, non-blocking. Sources that can't, ignore it.
    func requestKeyFrame()

    // MARK: Phase 2 input (D-020)
    //
    // Called on the main thread as events arrive; must not block (the core source queues them).
    // No-ops while no session runs. Positions are normalised to the video picture (0..1, origin
    // top-left). Sources without a phone (the file source) ignore them.

    func key(_ event: KeyEvent)
    /// Release every held key and mouse button (the window lost focus).
    func releaseInput()
    func mouseMove(x: Float, y: Float)
    func mouseButton(_ button: MouseButton, down: Bool, x: Float, y: Float)
    /// `dx`, `dy` in wheel notches; positive `dy` scrolls up, positive `dx` scrolls right.
    func scroll(x: Float, y: Float, dx: Float, dy: Float)
    /// The Mac pasteboard's text changed.
    func setClipboard(_ text: String)
    /// The Mac pasteboard now holds an image (Phase 3). The core source blocks its input queue
    /// until the phone has the image, so a ⌘V sent right after pastes it.
    func setClipboardImage(_ image: ClipImage)
    /// Live change of the phone layout or modifier map.
    func setKeyboardConfig(_ config: KeyboardConfig)

    // MARK: Phase 4 (D-022)

    /// The phone's windows on our display, front first, with app names and icons. Blocks (adb
    /// and the phone helper, ~0.1–0.5 s): call off the main thread.
    func windows() throws -> [PhoneWindow]
    /// Bring `window` to the front. Queued, non-blocking.
    func activateWindow(_ window: PhoneWindow)
    /// The app used ⌘ for its own shortcut (⌘Tab): ⌘'s release must not open the app drawer.
    func cancelCommandTap()
    /// Copies a file into the phone's Download folder and has the media scanner index it.
    /// Returns the name it got there (a clash gets " (2)"). Blocks: call off the main thread.
    func pushFile(_ url: URL) throws -> String
    /// Turn the phone's own screen off (or back on) while the session runs.
    func setScreenOff(_ on: Bool)
}

extension StreamSource {
    public func requestKeyFrame() {}
    public func key(_ event: KeyEvent) {}
    public func releaseInput() {}
    public func mouseMove(x: Float, y: Float) {}
    public func mouseButton(_ button: MouseButton, down: Bool, x: Float, y: Float) {}
    public func scroll(x: Float, y: Float, dx: Float, dy: Float) {}
    public func setClipboard(_ text: String) {}
    public func setClipboardImage(_ image: ClipImage) {}
    public func setKeyboardConfig(_ config: KeyboardConfig) {}
    public func windows() throws -> [PhoneWindow] { [] }
    public func activateWindow(_ window: PhoneWindow) {}
    public func cancelCommandTap() {}
    public func pushFile(_ url: URL) throws -> String {
        throw StreamError.failed(message: "This source can't copy files to a phone.")
    }
    public func setScreenOff(_ on: Bool) {}
    public var transport: PhoneTransport? { nil }
    public var deviceId: String? { nil }
    public func stopKeepingWindows() -> [Int32] {
        stop()
        return []
    }
    public func windowRestore() -> WindowRestore? { nil }
}

/// What bringing back the previous session's windows did (Phase 4b, D-023).
public struct WindowRestore: Equatable, Sendable {
    public var requested: Int
    /// On the new display again (by DeX itself or moved by the core).
    public var back: Int
    /// Closed on the phone meanwhile (the core's `gone`).
    public var closed: Int
    /// Still open, but on the phone's own screen: they couldn't be moved (the core's `failed`).
    public var stayed: Int

    public init(requested: Int, back: Int, closed: Int, stayed: Int) {
        self.requested = requested
        self.back = back
        self.closed = closed
        self.stayed = stayed
    }

    /// For a notice when windows didn't come back; nil when all did.
    public var notice: String? {
        var parts: [String] = []
        if closed > 0 {
            parts.append(closed == 1 ? "1 window closed on the phone while it was disconnected."
                                     : "\(closed) windows closed on the phone while it was disconnected.")
        }
        if stayed > 0 {
            parts.append(stayed == 1 ? "1 window stayed on the phone's screen: open the app again to bring it here."
                                     : "\(stayed) windows stayed on the phone's screen: open the apps again to bring them here.")
        }
        return parts.isEmpty ? nil : parts.joined(separator: " ")
    }
}
