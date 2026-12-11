import Foundation
import PhonestraKit
import XCTest

final class NALUnitsTests: XCTestCase {
    let units = [Data([0x26, 0x01, 0xAA]), Data([0x02, 0x01]), Data(repeating: 0x55, count: 300)]

    func testLengthPrefixedRoundTrip() {
        let joined = NALUnits.lengthPrefixed(units)
        XCTAssertEqual(joined.prefix(7), Data([0, 0, 0, 3, 0x26, 0x01, 0xAA]))
        XCTAssertEqual(joined.count, units.reduce(0) { $0 + $1.count + 4 })
        XCTAssertEqual(NALUnits.split(lengthPrefixed: joined)?.map { Data($0) }, units)
    }

    func testSplitWorksOnSlices() {
        let joined = Data([9, 9]) + NALUnits.lengthPrefixed(units)
        XCTAssertEqual(NALUnits.split(lengthPrefixed: joined.dropFirst(2))?.map { Data($0) }, units)
    }

    func testSplitRejectsMalformedData() {
        XCTAssertNil(NALUnits.split(lengthPrefixed: Data([0, 0, 0, 9, 1, 2])))   // length past the end
        XCTAssertNil(NALUnits.split(lengthPrefixed: Data([0, 0, 0, 1, 0x26, 0])))  // trailing bytes
        XCTAssertNil(NALUnits.split(lengthPrefixed: Data([0, 0, 0, 0])))           // empty unit
        XCTAssertEqual(NALUnits.split(lengthPrefixed: Data())?.count, 0)
    }

    func testConvertPrefix() {
        let two = NALUnits.lengthPrefixed(units, prefixLength: 2)
        XCTAssertEqual(two.prefix(2), Data([0, 3]))
        XCTAssertEqual(NALUnits.convertPrefix(two, from: 2, to: 4), NALUnits.lengthPrefixed(units))
        XCTAssertNil(NALUnits.convertPrefix(NALUnits.lengthPrefixed(units), from: 4, to: 1)) // 300 > 255
    }

    func testAnnexBDetection() {
        let sps = Fixtures.hevc1920x1200[1]
        XCTAssertTrue(NALUnits.looksLikeAnnexB(Data([0, 0, 0, 1]) + sps + Data([0, 0, 1]) + Fixtures.hevc1920x1200[2]))
        XCTAssertTrue(NALUnits.looksLikeAnnexB(Data([0, 0, 1]) + sps))
        XCTAssertFalse(NALUnits.looksLikeAnnexB(NALUnits.lengthPrefixed(units)))
        // A 300-byte NAL unit's 4-byte prefix is 00 00 01 2C: valid length-prefixed, not Annex-B.
        let mediumUnit = NALUnits.lengthPrefixed([Data([0x02, 0x01]) + Data(repeating: 0x77, count: 298)])
        XCTAssertTrue(NALUnits.startsWithStartCode(mediumUnit))
        XCTAssertFalse(NALUnits.looksLikeAnnexB(mediumUnit))
    }

    func testUnitTypes() {
        XCTAssertEqual(Fixtures.hevc1920x1200.map { NALUnits.unitType($0, codec: .h265) }, [32, 33, 34])
        XCTAssertEqual(Fixtures.h264_1280x720.map { NALUnits.unitType($0, codec: .h264) }, [7, 8])
        XCTAssertEqual(NALUnits.unitType(Data([0x26, 0x01]), codec: .h265), 19) // IDR_W_RADL
        XCTAssertNil(NALUnits.unitType(Data(), codec: .h264))
    }

    func testParameterSetCheck() {
        XCTAssertNil(NALUnits.checkParameterSets(Fixtures.hevc1920x1200, codec: .h265))
        XCTAssertNil(NALUnits.checkParameterSets(Fixtures.h264_1280x720, codec: .h264))
        XCTAssertNotNil(NALUnits.checkParameterSets(Array(Fixtures.hevc1920x1200.reversed()), codec: .h265))
        XCTAssertNotNil(NALUnits.checkParameterSets(Fixtures.h264_1280x720, codec: .h265))
        XCTAssertNotNil(NALUnits.checkParameterSets([Data([0, 0, 0, 1]) + Fixtures.h264_1280x720[0], Fixtures.h264_1280x720[1]], codec: .h264))
    }
}
