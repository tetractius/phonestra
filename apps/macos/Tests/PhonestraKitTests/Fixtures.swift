import Foundation

/// Real parameter sets (no start codes), as the core sends them.
enum Fixtures {
    /// From the phone's HEVC encoder at 1920×1200 (SM-S928B): VPS, SPS, PPS.
    static let hevc1920x1200: [Data] = [
        hex("40010c01ffff216000000300b00000030000030096ac09"),
        hex("420101216000000300b00000030000030096a003c0801307c4e5aee4c92ea6a02020205da14250"),
        hex("4401c0e30f0941ef6128"),
    ]

    /// From an x264 encode at 1280×720 (High profile): SPS, PPS.
    static let h264_1280x720: [Data] = [
        hex("67640020acb200a00b74d4040405000003031f000127500f183248"),
        hex("68ebc3cb22c0"),
    ]

    static func hex(_ string: String) -> Data {
        var data = Data()
        var index = string.startIndex
        while index < string.endIndex {
            let next = string.index(index, offsetBy: 2)
            data.append(UInt8(string[index..<next], radix: 16)!)
            index = next
        }
        return data
    }
}
