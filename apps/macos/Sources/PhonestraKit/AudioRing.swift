import Foundation
import os

/// The buffer between the decoder (packets of ~20 ms) and the audio output (Phase 4d). Holds
/// 48 kHz stereo Float32, interleaved, and plays it `targetMs` behind the newest packet:
/// - it starts (and restarts after running dry) only once `targetMs` is buffered;
/// - running dry is an underflow (counted) when sound comes back within `activeWindowMs`: it was
///   late, not over. Running dry because the phone stopped sending (session end, or a phone
///   that sends nothing while silent, PROTOCOL.md §9.2) is a quiet stop;
/// - each underflow after the first 5 s of sound raises the target by 10 ms, up to
///   `maxTargetMs`: a link that needs more buffer gets it (never lowered within a session);
/// - more than `maxExcessMs` over the target (a burst after a stall, the start-up backlog) is
///   skipped at once, back to the target: catching up at 0.5 % would take seconds;
/// - the phone's and the Mac's clocks drift apart, so when the average level stays more than
///   `toleranceMs` off target, it plays 0.5 % faster or slower (linear interpolation, ~9 cents)
///   until it is back. scrcpy's client does the same with a resampler (`C/audio_regulator.c:35-60`).
/// - it remembers the phone pts of what it holds, so the output can tell how late a sound plays
///   compared with the video of the same moment.
///
/// `write` is called on the decoding thread, `read` on the real-time audio thread. Both hold a
/// lock only to copy samples.
public final class AudioRing: @unchecked Sendable {
    public struct Stats: Equatable, Sendable {
        public var framesWritten: Int = 0
        public var framesPlayed: Int = 0
        /// Times the buffer ran dry while packets kept coming, and the silence that filled in.
        public var underflows: Int = 0
        public var underflowFrames: Int = 0
        /// Times it ran dry because the phone went quiet (not a fault).
        public var idleStops: Int = 0
        /// Frames thrown away because the buffer was full.
        public var overflowFrames: Int = 0
        /// Frames skipped to get back to the target after a burst (start-up, after a stall).
        public var skippedFrames: Int = 0
        /// The target after an underflow raised it (ms), if it did since the last snapshot.
        public var raisedTargetMs: Int?
        /// Output frames played faster / slower than real time to follow the clock drift.
        public var fasterFrames: Int = 0
        public var slowerFrames: Int = 0
        /// Sum and count of the buffer level (frames) seen by `read`, for its average.
        public var levelSum: Int = 0
        public var levelSamples: Int = 0
        public var maxLevel: Int = 0

        public var averageLevelMs: Double {
            levelSamples == 0 ? 0 : Double(levelSum) / Double(levelSamples) / 48.0
        }
    }

    public static let sampleRate = 48_000
    public static let channels = 2
    /// Speed change while compensating drift (0.5 %).
    public static let compensation = 0.005

    public private(set) var targetFrames: Int
    public let toleranceFrames: Int
    public let maxExcessFrames: Int
    public let maxTargetFrames: Int
    /// Frames played since the start (not reset by `snapshot`): the 5 s grace before raising.
    private var totalPlayed = 0
    /// Sound back within this time of running dry: that was an underflow.
    public let activeWindowUs: UInt64

    private let lock = OSAllocatedUnfairLock()
    /// `capacityFrames` interleaved stereo frames.
    private let base: UnsafeMutablePointer<Float>
    private let capacityFrames: Int
    private var readIndex = 0 // frames ever read (monotonic); position = index % capacity
    private var writeIndex = 0 // frames ever written
    /// Fractional read position while compensating (0..<1 of a frame).
    private var phase = 0.0
    private var playing = false
    private var lastWriteUs: UInt64 = 0
    /// (first frame index, pts µs) of recent packets, oldest first.
    private var marks: [(index: Int, ptsUs: UInt64)] = []
    /// Level average over the last ~0.5 s of reads, for the drift decision.
    private var recentLevel: Double = 0
    private var speed = 0 // -1 slower, 0, +1 faster
    /// When the buffer ran dry and how many frames it was short then (decided at the next write).
    private var dry: (atUs: UInt64, frames: Int)?
    private var stats = Stats()

