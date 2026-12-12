import AppKit
import PhonestraKit

/// Where the visual ⌥Tab switcher is drawn (MainWindowController).
@MainActor
protocol SwitcherPresenting: AnyObject {
    func showSwitcher(_ windows: [PhoneWindow], selected: Int)
    func selectInSwitcher(_ index: Int)
    func hideSwitcher()
}

/// The visual app switcher (D-022): a HUD centred over the video with one tile per phone window
/// (app icon), the selected one highlighted and its name below. Clicking a tile picks it.
/// Drawn by the Mac, not the phone, so it appears at once and needs nothing from One UI.
final class SwitcherView: NSView {
    var onChoose: ((Int) -> Void)?

    private let background = NSVisualEffectView()
    private let row = NSStackView()
    private let label = NSTextField(labelWithString: "")
    private var tiles: [Tile] = []
    private var windows: [PhoneWindow] = []
    private var selected = 0

    private static let padding: CGFloat = 18
    private static let maxTile: CGFloat = 112
    private static let labelHeight: CGFloat = 30

    override init(frame: NSRect) {
        super.init(frame: frame)
        isHidden = true
        background.material = .hudWindow
        background.blendingMode = .withinWindow
        background.state = .active
        background.wantsLayer = true
        background.layer?.cornerRadius = 22
        background.layer?.masksToBounds = true
        addSubview(background)
        row.orientation = .horizontal
        row.spacing = 0
        background.addSubview(row)
        label.font = .systemFont(ofSize: 15, weight: .semibold)
        label.textColor = .white
        label.alignment = .center
        label.lineBreakMode = .byTruncatingTail
        background.addSubview(label)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    func show(_ windows: [PhoneWindow], selected: Int) {
        self.windows = windows
        tiles.forEach { $0.removeFromSuperview() }
        tiles = windows.enumerated().map { i, window in
            let tile = Tile(window: window)
            tile.onClick = { [weak self] in self?.onChoose?(i) }
            row.addArrangedSubview(tile)
            return tile
        }
        isHidden = false
        select(selected)
        needsLayout = true
    }

    func select(_ index: Int) {
        guard tiles.indices.contains(index) else { return }
        selected = index
        for (i, tile) in tiles.enumerated() { tile.isSelected = i == index }
        label.stringValue = windows[index].label
    }

    func hide() {
        isHidden = true
        tiles.forEach { $0.removeFromSuperview() }
        tiles = []
        windows = []
    }

    /// Covers the content view (autoresized) but only the HUD takes clicks.
    override func layout() {
        super.layout()
        guard !tiles.isEmpty else { return }
        let available = bounds.width * 0.92 - 2 * Self.padding
        let side = max(40, min(Self.maxTile, floor(available / CGFloat(tiles.count))))
        for tile in tiles { tile.side = side }
        let width = side * CGFloat(tiles.count) + 2 * Self.padding
        let height = side + Self.labelHeight + 2 * Self.padding
        background.frame = CGRect(x: ((bounds.width - width) / 2).rounded(), y: ((bounds.height - height) / 2).rounded(),
                                  width: width, height: height)
        row.frame = CGRect(x: Self.padding, y: Self.padding + Self.labelHeight, width: side * CGFloat(tiles.count), height: side)
        label.frame = CGRect(x: Self.padding, y: Self.padding, width: width - 2 * Self.padding, height: Self.labelHeight - 6)
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        guard !isHidden, background.frame.contains(convert(point, from: superview)) else { return nil }
        return super.hitTest(point)
    }

    /// One window: the app icon on a rounded highlight when selected.
    private final class Tile: NSView {
        var onClick: (() -> Void)?
        var isSelected = false { didSet { needsDisplay = true } }
        var side: CGFloat = 112 {
            didSet {
                guard side != oldValue else { return }
                invalidateIntrinsicContentSize()
                needsLayout = true
            }
        }

        private let imageView = NSImageView()

        init(window: PhoneWindow) {
            super.init(frame: .zero)
            imageView.imageScaling = .scaleProportionallyUpOrDown
            imageView.image = NSImage(data: window.icon)
                ?? NSImage(systemSymbolName: "app.dashed", accessibilityDescription: window.label)
            imageView.contentTintColor = .white
            imageView.toolTip = window.label
            addSubview(imageView)
            setAccessibilityLabel(window.label)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("not used") }

        override var intrinsicContentSize: NSSize { NSSize(width: side, height: side) }

        override func layout() {
            super.layout()
            imageView.frame = bounds.insetBy(dx: side * 0.14, dy: side * 0.14)
        }

        override func draw(_ dirtyRect: NSRect) {
            guard isSelected else { return }
            NSColor.white.withAlphaComponent(0.22).setFill()
            NSBezierPath(roundedRect: bounds.insetBy(dx: 3, dy: 3), xRadius: 16, yRadius: 16).fill()
        }

        override func mouseDown(with event: NSEvent) {
            onClick?()
        }
    }
}
