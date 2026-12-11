import AVFoundation
import PhonestraKit

/// The display path (D-019): compressed sample buffers go straight into an
/// `AVSampleBufferDisplayLayer`, which decodes them with VideoToolbox. No frame queue of our own.
///
/// `configure` and `enqueue` are called on the source's thread, in order, and return quickly.
/// The layer's `sampleBufferRenderer` (macOS 14+, `AVSampleBufferVideoRenderer`) takes
/// enqueue/flush/status: unlike the layer's own (deprecated) enqueue it is documented as usable
/// from any thread, so frames never hop to the main thread.
final class VideoRenderer: @unchecked Sendable {
    let layer: AVSampleBufferDisplayLayer
    private let renderer: AVSampleBufferVideoRenderer

    private let lock = NSLock()
    private var format: CMVideoFormatDescription?
    /// After a config or a renderer failure, P-frames reference pictures the decoder doesn't
    /// have: drop until the next key frame.
    private var waitingForKeyFrame = true
    private var checkFirstFrame = false
    private var stats = StreamStats()
    private var decodeErrors: UInt64 = 0
    private var loggedSampleError = false
    private var observers: [NSObjectProtocol] = []
    /// Called (on a renderer or source thread) when decoding broke and only a key frame can fix
    /// it. The session controller asks the phone for one (RESET_VIDEO). At most once a second:
    /// the server answers with a new config + key frame, which may take a few frames.
    var onNeedsKeyFrame: (@Sendable () -> Void)?
    /// Own lock: `needKeyFrame` is also called from inside `enqueue`, which holds `lock`.
    private let keyFrameLock = NSLock()
    private var lastKeyFrameRequest: UInt64 = 0

    @MainActor
    init() {
        layer = AVSampleBufferDisplayLayer()
        layer.videoGravity = .resizeAspect
        layer.backgroundColor = CGColor(gray: 0, alpha: 1)
        renderer = layer.sampleBufferRenderer
        observers.append(NotificationCenter.default.addObserver(
            forName: AVSampleBufferVideoRenderer.didFailToDecodeNotification, object: renderer, queue: nil
        ) { [weak self] note in
            guard let self else { return }
            let error = note.userInfo?[AVSampleBufferVideoRenderer.didFailToDecodeNotificationErrorKey] as? NSError
            let count = self.lock.withLock { () -> UInt64 in
                self.decodeErrors += 1
                return self.decodeErrors
            }
            if count <= 5 { Log.shared.warn("decode failed: \(error.map { "\($0.domain) \($0.code) \($0.localizedDescription)" } ?? "unknown")", tag: "video") }
            // A corrupt or missing reference frame leaves the renderer "rendering" but every
            // following P-frame fails until the next key frame (up to the encoder's 10 s
            // I-frame interval, PROTOCOL.md §5.3): ask for one now.
            self.needKeyFrame(reason: "decode error")
        })
    }

    deinit {
        observers.forEach(NotificationCenter.default.removeObserver)
    }

    private func needKeyFrame(reason: String) {
        let now = DispatchTime.now().uptimeNanoseconds
        let due = keyFrameLock.withLock { () -> Bool in
            guard now &- lastKeyFrameRequest >= 1_000_000_000 || lastKeyFrameRequest == 0 else { return false }
            lastKeyFrameRequest = now
            return true
        }
        guard due, let callback = onNeedsKeyFrame else { return }
        Log.shared.info("requesting a key frame (\(reason))", tag: "video")
        callback()
    }

    /// New size or codec: rebuild the format description and flush what's queued for the old one.
    func configure(codec: VideoCodec, width: Int, height: Int, parameterSets: [Data]) throws {
        if let problem = NALUnits.checkParameterSets(parameterSets, codec: codec) {
            Log.shared.warn("\(problem)", tag: "video")
        }
        let newFormat = try VideoFormat.makeFormatDescription(codec: codec, parameterSets: parameterSets)
        let (fw, fh) = VideoFormat.dimensions(of: newFormat)
        if fw != width || fh != height {
            // The SPS wins for decoding; the window uses the config's numbers.
            Log.shared.warn("config says \(width)×\(height) but the SPS says \(fw)×\(fh)", tag: "video")
        }
        lock.withLock {
            format = newFormat
            waitingForKeyFrame = true
            checkFirstFrame = true
            stats.configs += 1
        }
        // Keeps the last picture on screen until the new stream's first key frame replaces it.
        renderer.flush()
        Log.shared.info("config: \(codec.rawValue) \(width)×\(height), parameter sets \(parameterSets.map(\.count)) bytes", tag: "video")
    }

