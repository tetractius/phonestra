import Foundation

/// Cumulative counters of the video path, kept by the renderer.
public struct StreamStats: Sendable, Equatable {
    public var frames: UInt64 = 0
    public var keyFrames: UInt64 = 0
    public var bytes: UInt64 = 0
    /// Frames dropped while waiting for a key frame (after a config or a renderer failure).
    public var dropped: UInt64 = 0
    /// Renderer failures recovered by flushing (status failed / requiresFlushToResumeDecoding).
    public var recoveries: UInt64 = 0
    public var configs: UInt64 = 0
    /// Time spent inside `onVideoFrame` (sample buffer creation + enqueue), for D-019's "measure
    /// the call".
    public var callbackNanos: UInt64 = 0
    public var maxCallbackNanos: UInt64 = 0

    public init() {}
}

/// Rates between two `StreamStats` snapshots.
public struct StreamRates: Sendable, Equatable {
    public var fps: Double
    public var kbitPerSecond: Double
    public var dropped: UInt64
    public var recoveries: UInt64
    public var averageCallbackMicros: Double
}

/// Turns periodic snapshots into rates.
public struct RateSampler {
    private var last: (stats: StreamStats, time: TimeInterval)?

    public init() {}

    public mutating func reset() { last = nil }

    /// Rates since the previous sample, or nil for the first one (or a clock that didn't advance).
    public mutating func sample(_ stats: StreamStats, at time: TimeInterval) -> StreamRates? {
        defer { last = (stats, time) }
        guard let last, time > last.time, stats.frames >= last.stats.frames else { return nil }
        let seconds = time - last.time
        let frames = stats.frames - last.stats.frames
        return StreamRates(
            fps: Double(frames) / seconds,
            kbitPerSecond: Double(stats.bytes - last.stats.bytes) * 8 / 1000 / seconds,
            dropped: stats.dropped - last.stats.dropped,
            recoveries: stats.recoveries - last.stats.recoveries,
            averageCallbackMicros: frames == 0 ? 0 : Double(stats.callbackNanos - last.stats.callbackNanos) / Double(frames) / 1000)
    }
}
