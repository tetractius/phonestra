import AVFoundation
import CoreMedia
import Foundation

/// Development source: plays MP4 files through the exact contract the core uses, so the whole
/// display path (format description, sample buffers, flushes, window sizing) runs without a
/// phone. Select it with `PHONESTRA_DEV_FILE=/a.mp4[:/b.mp4…]` or `-devFile /a.mp4`.
///
/// - `AVAssetReader` with `outputSettings: nil` returns the *compressed* samples. MP4 stores
///   them length-prefixed (AVCC/HVCC), the format the core delivers, so they pass through as is
///   (re-prefixed to 4 bytes if the file uses another length size).
/// - Parameter sets come from the track's format description, as `onVideoConfig` would send them.
/// - Frames are paced in real time by their timestamps and the clip loops; pts keeps increasing
///   across loops. Files with B-frames would display out of order (the phone's encoder has none).
/// - `setPreset` switches to the clip whose size matches the preset, if any; otherwise it replays
///   the current clip as a "size change" (same parameter sets). Either way it sends a new config
///   and restarts at the clip's first frame (a key frame), as the phone does after a switch.
public final class FileStreamSource: StreamSource, @unchecked Sendable {
    public let kind = "file"
    public let files: [URL]

    private struct Clip {
        let url: URL
        let asset: AVURLAsset
        let track: AVAssetTrack
        let codec: VideoCodec
        let width: Int
        let height: Int
        let parameterSets: [Data]
        let nalLengthSize: Int
    }

    /// Guards everything below and wakes the pacing wait early (stop, clip switch).
    private let condition = NSCondition()
    private var clips: [Clip] = []
    private var running = false
    private var stopRequested = false
    private var pendingClip: Int?
    private var currentClip = 0
    private var framesToCorrupt = 0
    private var finished: DispatchSemaphore?

    public init(files: [URL]) {
        self.files = files
    }

    /// A recording has no phone to type into: the input options and all input calls are ignored
    /// (the protocol's default no-ops).
    public func start(preset: Preset, input: InputOptions, connection: ConnectOptions, listener: StreamListener) throws {
        try start(preset: preset, listener: listener)
    }

    public func start(preset: Preset, listener: StreamListener) throws {
        condition.lock()
        defer { condition.unlock() }
        guard !running else { throw StreamError.failed(message: "The file source is already playing.") }
        if clips.isEmpty {
            guard !files.isEmpty else { throw StreamError.failed(message: "No development file given.") }
            clips = try files.map(Self.loadClip)
            for clip in clips {
                Log.shared.info("\(clip.url.lastPathComponent): \(clip.codec.rawValue) \(clip.width)×\(clip.height), \(clip.parameterSets.count) parameter sets, NAL length \(clip.nalLengthSize)", tag: "file")
            }
        }
        currentClip = clipIndex(for: preset) ?? 0
        running = true
        stopRequested = false
        pendingClip = nil
        let finished = DispatchSemaphore(value: 0)
        self.finished = finished
        let first = currentClip
        let thread = Thread { [self] in
            run(listener: listener, firstClip: first)
            finished.signal()
        }
        thread.name = "phonestra.file-source"
        thread.qualityOfService = .userInteractive
        thread.start()
    }

    public func setPreset(_ preset: Preset) throws {
        condition.lock()
        defer { condition.unlock() }
        guard running else { return }
        let index = clipIndex(for: preset)
        Log.shared.info("preset \(preset) → \(index.map { "clip \(clips[$0].url.lastPathComponent)" } ?? "no clip of that size, replaying the current one as a size change")", tag: "file")
        pendingClip = index ?? currentClip
        condition.broadcast()
    }

    /// Re-sends the current config (same parameter sets) and restarts the clip: exercises the
    /// renderer's flush/reconfigure path without a real size change.
    public func simulateSizeChange() {
        condition.lock()
        defer { condition.unlock() }
        guard running else { return }
        pendingClip = currentClip
        condition.broadcast()
    }