    public init(targetMs: Int = 50, maxTargetMs: Int = 150, toleranceMs: Int = 15, maxExcessMs: Int = 60, capacityMs: Int = 1000, activeWindowMs: Int = 100) {
        targetFrames = targetMs * Self.sampleRate / 1000
        maxTargetFrames = max(targetMs, maxTargetMs) * Self.sampleRate / 1000
        toleranceFrames = toleranceMs * Self.sampleRate / 1000
        maxExcessFrames = maxExcessMs * Self.sampleRate / 1000
        capacityFrames = capacityMs * Self.sampleRate / 1000
        activeWindowUs = UInt64(activeWindowMs) * 1000
        base = .allocate(capacity: capacityFrames * Self.channels)
        base.initialize(repeating: 0, count: capacityFrames * Self.channels)
    }

    deinit {
        base.deallocate()
    }

    /// Appends `frames` interleaved stereo frames whose first one is at phone time `ptsUs`.
    /// `nowUs`: the Mac's clock (any monotonic µs; the same one `read` gets).
    public func write(_ samples: UnsafeBufferPointer<Float>, frames: Int, ptsUs: UInt64, nowUs: UInt64) {
        guard frames > 0 else { return }
        lock.withLockUnchecked {
            stats.framesWritten += frames
            lastWriteUs = nowUs
            if let d = dry {
                dry = nil
                if nowUs &- d.atUs <= activeWindowUs {
                    stats.underflows += 1
                    stats.underflowFrames += d.frames
                    if totalPlayed > 5 * Self.sampleRate, targetFrames < maxTargetFrames {
                        targetFrames = min(maxTargetFrames, targetFrames + Self.sampleRate / 100)
                        stats.raisedTargetMs = targetFrames * 1000 / Self.sampleRate
                    }
                } else {
                    stats.idleStops += 1
                }
            }
            // Full: drop the oldest frames to make room (keeps the newest sound).
            let free = capacityFrames - (writeIndex - readIndex)
            if frames > free {
                let drop = frames - free
                readIndex += drop
                stats.overflowFrames += drop
            }
            marks.append((writeIndex, ptsUs))
            if marks.count > 128 { marks.removeFirst(marks.count - 128) }
            for f in 0..<frames {
                let at = ((writeIndex + f) % capacityFrames) * Self.channels
                base[at] = samples[f * Self.channels]
                base[at + 1] = samples[f * Self.channels + 1]
            }
            writeIndex += frames
        }
    }

    public struct ReadResult: Equatable, Sendable {
        /// Nothing but silence came out (nothing buffered, or still filling up).
        public var silent: Bool
        /// Phone pts of the first frame played in this call (nil when silent).
        public var ptsUs: UInt64?
    }

    /// Fills `frames` frames into `left` and `right` (the output's two channels).
    public func read(left: UnsafeMutablePointer<Float>, right: UnsafeMutablePointer<Float>, frames: Int, nowUs: UInt64) -> ReadResult {
        lock.withLockUnchecked {
            var level = writeIndex - readIndex
            stats.levelSum += level
            stats.levelSamples += 1
            stats.maxLevel = max(stats.maxLevel, level)
            if !playing {
                if level >= targetFrames {
                    playing = true
                    // Start exactly at the target: older frames would only add delay.
                    readIndex = writeIndex - targetFrames
                    phase = 0
                    level = targetFrames
                    recentLevel = Double(targetFrames + toleranceFrames / 2)
                } else {
                    silence(left, right, from: 0, to: frames)
                    return ReadResult(silent: true, ptsUs: nil)
                }
            }
            // A burst far over the target: skip to the target at once.
            if level > targetFrames + maxExcessFrames {
                let skip = level - targetFrames
                readIndex += skip
                phase = 0
                level = targetFrames
                stats.skippedFrames += skip
                recentLevel = Double(targetFrames + toleranceFrames / 2)
            }
            // Drift: compare the recent average level with the target.
            let blocks = max(1.0, 0.5 * Double(Self.sampleRate) / Double(frames))
            recentLevel += (Double(level) - recentLevel) / blocks
            let center = Double(targetFrames + toleranceFrames / 2)
            switch speed {
            case 0 where recentLevel > center + Double(toleranceFrames): speed = 1
            case 0 where recentLevel < center - Double(toleranceFrames) && level > 0: speed = -1
            case 1 where recentLevel <= center, -1 where recentLevel >= center: speed = 0
            default: break
            }
            let step = 1.0 + Double(speed) * Self.compensation
            let pts = ptsAt(readIndex)
            var out = 0
            while out < frames {
                // Need frames readIndex and readIndex+1 for interpolation (just one at step 1, phase 0).
                let needed = phase == 0 ? 1 : 2
                if writeIndex - readIndex < needed { break }
                let a = (readIndex % capacityFrames) * Self.channels
                if phase == 0 {
                    left[out] = base[a]
                    right[out] = base[a + 1]
                } else {
                    let b = ((readIndex + 1) % capacityFrames) * Self.channels
                    let t = Float(phase)
                    left[out] = base[a] + (base[b] - base[a]) * t
                    right[out] = base[a + 1] + (base[b + 1] - base[a + 1]) * t
                }
                out += 1
                phase += step
                let whole = Int(phase)
                readIndex += whole
                phase -= Double(whole)
            }
            if speed == 1 { stats.fasterFrames += out } else if speed == -1 { stats.slowerFrames += out }
            stats.framesPlayed += out
            totalPlayed += out
            if out < frames {
                silence(left, right, from: out, to: frames)
                playing = false
                phase = 0
                readIndex = writeIndex
                recentLevel = 0
                speed = 0
                dry = (nowUs, frames - out)
            }
            dropOldMarks()
            return ReadResult(silent: out == 0, ptsUs: out == 0 ? nil : pts)
        }
    }

