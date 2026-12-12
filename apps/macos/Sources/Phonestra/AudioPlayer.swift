import AudioToolbox
import AVFoundation
import Foundation
import PhonestraKit

/// Phase 4d: plays the phone's sound (D-025). Opus packets (PROTOCOL.md §9) are decoded with
/// AudioToolbox's own Opus decoder into an `AudioRing`, which an `AVAudioSourceNode` drains on
/// the real-time thread into the Mac's current output. The engine never touches an input, so no
/// microphone permission is involved.
///
/// `configure` and `push` are called on the core's audio thread, in order; `stop` from anywhere.
final class AudioPlayer: @unchecked Sendable {
    /// The buffer per transport (D-025, FINDINGS §17); `PHONESTRA_AUDIO_BUFFER_MS` overrides both
    /// (measurements).
    static let usbBufferMs = 50
    static let wifiBufferMs = 80
    static let overrideMs = Int(ProcessInfo.processInfo.environment["PHONESTRA_AUDIO_BUFFER_MS"] ?? "")

    let ring = AudioRing(targetMs: AudioPlayer.overrideMs ?? AudioPlayer.wifiBufferMs)
    private var targetMs = AudioPlayer.overrideMs ?? AudioPlayer.wifiBufferMs
    let avOffset = AVOffset()
    private let lock = NSLock()
    private var converter: AudioConverterRef?
    private var engine: AVAudioEngine?
    private var configObserver: NSObjectProtocol?
    private var stopped = false
    /// Decode scratch: up to 120 ms (the longest Opus packet) of interleaved stereo.
    private var pcm = [Float](repeating: 0, count: 5760 * 2)
    private var packets = 0
    private var decodeErrors = 0
    private var decodedFrames = 0
    private var framesPerPacket: Set<Int> = []
    private var statsTimer: DispatchSourceTimer?
    /// Output latency (device + IO buffer) in µs, refreshed when the engine (re)starts; read on
    /// the real-time thread (a plain word: a stale value only skews the A/V figure).
    private final class Latency: @unchecked Sendable { var us: UInt64 = 0 }
    private let latency = Latency()
    private var outputLatencyUs: UInt64 { latency.us }

    deinit {
        stop()
    }

    // MARK: - Stream (core's audio thread)

    func configure(codec: String, sampleRate: Int, channels: Int, config: Data) throws {
        guard codec == "opus", sampleRate == 48_000, channels == 2 else {
            throw PlayerError("unsupported audio: \(codec) \(sampleRate) Hz \(channels) ch")
        }
        lock.lock()
        defer { lock.unlock() }
        guard !stopped else { return }
        if let converter { AudioConverterDispose(converter) }
        converter = nil
        var src = AudioStreamBasicDescription(mSampleRate: 48_000, mFormatID: kAudioFormatOpus, mFormatFlags: 0, mBytesPerPacket: 0,
                                              mFramesPerPacket: 960, mBytesPerFrame: 0, mChannelsPerFrame: 2, mBitsPerChannel: 0, mReserved: 0)
        var dst = AudioStreamBasicDescription(mSampleRate: 48_000, mFormatID: kAudioFormatLinearPCM,
                                              mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked, mBytesPerPacket: 8,
                                              mFramesPerPacket: 1, mBytesPerFrame: 8, mChannelsPerFrame: 2, mBitsPerChannel: 32, mReserved: 0)
        var made: AudioConverterRef?
        let status = AudioConverterNew(&src, &dst, &made)
        guard status == noErr, let made else { throw PlayerError("no Opus decoder (AudioConverterNew \(status))") }
        converter = made
        ring.clear()
        Log.shared.info("config: Opus 48 kHz stereo (OpusHead \(config.count) bytes), buffer \(targetMs) ms", tag: "audio")
        if engine == nil {
            try startEngine()
            startStats()
        }
    }

    func push(packet: Data, ptsUs: UInt64) {
        lock.lock()
        defer { lock.unlock() }
        guard !stopped, let converter else { return }
        packets += 1
        let frames = decode(packet, with: converter)
        guard frames > 0 else { return }
        decodedFrames += frames
        if framesPerPacket.count < 8 { framesPerPacket.insert(frames) }
        pcm.withUnsafeBufferPointer { ring.write($0, frames: frames, ptsUs: ptsUs, nowUs: Self.nowUs()) }
    }