    /// Debug: garbles the slice data of the next `count` frames (NAL headers and length prefixes
    /// stay valid) to exercise the renderer's decode-failure handling.
    public func corruptNextFrames(_ count: Int) {
        condition.lock()
        defer { condition.unlock() }
        framesToCorrupt += count
    }

    public func stop() {
        condition.lock()
        guard running, let finished else {
            condition.unlock()
            return
        }
        stopRequested = true
        condition.broadcast()
        condition.unlock()
        finished.wait() // the thread has delivered onEnded
        condition.lock()
        running = false
        self.finished = nil
        condition.unlock()
    }

    // MARK: - Playback thread

    private func run(listener: StreamListener, firstClip: Int) {
        var index = firstClip
        var reason = EndReason.stopped
        var nextPtsUs: UInt64 = 0 // pts of the next pass's first frame, so pts never goes back
        listener.onConnected(deviceName: clips[index].url.lastPathComponent, displayId: 0)

        clipLoop: while true {
            let clip = clips[index]
            listener.onVideoConfig(codec: clip.codec, width: clip.width, height: clip.height, parameterSets: clip.parameterSets)

            while true { // one pass over the clip per iteration
                let reader: AVAssetReader
                do { reader = try AVAssetReader(asset: clip.asset) } catch {
                    reason = "can't read \(clip.url.lastPathComponent): \(error.localizedDescription)"
                    break clipLoop
                }
                let output = AVAssetReaderTrackOutput(track: clip.track, outputSettings: nil)
                output.alwaysCopiesSampleData = false // we copy into Data once anyway
                reader.add(output)
                guard reader.startReading() else {
                    reason = "can't read \(clip.url.lastPathComponent): \(reader.error?.localizedDescription ?? "unknown error")"
                    break clipLoop
                }

                var passStart = Date()
                var firstTimeUs: UInt64?
                var lastPtsUs = nextPtsUs
                while let sample = output.copyNextSampleBuffer() {
                    let (stop, pending, corrupt) = takeControl()
                    if stop {
                        reader.cancelReading()
                        break clipLoop
                    }
                    if let pending {
                        reader.cancelReading()
                        nextPtsUs = lastPtsUs + 16_667
                        index = pending
                        setCurrentClip(pending)
                        continue clipLoop
                    }
                    guard var frame = Self.frame(from: sample, nalLengthSize: clip.nalLengthSize) else { continue }
                    if corrupt { frame = frame.garbled() }

                    // Pace by decode time (= presentation time without B-frames).
                    let first = firstTimeUs ?? frame.timeUs
                    firstTimeUs = first
                    let offset = TimeInterval(frame.timeUs &- first) / 1_000_000
                    if Date().timeIntervalSince(passStart + offset) > 0.5 {
                        passStart = Date() - offset // fell behind (machine busy): resync, don't burst
                    }
                    guard sleep(until: passStart + offset) else {
                        reader.cancelReading()
                        break clipLoop
                    }
                    lastPtsUs = nextPtsUs + (frame.ptsUs &- first)
                    listener.onVideoFrame(data: frame.data, ptsUs: lastPtsUs, keyFrame: frame.keyFrame)
                }
                if reader.status == .failed {
                    reason = "reading \(clip.url.lastPathComponent) failed: \(reader.error?.localizedDescription ?? "unknown error")"
                    break clipLoop
                }
                nextPtsUs = lastPtsUs + 16_667 // loop
            }
        }
        listener.onEnded(reason: reason)
    }

    private func takeControl() -> (stop: Bool, pending: Int?, corrupt: Bool) {
        condition.lock()
        defer { condition.unlock() }
        let pending = pendingClip
        pendingClip = nil
        let corrupt = framesToCorrupt > 0
        if corrupt { framesToCorrupt -= 1 }
        return (stopRequested, pending, corrupt)
    }

    private func setCurrentClip(_ index: Int) {
        condition.lock()
        currentClip = index
        condition.unlock()
    }

    /// Waits until `due`, returning early (true) on a pending switch, or false on stop.
    private func sleep(until due: Date) -> Bool {
        condition.lock()
        defer { condition.unlock() }
        while !stopRequested, pendingClip == nil, Date() < due {
            condition.wait(until: due)
        }
        return !stopRequested
    }

