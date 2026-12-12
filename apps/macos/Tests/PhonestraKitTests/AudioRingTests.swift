import XCTest
@testable import PhonestraKit

/// Phase 4d: the playback buffer (generated ramps only).
final class AudioRingTests: XCTestCase {
    /// `frames` stereo frames whose left channel counts up from `start` (right = -left).
    private func ramp(_ start: Int, _ frames: Int) -> [Float] {
        (0..<frames).flatMap { [Float(start + $0), -Float(start + $0)] }
    }

    private func write(_ ring: AudioRing, _ samples: [Float], pts: UInt64, now: UInt64) {
        samples.withUnsafeBufferPointer { ring.write($0, frames: samples.count / 2, ptsUs: pts, nowUs: now) }
    }

    private func read(_ ring: AudioRing, _ frames: Int, now: UInt64) -> ([Float], [Float], AudioRing.ReadResult) {
        var l = [Float](repeating: 9, count: frames), r = [Float](repeating: 9, count: frames)
        let result = l.withUnsafeMutableBufferPointer { lp in
            r.withUnsafeMutableBufferPointer { rp in ring.read(left: lp.baseAddress!, right: rp.baseAddress!, frames: frames, nowUs: now) }
        }
        return (l, r, result)
    }

    func testWaitsForTheTargetThenPlaysFromIt() {
        let ring = AudioRing(targetMs: 50)
        write(ring, ramp(0, 960), pts: 1_000_000, now: 0) // 20 ms
        var (l, _, res) = read(ring, 480, now: 1_000)
        XCTAssertTrue(res.silent)
        XCTAssertEqual(l, [Float](repeating: 0, count: 480), "silence while filling up")
        write(ring, ramp(960, 960), pts: 1_020_000, now: 20_000)
        write(ring, ramp(1920, 960), pts: 1_040_000, now: 40_000) // 60 ms buffered
        (l, _, res) = read(ring, 480, now: 41_000)
        XCTAssertFalse(res.silent)
        // Starts exactly 50 ms (2400 frames) behind the newest: frame 2880 - 2400 = 480.
        XCTAssertEqual(l.first, 480)
        XCTAssertEqual(l.last, 959)
        XCTAssertEqual(res.ptsUs, 1_010_000, "frame 480 is 10 ms into the first packet")
        let (_, r, _) = read(ring, 10, now: 42_000)
        XCTAssertEqual(r.first, -960)
    }

    func testRunningDryIsAnUnderflowOnlyWhenSoundComesBackSoon() {
        let ring = AudioRing(targetMs: 20)
        write(ring, ramp(0, 960), pts: 0, now: 0)
        _ = read(ring, 960, now: 1_000) // plays all 20 ms
        var (l, _, _) = read(ring, 480, now: 30_000) // dry
        XCTAssertEqual(l, [Float](repeating: 0, count: 480))
        XCTAssertEqual(ring.snapshot().underflows, 0, "not decided until sound comes back")
        write(ring, ramp(0, 960), pts: 40_000, now: 60_000) // back 30 ms later: it was late
        var s = ring.snapshot(reset: true)
        XCTAssertEqual([s.underflows, s.underflowFrames, s.idleStops], [1, 480, 0])
        _ = read(ring, 960, now: 61_000)
        (l, _, _) = read(ring, 480, now: 80_000) // dry again; next sound only 2 s later
        write(ring, ramp(0, 960), pts: 2_000_000, now: 2_080_000)
        s = ring.snapshot()
        XCTAssertEqual([s.underflows, s.idleStops], [0, 1], "the phone went quiet (or the session ended)")
        XCTAssertEqual(l, [Float](repeating: 0, count: 480))
    }

    func testABurstFarOverTheTargetIsSkipped() {
        let ring = AudioRing(targetMs: 30, maxExcessMs: 60)
        write(ring, ramp(0, 1440), pts: 0, now: 0) // 30 ms: starts
        _ = read(ring, 480, now: 0)
        write(ring, ramp(1440, 4800), pts: 0, now: 0) // a 100 ms burst: 120 ms buffered
        let (l, _, _) = read(ring, 480, now: 0)
        XCTAssertEqual(l.first, Float(6240 - 1440), "back to 30 ms behind the newest frame")
        XCTAssertEqual(ring.snapshot().skippedFrames, 6240 - 480 - 1440)
    }