    /// The session's transport, known once it runs (until then the Wi-Fi buffer, the larger).
    func setTransport(_ transport: PhoneTransport) {
        let ms = Self.overrideMs ?? (transport == .wifi ? Self.wifiBufferMs : Self.usbBufferMs)
        lock.withLock { targetMs = ms }
        ring.setTarget(ms: ms)
        Log.shared.info("buffer \(ms) ms (\(transport.rawValue))", tag: "audio")
    }

    /// Video frames' pts as they go to the decoder, for the A/V offset in the stats.
    func noteVideo(ptsUs: UInt64) {
        avOffset.noteVideo(ptsUs: ptsUs, nowUs: Self.nowUs())
    }

    func stop() {
        lock.lock()
        let wasStopped = stopped
        stopped = true
        let engine = self.engine
        self.engine = nil
        if let converter { AudioConverterDispose(converter) }
        converter = nil
        let timer = statsTimer
        statsTimer = nil
        lock.unlock()
        guard !wasStopped else { return }
        timer?.cancel()
        if let configObserver { NotificationCenter.default.removeObserver(configObserver) }
        engine?.stop()
        logStats(final: true)
    }

    // MARK: - Decoding

    private struct InputPacket {
        var data: UnsafeRawPointer
        var size: UInt32
        var description = AudioStreamPacketDescription()
        var consumed = false
    }

    /// One Opus packet → `pcm`; returns frames decoded.
    private func decode(_ packet: Data, with converter: AudioConverterRef) -> Int {
        packet.withUnsafeBytes { raw -> Int in
            guard let base = raw.baseAddress else { return 0 }
            var input = InputPacket(data: base, size: UInt32(raw.count))
            input.description = AudioStreamPacketDescription(mStartOffset: 0, mVariableFramesInPacket: 0, mDataByteSize: UInt32(raw.count))
            return pcm.withUnsafeMutableBytes { out -> Int in
                var frames: UInt32 = 5760
                var list = AudioBufferList(mNumberBuffers: 1, mBuffers: AudioBuffer(mNumberChannels: 2, mDataByteSize: UInt32(out.count), mData: out.baseAddress))
                let status = withUnsafeMutablePointer(to: &input) { inputPtr in
                    AudioConverterFillComplexBuffer(converter, { _, ioPackets, ioData, outDescriptions, user in
                        let input = user!.assumingMemoryBound(to: InputPacket.self)
                        if input.pointee.consumed {
                            ioPackets.pointee = 0
                            return 1 // "no more data for now" (any non-zero status ends this call)
                        }
                        input.pointee.consumed = true
                        ioPackets.pointee = 1
                        ioData.pointee.mNumberBuffers = 1
                        ioData.pointee.mBuffers.mData = UnsafeMutableRawPointer(mutating: input.pointee.data)
                        ioData.pointee.mBuffers.mDataByteSize = input.pointee.size
                        ioData.pointee.mBuffers.mNumberChannels = 2
                        if let outDescriptions {
                            let offset = MemoryLayout<InputPacket>.offset(of: \InputPacket.description)!
                            outDescriptions.pointee = UnsafeMutableRawPointer(input).advanced(by: offset).assumingMemoryBound(to: AudioStreamPacketDescription.self)
                        }
                        return noErr
                    }, inputPtr, &frames, &list, nil)
                }
                if status != noErr && status != 1 {
                    decodeErrors += 1
                    if decodeErrors <= 3 { Log.shared.warn("Opus decode failed (\(status)) for a \(raw.count)-byte packet", tag: "audio") }
                    return 0
                }
                return Int(frames)
            }
        }
    }

    // MARK: - Output

