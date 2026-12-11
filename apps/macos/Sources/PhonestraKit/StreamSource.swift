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
    /// Last call, exactly once. `reason`: `EndReason.stopped`, `EndReason.disconnected`, or an
    /// error text.
    func onEnded(reason: String)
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
    func start(preset: Preset, listener: StreamListener) throws
    /// Live preset switch (D-012). A new `onVideoConfig` follows.
    func setPreset(_ preset: Preset) throws
    /// Stops the session; `onEnded(reason: "stopped")` has been delivered when it returns.
    /// Does nothing when no session runs.
    func stop()
    /// Ask for a fresh key frame after a decode error (the core sends RESET_VIDEO; a new
    /// `onVideoConfig` and a key frame follow). Cheap, non-blocking. Sources that can't, ignore it.
    func requestKeyFrame()
}

extension StreamSource {
    public func requestKeyFrame() {}
}
