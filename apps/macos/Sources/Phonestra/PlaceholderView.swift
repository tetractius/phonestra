import AppKit

/// What the window shows when there is no video: a message and a button, or a spinner.
final class PlaceholderView: NSView {
    enum Mode {
        case message(String, button: String)
        case progress(String, button: String?)
    }

    var onButton: (() -> Void)?

    private let label = NSTextField(wrappingLabelWithString: "")
    private let spinner = NSProgressIndicator()
    private let button = NSButton(title: "", target: nil, action: nil)

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.backgroundColor = NSColor.black.cgColor
        appearance = NSAppearance(named: .darkAqua) // light text and dark controls on black

        label.alignment = .center
        label.font = .systemFont(ofSize: NSFont.systemFontSize + 2)
        label.textColor = .secondaryLabelColor
        label.preferredMaxLayoutWidth = 360
        spinner.style = .spinning
        spinner.controlSize = .regular
        button.bezelStyle = .push
        button.keyEquivalent = "\r"
        button.target = self
        button.action = #selector(buttonPressed)

        let stack = NSStackView(views: [spinner, label, button])
        stack.orientation = .vertical
        stack.alignment = .centerX
        stack.spacing = 16
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: centerYAnchor),
            stack.leadingAnchor.constraint(greaterThanOrEqualTo: leadingAnchor, constant: 24),
            label.widthAnchor.constraint(lessThanOrEqualToConstant: 360),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    func show(_ mode: Mode) {
        switch mode {
        case .message(let text, let title):
            label.stringValue = text
            spinner.stopAnimation(nil)
            spinner.isHidden = true
            button.title = title
            button.isHidden = false
        case .progress(let text, let title):
            label.stringValue = text
            spinner.isHidden = false
            spinner.startAnimation(nil)
            button.title = title ?? ""
            button.isHidden = title == nil
        }
    }

    @objc private func buttonPressed() { onButton?() }
}