    private func startEngine() throws {
        let engine = AVAudioEngine()
        let ring = ring
        let av = avOffset
        let latency = latency
        let format = AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 2)!
        let source = AVAudioSourceNode(format: format) { isSilence, _, frameCount, buffers -> OSStatus in
            let list = UnsafeMutableAudioBufferListPointer(buffers)
            guard list.count >= 2, let l = list[0].mData?.assumingMemoryBound(to: Float.self),
                  let r = list[1].mData?.assumingMemoryBound(to: Float.self) else { return noErr }
            let now = AudioPlayer.nowUs()
            let result = ring.read(left: l, right: r, frames: Int(frameCount), nowUs: now)
            if result.silent {
                isSilence.pointee = true
            } else if let pts = result.ptsUs {
                av.noteAudio(ptsUs: pts, heardUs: now + latency.us)
            }
            return noErr
        }
        engine.attach(source)
        engine.connect(source, to: engine.mainMixerNode, format: format)
        engine.prepare()
        try engine.start()
        self.engine = engine
        updateLatency(engine)
        // Headphones plugged in, another output picked, sample rate changed: the engine stops
        // and must be started again.
        configObserver = NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil) { [weak self] _ in
            guard let self else { return }
            self.lock.lock()
            defer { self.lock.unlock() }
            guard !self.stopped, let engine = self.engine else { return }
            do {
                engine.connect(source, to: engine.mainMixerNode, format: format)
                try engine.start()
                self.updateLatency(engine)
                Log.shared.info("output changed; playing on (latency \(self.outputLatencyUs / 1000) ms)", tag: "audio")
            } catch {
                Log.shared.error("output changed and the sound could not restart: \(error)", tag: "audio")
            }
        }
        Log.shared.info("playing on the Mac's output (\(Int(engine.outputNode.outputFormat(forBus: 0).sampleRate)) Hz, output latency \(outputLatencyUs / 1000) ms)", tag: "audio")
    }

    private func updateLatency(_ engine: AVAudioEngine) {
        // presentationLatency: device + safety offset; plus one IO buffer, which is rendered ahead.
        let io = engine.outputNode
        let bufferUs = UInt64(Double(io.auAudioUnit.maximumFramesToRender) / max(1, io.outputFormat(forBus: 0).sampleRate) * 1e6)
        latency.us = UInt64(max(0, io.presentationLatency) * 1e6) + min(bufferUs, 50_000)
    }

    // MARK: - Stats

    private func startStats() {
        let timer = DispatchSource.makeTimerSource(queue: .global(qos: .utility))
        timer.schedule(deadline: .now() + 5, repeating: 5)
        timer.setEventHandler { [weak self] in self?.logStats(final: false) }
        timer.resume()
        statsTimer = timer
    }

    private func logStats(final: Bool) {
        let s = ring.snapshot(reset: true)
        lock.lock()
        let n = packets, decoded = decodedFrames, sizes = framesPerPacket.sorted(), errors = decodeErrors
        packets = 0
        decodedFrames = 0
        lock.unlock()
        guard n > 0 || s.framesPlayed > 0 || final else { return } // the phone is quiet: nothing to say
        let target = s.raisedTargetMs ?? lock.withLock { targetMs }
        let av = avOffset.take().map { String(format: ", A/V %+.0f ms (sound after picture)", $0) } ?? ""
        if let raised = s.raisedTargetMs {
            lock.withLock { targetMs = raised }
            Log.shared.info("buffer raised to \(raised) ms after underflows", tag: "audio")
        }
        Log.shared.info(String(format: "%@%d packets (%@ frames each), %.0f ms decoded, %.0f ms played, buffer avg %.0f ms max %.0f ms (target %d), underflows %d (%.0f ms), quiet stops %d, skipped %.0f ms, drift +%.0f/−%.0f ms, overflow %.0f ms, decode errors %d%@",
                                   final ? "final: " : "", n, sizes.map(String.init).joined(separator: "/"), Double(decoded) / 48, Double(s.framesPlayed) / 48,
                                   s.averageLevelMs, Double(s.maxLevel) / 48, target, s.underflows, Double(s.underflowFrames) / 48, s.idleStops,
                                   Double(s.skippedFrames) / 48,
                                   Double(s.fasterFrames) * AudioRing.compensation / 48, Double(s.slowerFrames) * AudioRing.compensation / 48,
                                   Double(s.overflowFrames) / 48, errors, av), tag: "audio")
    }

    static func nowUs() -> UInt64 {
        DispatchTime.now().uptimeNanoseconds / 1000
    }

    struct PlayerError: Error, CustomStringConvertible {
        let description: String
        init(_ text: String) { description = text }
    }
}
