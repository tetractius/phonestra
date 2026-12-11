import AVFoundation
import PhonestraKit
import XCTest

/// Plays a synthesized clip through FileStreamSource and checks it honours the core's listener
/// contract: connected → config → key frame first → length-prefixed frames with rising pts;
/// a size change re-sends the config and restarts at a key frame; stop ends exactly once.
final class FileStreamSourceTests: XCTestCase {
    func testH264ClipFollowsTheContract() async throws {
        try await checkContract(codec: .h264)
    }

    func testHEVCClipFollowsTheContract() async throws {
        try await checkContract(codec: .hevc)
    }

    func testMissingFileThrows() {
        let source = FileStreamSource(files: [URL(fileURLWithPath: "/nonexistent/clip.mp4")])
        XCTAssertThrowsError(try source.start(preset: .default, listener: Recorder())) { error in
            guard case .failed = error as? StreamError else { return XCTFail("expected StreamError.failed, got \(error)") }
        }
    }

    private func checkContract(codec: AVVideoCodecType) async throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("phonestra-\(UUID().uuidString).mp4")
        defer { try? FileManager.default.removeItem(at: url) }
        try await writeClip(to: url, codec: codec, width: 320, height: 192, frames: 30, fps: 30)

        let recorder = Recorder()
        let source = FileStreamSource(files: [url])
        try source.start(preset: Preset(width: 320, height: 192, dpi: 160), listener: recorder)
        try await Task.sleep(nanoseconds: 400_000_000)
        source.simulateSizeChange()
        try await Task.sleep(nanoseconds: 400_000_000)
        source.stop()
        source.stop() // idempotent
        let countAtStop = recorder.events.count
        try await Task.sleep(nanoseconds: 100_000_000)

        let events = recorder.events
        XCTAssertEqual(events.count, countAtStop, "callbacks after stop() returned")
        guard case .connected = events.first else { return XCTFail("first event: \(String(describing: events.first))") }
        guard case .ended(let reason) = events.last else { return XCTFail("last event: \(String(describing: events.last))") }
        XCTAssertEqual(reason, EndReason.stopped)
        XCTAssertEqual(events.filter { if case .ended = $0 { true } else { false } }.count, 1)

        let configs = events.enumerated().compactMap { i, e -> Int? in if case .config = e { i } else { nil } }
        XCTAssertEqual(configs.count, 2, "one config at start, one after the size change")
        for index in configs {
            guard case .config(let c, let w, let h, let sets) = events[index] else { continue }
            XCTAssertEqual(c, codec == .h264 ? .h264 : .h265)
            XCTAssertEqual([w, h], [320, 192])
            XCTAssertNil(NALUnits.checkParameterSets(sets, codec: c))
            guard case .frame(_, _, let key)? = events.dropFirst(index + 1).first else { return XCTFail("no frame after config") }
            XCTAssertTrue(key, "the first frame after a config must be a key frame")
        }

        var lastPts: UInt64?
        var frames = 0
        for case .frame(let data, let pts, _) in events {
            frames += 1
            XCTAssertNotNil(NALUnits.split(lengthPrefixed: data), "frame isn't 4-byte length-prefixed")
            XCTAssertFalse(NALUnits.looksLikeAnnexB(data))
            if let lastPts { XCTAssertGreaterThan(pts, lastPts) }
            lastPts = pts
        }
        // ~0.8 s of real-time playback at 30 fps; generous bounds for a busy CI machine.
        XCTAssertGreaterThan(frames, 8)
        XCTAssertLessThan(frames, 40)
    }

    /// Encodes `frames` frames of a moving gradient with VideoToolbox.
    private func writeClip(to url: URL, codec: AVVideoCodecType, width: Int, height: Int, frames: Int, fps: Int32) async throws {
        let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: codec,
            AVVideoWidthKey: width,
            AVVideoHeightKey: height,
            AVVideoCompressionPropertiesKey: [AVVideoMaxKeyFrameIntervalKey: 10, AVVideoAllowFrameReorderingKey: false],
        ])
        input.expectsMediaDataInRealTime = false
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: width,
            kCVPixelBufferHeightKey as String: height,
        ])
        writer.add(input)
        XCTAssertTrue(writer.startWriting(), "\(String(describing: writer.error))")
        writer.startSession(atSourceTime: .zero)
        for i in 0..<frames {
            while !input.isReadyForMoreMediaData { try await Task.sleep(nanoseconds: 1_000_000) }
            var buffer: CVPixelBuffer?
            CVPixelBufferPoolCreatePixelBuffer(nil, adaptor.pixelBufferPool!, &buffer)
            let pixels = try XCTUnwrap(buffer)
            CVPixelBufferLockBaseAddress(pixels, [])
            let base = CVPixelBufferGetBaseAddress(pixels)!.assumingMemoryBound(to: UInt8.self)
            let stride = CVPixelBufferGetBytesPerRow(pixels)
            for y in 0..<height {
                for x in 0..<width {
                    let p = base + y * stride + x * 4
                    p[0] = UInt8(truncatingIfNeeded: x + i * 8)
                    p[1] = UInt8(truncatingIfNeeded: y)
                    p[2] = UInt8(truncatingIfNeeded: i * 8)
                    p[3] = 255
                }
            }
            CVPixelBufferUnlockBaseAddress(pixels, [])
            XCTAssertTrue(adaptor.append(pixels, withPresentationTime: CMTime(value: CMTimeValue(i), timescale: fps)))
        }
        input.markAsFinished()
        await writer.finishWriting()
        XCTAssertEqual(writer.status, .completed, "\(String(describing: writer.error))")
    }
}

/// Records listener calls (any thread).
private final class Recorder: StreamListener, @unchecked Sendable {
    enum Event {
        case connected(String)
        case config(VideoCodec, Int, Int, [Data])
        case frame(Data, UInt64, Bool)
        case ended(String)
    }

    private let lock = NSLock()
    private var recorded: [Event] = []
    var events: [Event] { lock.withLock { recorded } }

    private func add(_ event: Event) { lock.withLock { recorded.append(event) } }

    func onConnected(deviceName: String, displayId: UInt32) { add(.connected(deviceName)) }
    func onVideoConfig(codec: VideoCodec, width: Int, height: Int, parameterSets: [Data]) { add(.config(codec, width, height, parameterSets)) }
    func onVideoFrame(data: Data, ptsUs: UInt64, keyFrame: Bool) { add(.frame(data, ptsUs, keyFrame)) }
    func onEnded(reason: String) { add(.ended(reason)) }
}