    func testUnderflowsAfterTheFirstSecondsRaiseTheTarget() {
        let ring = AudioRing(targetMs: 40, maxTargetMs: 60)
        var now: UInt64 = 0
        var written = 0
        func play(ms: Int) { // steady: 20 ms packets, 10 ms reads
            for _ in 0..<(ms / 20) {
                write(ring, ramp(written, 960), pts: 0, now: now)
                written += 960
                _ = read(ring, 480, now: now)
                now += 10_000
                _ = read(ring, 480, now: now)
                now += 10_000
            }
        }
        func starve() { // a 100 ms hole, then sound again
            for _ in 0..<10 { _ = read(ring, 480, now: now); now += 10_000 }
        }
        play(ms: 1000)
        starve()
        play(ms: 200)
        XCTAssertEqual(ring.targetFrames, 1920, "no raise in the first 5 s")
        play(ms: 5000)
        starve()
        play(ms: 200)
        XCTAssertEqual(ring.targetFrames, 2400)
        XCTAssertEqual(ring.snapshot().raisedTargetMs, 50)
        for _ in 0..<3 { starve(); play(ms: 200) }
        XCTAssertEqual(ring.targetFrames, 2880, "capped at 60 ms")
    }

    func testTheTargetCanChangeWhilePlaying() {
        let ring = AudioRing(targetMs: 50)
        ring.setTarget(ms: 30)
        XCTAssertEqual(ring.targetFrames, 1440)
    }

    func testFollowsAFasterPhoneClockBySpeedingUp() {
        // The phone sends 0.3 % more sound than the Mac plays: without compensation the level
        // would grow by ~3 ms every second.
        let ring = AudioRing(targetMs: 50, toleranceMs: 15)
        var written = 0, now: UInt64 = 0
        var maxLevelMs = 0.0
        for step in 0..<6000 { // 60 s of 10 ms reads
            now += 10_000
            while Double(written) < Double(step + 6) * 480 * 1.003 {
                write(ring, ramp(written, 960), pts: UInt64(written) * 1_000_000 / 48_000, now: now)
                written += 960
            }
            _ = read(ring, 480, now: now)
            if step > 1000 { maxLevelMs = max(maxLevelMs, Double(ring.level) / 48) }
        }
        let s = ring.snapshot()
        XCTAssertGreaterThan(s.fasterFrames, 0)
        XCTAssertEqual(s.underflows, 0)
        XCTAssertLessThan(maxLevelMs, 50 + 15 + 20 + 25, "stays near the target instead of growing ~180 ms")
    }

    func testFollowsASlowerPhoneClockBySlowingDown() {
        let ring = AudioRing(targetMs: 50, toleranceMs: 15)
        var written = 0, now: UInt64 = 0
        for step in 0..<6000 {
            now += 10_000
            while Double(written) < Double(step + 6) * 480 * 0.997 {
                write(ring, ramp(written, 960), pts: 0, now: now)
                written += 960
            }
            _ = read(ring, 480, now: now)
        }
        let s = ring.snapshot()
        XCTAssertGreaterThan(s.slowerFrames, 0)
        XCTAssertEqual(s.underflows, 0, "slows down before running dry")
    }

    func testAFullBufferDropsTheOldestSound() {
        let ring = AudioRing(targetMs: 10, capacityMs: 100) // 4800 frames
        write(ring, ramp(0, 4000), pts: 0, now: 0)
        write(ring, ramp(4000, 2000), pts: 0, now: 0)
        XCTAssertEqual(ring.level, 4800)
        XCTAssertEqual(ring.snapshot().overflowFrames, 1200)
        let (l, _, _) = read(ring, 10, now: 0)
        XCTAssertEqual(l.first, 5520, "starts at the target behind the newest frame (6000 - 480)")
    }

    func testAVOffsetComparesTheSameMoment() {
        let av = AVOffset()
        XCTAssertNil(av.take())
        // Video arrives 30–45 ms after its pts (min 30); sound is heard 110 ms after its pts.
        for (i, extra) in [15, 0, 8].enumerated() {
            av.noteVideo(ptsUs: 5_000_000 + UInt64(i) * 16_000, nowUs: 5_030_000 + UInt64(i) * 16_000 + UInt64(extra) * 1000)
        }
        av.noteAudio(ptsUs: 5_000_000, heardUs: 5_110_000)
        av.noteAudio(ptsUs: 5_010_000, heardUs: 5_120_000)
        XCTAssertEqual(av.take()!, 80, accuracy: 0.001)
        XCTAssertNil(av.take(), "audio samples were consumed")
    }
}
