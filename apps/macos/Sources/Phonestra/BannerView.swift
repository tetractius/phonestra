import AppKit

/// A small bar at the top of the window offering one action, with a close button (Phase 4b:
/// "The phone is plugged in. [Switch to USB]"). Covers the content view but only the bar takes
/// clicks.
final class BannerView: NSView {
    private let bar = NSVisualEffectView()
    private let label = NSTextField(labelWithString: "")
    private let button = NSButton(title: "", target: nil, action: nil)
    private let close = NSButton(title: "", target: nil, action: nil)
    private var action: (() -> Void)?

    override init(frame: NSRect) {
        super.init(frame: frame)
        isHidden = true
        appearance = NSAppearance(named: .darkAqua)
        bar.material = .hudWindow
        bar.blendingMode = .withinWindow
        bar.state = .active
        bar.wantsLayer = true
        bar.layer?.cornerRadius = 12
        bar.layer?.masksToBounds = true
        addSubview(bar)
        label.font = .systemFont(ofSize: NSFont.systemFontSize)
        label.textColor = .labelColor
        button.bezelStyle = .push
        button.controlSize = .small
        button.target = self
        button.action = #selector(pressed)
        close.image = NSImage(systemSymbolName: "xmark", accessibilityDescription: "Close")
        close.isBordered = false
        close.target = self
        close.action = #selector(dismiss)
        let stack = NSStackView(views: [label, button, close])
        stack.orientation = .horizontal
        stack.spacing = 12
        stack.edgeInsets = NSEdgeInsets(top: 8, left: 16, bottom: 8, right: 12)
        stack.translatesAutoresizingMaskIntoConstraints = false
        bar.addSubview(stack)
        bar.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: bar.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: bar.trailingAnchor),
            stack.topAnchor.constraint(equalTo: bar.topAnchor),
            stack.bottomAnchor.constraint(equalTo: bar.bottomAnchor),
            bar.centerXAnchor.constraint(equalTo: centerXAnchor),
            bar.topAnchor.constraint(equalTo: topAnchor, constant: 12),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    func show(_ text: String, button title: String, action: @escaping () -> Void) {
        label.stringValue = text
        button.title = title
        self.action = action
        isHidden = false
    }

    func hide() {
        isHidden = true
        action = nil
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        guard !isHidden, bar.frame.contains(convert(point, from: superview)) else { return nil }
        return super.hitTest(point)
    }

    @objc private func pressed() {
        let action = action
        hide()
        action?()
    }

    @objc private func dismiss() {
        hide()
    }
}
