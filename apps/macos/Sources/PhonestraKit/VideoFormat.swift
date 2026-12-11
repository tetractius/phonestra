import CoreMedia
import Foundation

public struct VideoFormatError: Error, CustomStringConvertible {
    public let what: String
    public let status: OSStatus
    public var description: String { "\(what) failed (OSStatus \(status))" }
}

/// CoreMedia plumbing between the stream contract (parameter sets + length-prefixed access units)
/// and `CMSampleBuffer`s that `AVSampleBufferDisplayLayer` decodes with VideoToolbox.
public enum VideoFormat {
    /// The length-prefix size of every frame (D-019).
    public static let nalLengthSize = 4

    /// Builds the format description the decoder needs from the stream's parameter sets.
    public static func makeFormatDescription(codec: VideoCodec, parameterSets: [Data]) throws -> CMVideoFormatDescription {
        guard !parameterSets.isEmpty else { throw VideoFormatError(what: "no parameter sets", status: kCMFormatDescriptionError_InvalidParameter) }
        // The CM functions take an array of pointers that must stay valid during the call:
        // copy all sets into one buffer and point into it.
        let joined = [UInt8](parameterSets.reduce(into: Data()) { $0.append($1) })
        let sizes = parameterSets.map(\.count)
        var formatDescription: CMVideoFormatDescription?
        let status: OSStatus = joined.withUnsafeBufferPointer { buffer in
            var offset = 0
            let pointers: [UnsafePointer<UInt8>] = sizes.map { size in
                defer { offset += size }
                return buffer.baseAddress! + offset
            }
            switch codec {
            case .h264:
                return CMVideoFormatDescriptionCreateFromH264ParameterSets(
                    allocator: kCFAllocatorDefault, parameterSetCount: sizes.count,
                    parameterSetPointers: pointers, parameterSetSizes: sizes,
                    nalUnitHeaderLength: Int32(nalLengthSize), formatDescriptionOut: &formatDescription)
            case .h265:
                return CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                    allocator: kCFAllocatorDefault, parameterSetCount: sizes.count,
                    parameterSetPointers: pointers, parameterSetSizes: sizes,
                    nalUnitHeaderLength: Int32(nalLengthSize), extensions: nil,
                    formatDescriptionOut: &formatDescription)
            }
        }
        guard status == noErr, let formatDescription else {
            throw VideoFormatError(what: "\(codec.rawValue) format description from \(sizes.count) parameter sets", status: status)
        }
        return formatDescription
    }

    /// Wraps one access unit in a sample buffer. One copy (`Data` → `CMBlockBuffer`), the copy
    /// D-019 accounts for; the block buffer then owns its memory and outlives `data`.
    ///
    /// - `displayImmediately`: sets `kCMSampleAttachmentKey_DisplayImmediately`, so the layer
    ///   shows each frame as soon as it is decoded instead of scheduling it on a timebase. That
    ///   is the lowest-latency mode, and it means pts only has to be monotonic, not "real".
    /// - Non-key frames get `kCMSampleAttachmentKey_NotSync`, so the renderer knows where it can
    ///   resume decoding after a flush.
    public static func makeSampleBuffer(data: Data, ptsUs: UInt64, keyFrame: Bool, format: CMVideoFormatDescription, displayImmediately: Bool = true) throws -> CMSampleBuffer {
        let length = data.count
        guard length > 0 else { throw VideoFormatError(what: "empty frame", status: kCMBlockBufferEmptyBBufErr) }

        var blockBuffer: CMBlockBuffer?
        var status = CMBlockBufferCreateWithMemoryBlock(
            allocator: kCFAllocatorDefault, memoryBlock: nil, blockLength: length,
            blockAllocator: kCFAllocatorDefault, customBlockSource: nil, offsetToData: 0,
            dataLength: length, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &blockBuffer)
        guard status == noErr, let blockBuffer else { throw VideoFormatError(what: "CMBlockBufferCreateWithMemoryBlock", status: status) }
        status = data.withUnsafeBytes { raw in
            CMBlockBufferReplaceDataBytes(with: raw.baseAddress!, blockBuffer: blockBuffer, offsetIntoDestination: 0, dataLength: length)
        }
        guard status == noErr else { throw VideoFormatError(what: "CMBlockBufferReplaceDataBytes", status: status) }

        var timing = CMSampleTimingInfo(
            duration: .invalid,
            presentationTimeStamp: CMTime(value: CMTimeValue(ptsUs), timescale: 1_000_000),
            decodeTimeStamp: .invalid)
        var sampleSize = length
        var sampleBuffer: CMSampleBuffer?
        status = CMSampleBufferCreateReady(
            allocator: kCFAllocatorDefault, dataBuffer: blockBuffer, formatDescription: format,
            sampleCount: 1, sampleTimingEntryCount: 1, sampleTimingArray: &timing,
            sampleSizeEntryCount: 1, sampleSizeArray: &sampleSize, sampleBufferOut: &sampleBuffer)
        guard status == noErr, let sampleBuffer else { throw VideoFormatError(what: "CMSampleBufferCreateReady", status: status) }

        if let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: true),
           CFArrayGetCount(attachments) > 0 {
            let dict = unsafeBitCast(CFArrayGetValueAtIndex(attachments, 0), to: CFMutableDictionary.self)
            if displayImmediately {
                set(dict, kCMSampleAttachmentKey_DisplayImmediately, kCFBooleanTrue)
            }
            set(dict, kCMSampleAttachmentKey_NotSync, keyFrame ? kCFBooleanFalse : kCFBooleanTrue)
        }
        return sampleBuffer
    }

    /// Codec, parameter sets and NAL length size of an existing format description (used by the
    /// file source to replay an MP4 through the same contract as the core).
    public static func parameterSets(of format: CMFormatDescription) throws -> (codec: VideoCodec, sets: [Data], nalLengthSize: Int) {
        let codec: VideoCodec
        switch CMFormatDescriptionGetMediaSubType(format) {
        case kCMVideoCodecType_H264: codec = .h264
        case kCMVideoCodecType_HEVC: codec = .h265
        case let other: throw VideoFormatError(what: "unsupported codec \(fourCC(other))", status: kCMFormatDescriptionError_InvalidParameter)
        }
        typealias Getter = (CMFormatDescription, Int, UnsafeMutablePointer<UnsafePointer<UInt8>?>?, UnsafeMutablePointer<Int>?, UnsafeMutablePointer<Int>?, UnsafeMutablePointer<Int32>?) -> OSStatus
        let get: Getter = codec == .h264 ? CMVideoFormatDescriptionGetH264ParameterSetAtIndex : CMVideoFormatDescriptionGetHEVCParameterSetAtIndex

        var count = 0
        var headerLength: Int32 = 0
        var status = get(format, 0, nil, nil, &count, &headerLength)
        guard status == noErr else { throw VideoFormatError(what: "parameter set count", status: status) }
        var sets: [Data] = []
        for index in 0..<count {
            var pointer: UnsafePointer<UInt8>?
            var size = 0
            status = get(format, index, &pointer, &size, nil, nil)
            guard status == noErr, let pointer else { throw VideoFormatError(what: "parameter set \(index)", status: status) }
            sets.append(Data(bytes: pointer, count: size))
        }
        return (codec, sets, Int(headerLength))
    }

    /// Pixel size of a format description.
    public static func dimensions(of format: CMFormatDescription) -> (width: Int, height: Int) {
        let d = CMVideoFormatDescriptionGetDimensions(format)
        return (Int(d.width), Int(d.height))
    }

    public static func fourCC(_ code: FourCharCode) -> String {
        let bytes = [24, 16, 8, 0].map { UInt8(truncatingIfNeeded: code >> $0) }
        return String(decoding: bytes, as: UTF8.self)
    }

    private static func set(_ dict: CFMutableDictionary, _ key: CFString, _ value: CFBoolean) {
        CFDictionarySetValue(dict, Unmanaged.passUnretained(key).toOpaque(), Unmanaged.passUnretained(value).toOpaque())
    }
}