    /// Frames buffered now.
    public var level: Int {
        lock.withLockUnchecked { writeIndex - readIndex }
    }

    /// Counters since the last call (`reset`) or since the start.
    public func snapshot(reset: Bool = false) -> Stats {
        lock.withLockUnchecked {
            let s = stats
            if reset { stats = Stats() }
            return s
        }
    }

    /// A new target (the transport is known only once the session runs); the level follows.
    public func setTarget(ms: Int) {
        lock.withLockUnchecked { targetFrames = min(maxTargetFrames, ms * Self.sampleRate / 1000) }
    }

    /// Forget everything buffered (e.g. a new stream config).
    public func clear() {
        lock.withLockUnchecked {
            readIndex = writeIndex
            playing = false
            phase = 0
            dry = nil
            marks.removeAll()
            recentLevel = 0
            speed = 0
        }
    }

    // MARK: - Private (lock held)

    private func silence(_ left: UnsafeMutablePointer<Float>, _ right: UnsafeMutablePointer<Float>, from: Int, to: Int) {
        guard to > from else { return }
        (left + from).update(repeating: 0, count: to - from)
        (right + from).update(repeating: 0, count: to - from)
    }

    private func ptsAt(_ index: Int) -> UInt64? {
        guard let mark = marks.last(where: { $0.index <= index }) else { return nil }
        return mark.ptsUs + UInt64((index - mark.index) * 1_000_000 / Self.sampleRate)
    }

    private func dropOldMarks() {
        // Keep the last mark at or before the read position.
        if let keep = marks.lastIndex(where: { $0.index <= readIndex }), keep > 0 {
            marks.removeFirst(keep)
        }
    }
}

/// Phase 4d: how late sound plays compared with the video of the same phone moment. Both
/// streams carry pts on the phone's CLOCK_MONOTONIC (PROTOCOL.md §9.2). The Mac time minus pts is
/// the pipeline's delay plus an unknown, constant clock offset, which cancels in the difference.
/// Video: the smallest (Mac time − pts) at decode over the last two seconds (the least delayed
/// frames; network jitter only adds). Audio: (Mac time the sample is heard − pts).
public final class AVOffset: @unchecked Sendable {
    private let lock = OSAllocatedUnfairLock()
    private var bucketStartUs: UInt64 = 0
    private var currentMin = Int64.max
    private var previousMin = Int64.max
    private var audioSum: Int64 = 0
    private var audioCount = 0

    public init() {}

    public func noteVideo(ptsUs: UInt64, nowUs: UInt64) {
        let delay = Int64(bitPattern: nowUs &- ptsUs)
        lock.withLockUnchecked {
            if nowUs &- bucketStartUs > 1_000_000 {
                previousMin = currentMin
                currentMin = .max
                bucketStartUs = nowUs
            }
            currentMin = min(currentMin, delay)
        }
    }

    /// `heardUs`: when this sample reaches the speaker (now + output latency).
    public func noteAudio(ptsUs: UInt64, heardUs: UInt64) {
        let delay = Int64(bitPattern: heardUs &- ptsUs)
        lock.withLockUnchecked {
            audioSum += delay
            audioCount += 1
        }
    }

    /// Average (audio delay − video delay) in ms since the last call: positive when the sound
    /// comes after the picture. Nil without both.
    public func take() -> Double? {
        lock.withLockUnchecked {
            defer { audioSum = 0; audioCount = 0 }
            let video = min(currentMin, previousMin)
            guard audioCount > 0, video != .max else { return nil }
            return (Double(audioSum) / Double(audioCount) - Double(video)) / 1000
        }
    }
}
