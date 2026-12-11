import CoreMedia
import PhonestraKit
import XCTest

final class VideoFormatTests: XCTestCase {
    func testHEVCFormatDescriptionFromParameterSets() throws {
        let format = try VideoFormat.makeFormatDescription(codec: .h265, parameterSets: Fixtures.hevc1920x1200)
        XCTAssertEqual(CMFormatDescriptionGetMediaSubType(format), kCMVideoCodecType_HEVC)
        XCTAssertEqual(VideoFormat.dimensions(of: format).width, 1920)
        XCTAssertEqual(VideoFormat.dimensions(of: format).height, 1200)
    }

    func testH264FormatDescriptionFromParameterSets() throws {
        let format = try VideoFormat.makeFormatDescription(codec: .h264, parameterSets: Fixtures.h264_1280x720)
        XCTAssertEqual(CMFormatDescriptionGetMediaSubType(format), kCMVideoCodecType_H264)
        XCTAssertEqual(VideoFormat.dimensions(of: format).width, 1280)
        XCTAssertEqual(VideoFormat.dimensions(of: format).height, 720)
    }

    func testParameterSetsRoundTrip() throws {
        for (codec, sets) in [(VideoCodec.h265, Fixtures.hevc1920x1200), (.h264, Fixtures.h264_1280x720)] {
            let format = try VideoFormat.makeFormatDescription(codec: codec, parameterSets: sets)
            let extracted = try VideoFormat.parameterSets(of: format)
            XCTAssertEqual(extracted.codec, codec)
            XCTAssertEqual(extracted.sets, sets)
            XCTAssertEqual(extracted.nalLengthSize, 4)
        }
    }

    func testRejectsBadParameterSets() {
        XCTAssertThrowsError(try VideoFormat.makeFormatDescription(codec: .h265, parameterSets: []))
        XCTAssertThrowsError(try VideoFormat.makeFormatDescription(codec: .h265, parameterSets: Fixtures.h264_1280x720))
    }

    func testSampleBufferCarriesDataTimingAndAttachments() throws {
        let format = try VideoFormat.makeFormatDescription(codec: .h265, parameterSets: Fixtures.hevc1920x1200)
        let frame = NALUnits.lengthPrefixed([Data([0x26, 0x01, 0xAF, 0x10, 0x20])])
        for keyFrame in [true, false] {
            let sample = try VideoFormat.makeSampleBuffer(data: frame, ptsUs: 1_234_567, keyFrame: keyFrame, format: format)
            XCTAssertEqual(CMSampleBufferGetNumSamples(sample), 1)
            XCTAssertEqual(CMSampleBufferGetTotalSampleSize(sample), frame.count)
            XCTAssertEqual(CMSampleBufferGetPresentationTimeStamp(sample), CMTime(value: 1_234_567, timescale: 1_000_000))

            var copy = Data(count: frame.count)
            let status = copy.withUnsafeMutableBytes {
                CMBlockBufferCopyDataBytes(CMSampleBufferGetDataBuffer(sample)!, atOffset: 0, dataLength: frame.count, destination: $0.baseAddress!)
            }
            XCTAssertEqual(status, noErr)
            XCTAssertEqual(copy, frame)

            let attachments = try XCTUnwrap(CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[CFString: Any]])
            XCTAssertEqual(attachments.first?[kCMSampleAttachmentKey_DisplayImmediately] as? Bool, true)
            XCTAssertEqual(attachments.first?[kCMSampleAttachmentKey_NotSync] as? Bool, !keyFrame)
        }
    }

    func testEmptyFrameIsRejected() throws {
        let format = try VideoFormat.makeFormatDescription(codec: .h264, parameterSets: Fixtures.h264_1280x720)
        XCTAssertThrowsError(try VideoFormat.makeSampleBuffer(data: Data(), ptsUs: 0, keyFrame: true, format: format))
    }

    func testFourCC() {
        XCTAssertEqual(VideoFormat.fourCC(kCMVideoCodecType_HEVC), "hvc1")
    }
}
