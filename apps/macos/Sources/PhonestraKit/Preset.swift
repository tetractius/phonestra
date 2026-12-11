import CoreGraphics

/// Size and density of the phone-side virtual display (D-012). Mirrors
/// `phonestra_core::preset::Preset` (crates/phonestra-core/src/preset.rs).
public struct Preset: Hashable, Sendable, CustomStringConvertible {
    public let width: Int
    public let height: Int
    public let dpi: Int

    public init(width: Int, height: Int, dpi: Int) {
        self.width = width
        self.height = height
        self.dpi = dpi
    }

    /// 1920x1200 at 200 dpi (D-012, FINDINGS §2).
    public static let `default` = Preset(width: 1920, height: 1200, dpi: 200)

    /// Menu order, the same as the core's `Preset::BUILTIN`.
    public static let builtin: [Preset] = [
        Preset(width: 1920, height: 1200, dpi: 200),
        Preset(width: 1920, height: 1080, dpi: 200),
        Preset(width: 1280, height: 720, dpi: 160),
        Preset(width: 3840, height: 2160, dpi: 400),
    ]

    /// "1920×1200"
    public var sizeLabel: String { "\(width)×\(height)" }

    /// "1920×1200 · 200 dpi", plus " (Default)" for the default preset.
    public var menuTitle: String {
        let base = "\(sizeLabel) · \(dpi) dpi"
        return self == .default ? base + " (Default)" : base
    }

    /// "1920x1200/200": the core's and the server's syntax; also how the app stores it.
    public var storageValue: String { "\(width)x\(height)/\(dpi)" }

    /// Parses `storageValue`. Only accepts built-in presets, so a stale or edited default can't
    /// select something the menu doesn't offer.
    public init?(storageValue: String) {
        guard let preset = Preset.builtin.first(where: { $0.storageValue == storageValue }) else { return nil }
        self = preset
    }

    public var pixelSize: CGSize { CGSize(width: width, height: height) }

    public var description: String { storageValue }
}
