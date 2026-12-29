import CoreGraphics

/// Size math for the aspect-locked window. All sizes are window *content* sizes in points unless
/// a name says pixels.
public enum WindowGeometry {
    /// Largest size with `aspect` that fits in `bounds`, rounded down to whole points.
    public static func fit(aspect: CGSize, in bounds: CGSize) -> CGSize {
        guard aspect.width > 0, aspect.height > 0, bounds.width > 0, bounds.height > 0 else { return .zero }
        let scale = min(bounds.width / aspect.width, bounds.height / aspect.height)
        var size = CGSize(width: (aspect.width * scale).rounded(.down), height: (aspect.height * scale).rounded(.down))
        // Rounding the limiting side down can leave the other side one point too large for the
        // ratio; recompute it from the limiting side.
        if bounds.width / aspect.width <= bounds.height / aspect.height {
            size.height = (size.width * aspect.height / aspect.width).rounded(.down)
        } else {
            size.width = (size.height * aspect.width / aspect.height).rounded(.down)
        }
        return size
    }

    /// Content size that fits `fraction` of a screen's visible frame, once the window's
    /// decorations (`chrome`: frame size minus content size, i.e. the title bar) are added.
    public static func fitContent(aspect: CGSize, visibleFrame: CGSize, chrome: CGSize, fraction: CGFloat = 1) -> CGSize {
        fit(aspect: aspect, in: CGSize(width: visibleFrame.width * fraction - chrome.width,
                                      height: visibleFrame.height * fraction - chrome.height))
    }

    /// Content size that shows `pixels` 1:1 on a screen with `backingScale` (2 on Retina:
    /// 1920×1200 px → 960×600 pt).
    public static func actualSize(pixels: CGSize, backingScale: CGFloat) -> CGSize {
        let scale = backingScale > 0 ? backingScale : 1
        return CGSize(width: (pixels.width / scale).rounded(), height: (pixels.height / scale).rounded())
    }

    /// Same width, height for the new aspect (what the window does when a new video size arrives).
    public static func keepingWidth(_ size: CGSize, aspect: CGSize) -> CGSize {
        guard aspect.width > 0 else { return size }
        return CGSize(width: size.width, height: (size.width * aspect.height / aspect.width).rounded())
    }

    /// The content size for a new video aspect (D-027). Same width, as for a DeX preset switch;
    /// but when the picture turns between portrait and landscape (the phone's screen rotating),
    /// the **longer side** stays, so a tall phone window turns into a wide one of the same
    /// length rather than a sliver.
    public static func adapting(_ size: CGSize, from old: CGSize, to aspect: CGSize) -> CGSize {
        guard aspect.width > 0, aspect.height > 0 else { return size }
        let wasPortrait = old.height > old.width
        let isPortrait = aspect.height > aspect.width
        guard wasPortrait != isPortrait else { return keepingWidth(size, aspect: aspect) }
        let long = max(size.width, size.height)
        return isPortrait
            ? CGSize(width: (long * aspect.width / aspect.height).rounded(), height: long)
            : CGSize(width: long, height: (long * aspect.height / aspect.width).rounded())
    }

    /// Whether two pixel sizes have the same aspect ratio (exact, integer sizes).
    public static func sameAspect(_ a: CGSize, _ b: CGSize) -> Bool {
        a.width * b.height == b.width * a.height
    }

    /// A frame of `size` whose top-left corner stays where `old`'s was (AppKit's origin is
    /// bottom-left, so growing a window would otherwise push its title bar up).
    public static func anchoredTopLeft(_ old: CGRect, size: CGSize) -> CGRect {
        CGRect(x: old.minX, y: old.maxY - size.height, width: size.width, height: size.height)
    }

    /// `rect` centered in `container`.
    public static func centered(_ size: CGSize, in container: CGRect) -> CGRect {
        CGRect(x: (container.midX - size.width / 2).rounded(), y: (container.midY - size.height / 2).rounded(),
               width: size.width, height: size.height)
    }
}

/// Window title: "Phonestra — Galaxy S24 Ultra — 1920×1200".
public enum WindowTitle {
    public static func make(deviceName: String?, width: Int?, height: Int?) -> String {
        var parts = ["Phonestra"]
        if let deviceName, !deviceName.isEmpty { parts.append(deviceName) }
        if let width, let height { parts.append("\(width)×\(height)") }
        return parts.joined(separator: " — ")
    }

    /// The subtitle while streaming: "Wi-Fi · 60 fps · 7.9 Mbit/s" (transport and bit rate when
    /// known; the bit rate only on Wi-Fi, where it matters).
    public static func streaming(transport: PhoneTransport?, fps rate: Double, kbitPerSecond: Double) -> String {
        var parts: [String] = []
        if let transport { parts.append(transport.rawValue) }
        parts.append(fps(rate))
        if transport == .wifi { parts.append(String(format: "%.1f Mbit/s", kbitPerSecond / 1000)) }
        return parts.joined(separator: " · ")
    }

    /// "60 fps" (one decimal below 10 so a nearly idle desktop doesn't read "0 fps").
    public static func fps(_ rate: Double) -> String {
        rate < 9.95 ? String(format: "%.1f fps", rate) : String(format: "%.0f fps", rate)
    }
}
