import Foundation

/// Helpers for length-prefixed NAL units (the AVCC/HVCC sample format the core delivers, D-019).
/// No Annex-B parsing: the core converts before the data reaches Swift.
public enum NALUnits {
    /// Joins NAL units, each preceded by its big-endian length in `prefixLength` bytes.
    public static func lengthPrefixed(_ units: [Data], prefixLength: Int = 4) -> Data {
        var out = Data(capacity: units.reduce(0) { $0 + $1.count + prefixLength })
        for unit in units {
            appendLength(unit.count, prefixLength: prefixLength, to: &out)
            out.append(unit)
        }
        return out
    }

    /// Splits a length-prefixed access unit. `nil` if a length runs past the end, a unit is
    /// empty, or nothing is left over for a prefix.
    public static func split(lengthPrefixed data: Data, prefixLength: Int = 4) -> [Data]? {
        guard (1...4).contains(prefixLength) else { return nil }
        var units: [Data] = []
        var offset = data.startIndex
        while offset < data.endIndex {
            guard data.endIndex - offset >= prefixLength else { return nil }
            var length = 0
            for i in 0..<prefixLength { length = length << 8 | Int(data[offset + i]) }
            offset += prefixLength
            guard length > 0, data.endIndex - offset >= length else { return nil }
            units.append(data[offset..<offset + length])
            offset += length
        }
        return units
    }

    /// Re-encodes the length prefixes (MP4 files may use 1, 2 or 4 bytes; we always hand
    /// VideoToolbox 4, which is what the format description says).
    public static func convertPrefix(_ data: Data, from: Int, to: Int) -> Data? {
        if from == to { return data }
        guard let units = split(lengthPrefixed: data, prefixLength: from) else { return nil }
        let maxLength = to == 4 ? Int(UInt32.max) : (1 << (8 * to)) - 1
        guard units.allSatisfy({ $0.count <= maxLength }) else { return nil }
        return lengthPrefixed(units, prefixLength: to)
    }

    /// True if the bytes start with an Annex-B start code (00 00 01 or 00 00 00 01). Only
    /// meaningful for a bare NAL unit (a parameter set): a 4-byte length prefix of 256–511 starts
    /// with 00 00 01 too.
    public static func startsWithStartCode(_ data: Data) -> Bool {
        let b = [UInt8](data.prefix(4))
        if b.count >= 3, b[0] == 0, b[1] == 0, b[2] == 1 { return true }
        return b.count == 4 && b[0] == 0 && b[1] == 0 && b[2] == 0 && b[3] == 1
    }

    /// True if an access unit is Annex-B rather than length-prefixed: it starts with a start code
    /// *and* doesn't parse as length-prefixed NAL units. The core should never send that; the
    /// renderer checks the first frame after a config so an integration mistake is obvious in
    /// the log.
    public static func looksLikeAnnexB(_ data: Data) -> Bool {
        startsWithStartCode(data) && split(lengthPrefixed: data) == nil
    }

    /// `nal_unit_type` from the first header byte: 5 bits in H.264, 6 bits in H.265.
    public static func unitType(_ unit: Data, codec: VideoCodec) -> UInt8? {
        guard let first = unit.first else { return nil }
        switch codec {
        case .h264: return first & 0x1F
        case .h265: return (first >> 1) & 0x3F
        }
    }

    /// The parameter-set types the contract promises, in order.
    public static func expectedParameterSetTypes(_ codec: VideoCodec) -> [UInt8] {
        switch codec {
        case .h264: [7, 8] // SPS, PPS
        case .h265: [32, 33, 34] // VPS, SPS, PPS
        }
    }

    /// A problem description, or nil if `sets` are the expected types in the expected order.
    /// H.264 may carry extra SPS/PPS; VideoToolbox accepts them, so only the order of the first
    /// ones is checked.
    public static func checkParameterSets(_ sets: [Data], codec: VideoCodec) -> String? {
        let expected = expectedParameterSetTypes(codec)
        let actual = sets.map { unitType($0, codec: codec) ?? 255 }
        guard actual.count >= expected.count, Array(actual.prefix(expected.count)) == expected else {
            return "\(codec.rawValue) parameter sets have NAL types \(actual), expected \(expected)"
        }
        if sets.contains(where: startsWithStartCode) { return "parameter sets contain start codes" }
        return nil
    }

    private static func appendLength(_ length: Int, prefixLength: Int, to out: inout Data) {
        for i in stride(from: prefixLength - 1, through: 0, by: -1) {
            out.append(UInt8(truncatingIfNeeded: length >> (8 * i)))
        }
    }
}