    func enqueue(data: Data, ptsUs: UInt64, keyFrame: Bool) {
        let started = DispatchTime.now().uptimeNanoseconds
        lock.lock()
        defer {
            let elapsed = DispatchTime.now().uptimeNanoseconds &- started
            stats.callbackNanos &+= elapsed
            stats.maxCallbackNanos = max(stats.maxCallbackNanos, elapsed)
            lock.unlock()
        }
        stats.frames += 1
        stats.bytes += UInt64(data.count)
        if keyFrame { stats.keyFrames += 1 }
        guard let format else {
            stats.dropped += 1 // frame before any config: contract violation, nothing to decode with
            return
        }

        // A failed renderer stays failed, and one that needs a flush (e.g. the decoder was
        // reset) decodes nothing until it gets one. Both resume only from a key frame.
        if renderer.status == .failed || renderer.requiresFlushToResumeDecoding {
            Log.shared.warn("renderer: \(renderer.status == .failed ? "failed (\(renderer.error?.localizedDescription ?? "no error"))" : "requires flush to resume decoding"); flushing, waiting for a key frame", tag: "video")
            renderer.flush()
            waitingForKeyFrame = true
            stats.recoveries += 1
            needKeyFrame(reason: "renderer recovery")
        }
        if waitingForKeyFrame {
            guard keyFrame else {
                stats.dropped += 1
                return
            }
            waitingForKeyFrame = false
        }
        if checkFirstFrame {
            checkFirstFrame = false
            if NALUnits.looksLikeAnnexB(data) {
                Log.shared.error("frame starts with an Annex-B start code; the contract is 4-byte length prefixes (D-019)", tag: "video")
            } else if NALUnits.split(lengthPrefixed: data) == nil {
                Log.shared.error("frame is not valid 4-byte length-prefixed NAL units (\(data.count) bytes)", tag: "video")
            }
        }
        do {
            let sample = try VideoFormat.makeSampleBuffer(data: data, ptsUs: ptsUs, keyFrame: keyFrame, format: format)
            renderer.enqueue(sample)
        } catch {
            stats.dropped += 1
            if !loggedSampleError {
                loggedSampleError = true
                Log.shared.error("sample buffer: \(error)", tag: "video")
            }
        }
    }

    /// Session over: drop queued frames and the last picture.
    func clear() {
        lock.withLock {
            format = nil
            waitingForKeyFrame = true
        }
        renderer.flush(removingDisplayedImage: true, completionHandler: nil)
    }

    /// Counters so far; `resetMax` starts a new max-callback interval.
    func snapshot(resetMax: Bool = false) -> StreamStats {
        lock.withLock {
            let s = stats
            if resetMax { stats.maxCallbackNanos = 0 }
            return s
        }
    }

    /// "rendering, 0 decode errors"
    var statusDescription: String {
        let status: String
        switch renderer.status {
        case .rendering: status = "rendering"
        case .failed: status = "FAILED (\(renderer.error?.localizedDescription ?? "?"))"
        default: status = "unknown"
        }
        let errors = lock.withLock { decodeErrors }
        return "\(status), \(errors) decode errors\(renderer.requiresFlushToResumeDecoding ? ", needs flush" : ""), \(displayedImageDescription)"
    }

    /// What the layer shows right now, e.g. "displaying 1920×1200 420v" (macOS 14.4+): proof in
    /// the log that frames get decoded and displayed, not just enqueued.
    private var displayedImageDescription: String {
        guard #available(macOS 14.4, *) else { return "displayed image unknown" }
        guard let image = renderer.displayedPixelBuffer() else { return "no displayed image" }
        return "displaying \(CVPixelBufferGetWidth(image))×\(CVPixelBufferGetHeight(image)) \(VideoFormat.fourCC(CVPixelBufferGetPixelFormatType(image)))"
    }
}
