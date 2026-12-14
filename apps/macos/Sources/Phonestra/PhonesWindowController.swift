import AppKit
import PhonestraKit

/// What the phone scanner needs from the core (D-024). Both calls block (adb): off the main thread.
protocol WifiScanning: AnyObject, Sendable {
    /// Phones on this network with Wireless debugging on (never open `_adb._tcp` ports).
    func scanWifiPhones() throws -> [WifiPhone]
    /// `adb connect` to a paired phone adb's mDNS hasn't connected yet; refuses unpaired ones.
    func connectWifiPhone(deviceId: String) throws
}

/// Device ▸ Phones on Wi-Fi… (D-024): every phone on this network with Wireless debugging on,
/// refreshed every 2 s. Paired phones connect with one click; others pair first (the code or QR
/// on that phone is the owner's consent). Phones with an open, unencrypted adb port are never
/// listed.
@MainActor
final class PhonesWindowController: NSWindowController, NSWindowDelegate {
    private static var shared: PhonesWindowController?

    static func show(session: SessionController) {
        guard let scanner = SourceFactory.makeScanner() else { return }
        let first = shared == nil
        let controller = shared ?? PhonesWindowController(scanner: scanner, session: session)
        shared = controller
        controller.showWindow(nil)
        if first { controller.window?.center() }
        NSApp.activate()
        controller.startScanning()
    }

    /// Dev action `phonesConnectFirst`: the first row's button.
    static func pressFirstRow() {
        guard let shared, let button = shared.rows.arrangedSubviews.first?.subviews.compactMap({ $0 as? NSButton }).first else {
            Log.shared.warn("phones on Wi-Fi: no row to press", tag: "dev")
            return
        }
        shared.rowButton(button)
    }

    /// The session changed (connected, switched, disconnected): refresh the buttons.
    static func sessionChanged() {
        shared?.rebuild()
    }

    private let scanner: WifiScanning
    private weak var session: SessionController?
    private let rows = NSStackView()
    private let status = NSTextField(wrappingLabelWithString: "")
    private var timer: Timer?
    private var scanning = false
    private var phones: [WifiPhone]?
    private var list = WifiPhoneList()