    private func clipIndex(for preset: Preset) -> Int? {
        clips.firstIndex { $0.width == preset.width && $0.height == preset.height }
    }

    // MARK: - Samples

    private struct Frame {
        let data: Data
        let ptsUs: UInt64
        let timeUs: UInt64 // decode time if the sample has one, else pts
        let keyFrame: Bool

        func garbled() -> Frame {
            guard let units = NALUnits.split(lengthPrefixed: data) else { return self }
            var generator = SystemRandomNumberGenerator()
            let noisy = units.map { unit in
                Data(unit.prefix(2)) + Data((2..<max(2, unit.count)).map { _ in UInt8.random(in: 0...255, using: &generator) })
            }
            return Frame(data: NALUnits.lengthPrefixed(noisy), ptsUs: ptsUs, timeUs: timeUs, keyFrame: keyFrame)
        }
    }

    private static func frame(from sample: CMSampleBuffer, nalLengthSize: Int) -> Frame? {
        guard CMSampleBufferGetNumSamples(sample) > 0, let block = CMSampleBufferGetDataBuffer(sample) else { return nil }
        let length = CMBlockBufferGetDataLength(block)
        guard length > 0 else { return nil }
        var data = Data(count: length)
        let status = data.withUnsafeMutableBytes { CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: length, destination: $0.baseAddress!) }
        guard status == noErr else { return nil }
        if nalLengthSize != VideoFormat.nalLengthSize {
            guard let converted = NALUnits.convertPrefix(data, from: nalLengthSize, to: VideoFormat.nalLengthSize) else { return nil }
            data = converted
        }
        let pts = CMSampleBufferGetPresentationTimeStamp(sample)
        let dts = CMSampleBufferGetDecodeTimeStamp(sample)
        let ptsUs = micros(pts)
        // Sync samples have no NotSync attachment (or it is false).
        var keyFrame = true
        if let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[CFString: Any]],
           let notSync = attachments.first?[kCMSampleAttachmentKey_NotSync] as? Bool {
            keyFrame = !notSync
        }
        return Frame(data: data, ptsUs: ptsUs, timeUs: dts.isValid ? micros(dts) : ptsUs, keyFrame: keyFrame)
    }

    private static func micros(_ time: CMTime) -> UInt64 {
        guard time.isValid, time.isNumeric else { return 0 }
        return UInt64(max(0, CMTimeConvertScale(time, timescale: 1_000_000, method: .roundHalfAwayFromZero).value))
    }

    // MARK: - Loading

    private final class LoadResult: @unchecked Sendable {
        var value: Result<Clip, Error>?
    }

    /// Loads a clip's track and format synchronously (we're on a background thread; the async
    /// AVAsset loading API replaced the deprecated synchronous properties).
    private static func loadClip(_ url: URL) throws -> Clip {
        let result = LoadResult()
        let done = DispatchSemaphore(value: 0)
        Task.detached {
            do {
                let asset = AVURLAsset(url: url)
                guard let track = try await asset.loadTracks(withMediaType: .video).first else {
                    throw StreamError.failed(message: "\(url.lastPathComponent) has no video track.")
                }
                guard let format = try await track.load(.formatDescriptions).first else {
                    throw StreamError.failed(message: "\(url.lastPathComponent): the video track has no format description.")
                }
                let (codec, sets, nalLengthSize) = try VideoFormat.parameterSets(of: format)
                let (width, height) = VideoFormat.dimensions(of: format)
                result.value = .success(Clip(url: url, asset: asset, track: track, codec: codec, width: width, height: height,
                                             parameterSets: sets, nalLengthSize: nalLengthSize))
            } catch {
                result.value = .failure(error)
            }
            done.signal()
        }
        done.wait()
        do {
            return try result.value!.get()
        } catch let error as StreamError {
            throw error
        } catch {
            throw StreamError.failed(message: "Can't play \(url.path): \(error.localizedDescription)")
        }
    }
}
