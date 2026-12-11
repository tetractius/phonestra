import Foundation
import PhonestraKit
import XCTest

final class RateSamplerTests: XCTestCase {
    func testRatesBetweenSamples() throws {
        var sampler = RateSampler()
        var stats = StreamStats()
        XCTAssertNil(sampler.sample(stats, at: 10))
        stats.frames = 120
        stats.bytes = 1_000_000
        stats.dropped = 2
        stats.callbackNanos = 120 * 50_000
        let rates = try XCTUnwrap(sampler.sample(stats, at: 12))
        XCTAssertEqual(rates.fps, 60, accuracy: 0.001)
        XCTAssertEqual(rates.kbitPerSecond, 4000, accuracy: 0.001)
        XCTAssertEqual(rates.dropped, 2)
        XCTAssertEqual(rates.averageCallbackMicros, 50, accuracy: 0.001)
        XCTAssertNil(sampler.sample(stats, at: 12)) // clock didn't advance
        XCTAssertEqual(try XCTUnwrap(sampler.sample(stats, at: 13)).fps, 0) // idle desktop: no frames
    }
}

final class LogTests: XCTestCase {
    func testAppendsAndRotates() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("phonestra-log-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let log = Log()
        log.open(directory: dir, maxBytes: 400, echoToStderr: false)
        for i in 0..<20 { log.info("line \(i) " + String(repeating: "x", count: 20)) }
        log.flush()

        let current = try String(contentsOf: dir.appendingPathComponent("phonestra.log"), encoding: .utf8)
        let rotated = try String(contentsOf: dir.appendingPathComponent("phonestra.log.1"), encoding: .utf8)
        XCTAssertLessThanOrEqual(current.utf8.count, 400)
        XCTAssertLessThanOrEqual(rotated.utf8.count, 400)
        XCTAssertTrue(current.contains("line 19"))
        XCTAssertTrue(current.contains("[info] app: "))

        // Reopening appends.
        let again = Log()
        again.open(directory: dir, maxBytes: 10_000, echoToStderr: false)
        again.warn("after reopen", tag: "test")
        again.flush()
        let appended = try String(contentsOf: dir.appendingPathComponent("phonestra.log"), encoding: .utf8)
        XCTAssertTrue(appended.hasPrefix(current))
        XCTAssertTrue(appended.contains("[warn] test: after reopen"))
    }

    func testCoreLevelWords() {
        XCTAssertEqual(Log.Level(word: "warn"), .warn)
        XCTAssertEqual(Log.Level(word: "WARNING"), .warn)
        XCTAssertEqual(Log.Level(word: "error"), .error)
        XCTAssertEqual(Log.Level(word: "trace"), .info)
    }
}