    private init(scanner: WifiScanning, session: SessionController) {
        self.scanner = scanner
        self.session = session
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 480, height: 320), styleMask: [.titled, .closable, .resizable],
                              backing: .buffered, defer: false)
        window.title = "Phones on Wi-Fi"
        window.isReleasedWhenClosed = false
        window.minSize = NSSize(width: 420, height: 240)
        super.init(window: window)
        window.delegate = self
        build()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    private func build() {
        let intro = NSTextField(wrappingLabelWithString: "Phones on this Wi-Fi with Wireless debugging on. A paired phone connects with one click; another pairs once, with a code or QR code shown on it.")
        intro.textColor = .secondaryLabelColor
        rows.orientation = .vertical
        rows.alignment = .leading
        rows.spacing = 10
        status.textColor = .secondaryLabelColor
        let note = NSTextField(wrappingLabelWithString: "Only encrypted Wireless debugging is listed. Devices with an open, unencrypted adb port are never shown or connected to.")
        note.textColor = .tertiaryLabelColor
        note.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        let byAddress = NSButton(title: "Connect by Address…", target: self, action: #selector(connectByAddress))
        byAddress.bezelStyle = .push
        let content = NSStackView(views: [intro, rows, status, byAddress, note])
        content.orientation = .vertical
        content.alignment = .leading
        content.spacing = 14
        content.edgeInsets = NSEdgeInsets(top: 20, left: 22, bottom: 20, right: 22)
        for label in [intro, status, note] {
            label.preferredMaxLayoutWidth = 430
        }
        rows.widthAnchor.constraint(equalTo: content.widthAnchor, constant: -44).isActive = true
        window?.contentView = content
        setStatus("Looking for phones…")
    }

    // MARK: - Scanning

    private func startScanning() {
        timer?.invalidate()
        scan()
        timer = scheduleOnMain(after: 2, repeats: true) { [weak self] _ in self?.scan() }
    }

    private func scan() {
        guard !scanning else { return }
        scanning = true
        let scanner = scanner
        DispatchQueue.global(qos: .userInitiated).async {
            let result = Result { try scanner.scanWifiPhones() }
            onMainRunLoop {
                self.scanning = false
                switch result {
                case .success(let scanned):
                    let found = self.list.update(scanned)
                    if found != self.phones {
                        Log.shared.info("phones on Wi-Fi: \(found.count) (paired \(found.filter(\.paired).count), connected \(found.filter(\.connected).count), showing a code \(found.filter { $0.pairingHostPort != nil }.count))", tag: "ui")
                        self.phones = found
                        self.rebuild()
                    }
                case .failure(let error):
                    self.setStatus("Couldn't look for phones: \((error as? StreamError)?.message ?? error.localizedDescription)")
                }
            }
        }
    }

    func windowWillClose(_ notification: Notification) {
        timer?.invalidate()
        timer = nil
    }

    // MARK: - Rows

    private func rebuild() {
        rows.arrangedSubviews.forEach { $0.removeFromSuperview() }
        guard let phones else { return }
        if phones.isEmpty {
            setStatus("No phones found yet. On the phone: Settings › Developer options › Wireless debugging: On, on the same Wi-Fi as this Mac. If it's on and still not listed, this Wi-Fi may not pass phones' announcements: use Connect by Address.")
            return
        }
        setStatus(phones.count == 1 ? "1 phone found." : "\(phones.count) phones found.")
        for (index, phone) in phones.enumerated() {
            rows.addArrangedSubview(row(for: phone, index: index))
        }
    }

    private func row(for phone: WifiPhone, index: Int) -> NSView {
        let icon = NSImageView(image: NSImage(systemSymbolName: "iphone", accessibilityDescription: nil) ?? NSImage())
        icon.symbolConfiguration = .init(pointSize: 22, weight: .regular)
        icon.contentTintColor = phone.paired ? .labelColor : .secondaryLabelColor
        let name = NSTextField(labelWithString: phone.displayName)
        name.font = .boldSystemFont(ofSize: NSFont.systemFontSize)
        let detail = NSTextField(labelWithString: "\(phone.detail) — \(phone.status)")
        detail.textColor = .secondaryLabelColor
        detail.lineBreakMode = .byTruncatingMiddle
        let labels = NSStackView(views: [name, detail])
        labels.orientation = .vertical
        labels.alignment = .leading
        labels.spacing = 2

        let button = NSButton(title: "", target: self, action: #selector(rowButton(_:)))
        button.bezelStyle = .push
        button.tag = index
        switch phone.action(sessionDeviceId: session?.sessionDeviceId, sessionTransport: session?.currentTransport) {
        case .inUse:
            button.title = "In Use"
            button.isEnabled = false
        case .connect:
            button.title = "Connect"
            button.isEnabled = session?.canSwitchPhones ?? false
        case .pair:
            button.title = "Pair…"
        case .find:
            button.title = "Find…"
        }

        let spacer = NSView()
        spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)
        labels.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let row = NSStackView(views: [icon, labels, spacer, button])
        row.orientation = .horizontal
        row.alignment = .centerY
        row.spacing = 12
        return row
    }

    @objc private func rowButton(_ sender: NSButton) {
        guard let phones, phones.indices.contains(sender.tag), let session else { return }
        let phone = phones[sender.tag]
        switch phone.action(sessionDeviceId: session.sessionDeviceId, sessionTransport: session.currentTransport) {
        case .inUse:
            break
        case .connect:
            Log.shared.info("phones on Wi-Fi: connect \(phone.displayName)", tag: "ui")
            session.connectOverWifi(deviceId: phone.deviceId)
            NSApp.sendAction(#selector(AppDelegate.showMainWindow(_:)), to: nil, from: self)
        case .pair:
            Log.shared.info("phones on Wi-Fi: pair (\(phone.pairingHostPort == nil ? "QR" : "code"))", tag: "ui")
            PairingWindowController.show(codeAddress: phone.pairingHostPort)
        case .find:
            Log.shared.info("phones on Wi-Fi: find \(phone.displayName) by address", tag: "ui")
            AddressWindowController.show(session: session, deviceId: phone.deviceId)
        }
    }

    @objc private func connectByAddress() {
        guard let session else { return }
        AddressWindowController.show(session: session)
    }

    private func setStatus(_ text: String) {
        status.stringValue = text
    }
}
