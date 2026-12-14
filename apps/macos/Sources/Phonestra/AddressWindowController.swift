import AppKit
import PhonestraKit

/// Where Phonestra last reached a paired phone over Wi-Fi (D-026).
struct RememberedAddress: Sendable {
    var deviceId: String
    var ip: String
    /// 0 when unknown.
    var port: Int
    var model: String?
    var seen: Date

    var name: String { model ?? "your phone" }
}

/// How a port scan ended.
enum PortScanResult: Sendable {
    /// Found and connected: the phone's id.
    case found(deviceId: String)
    case notFound
    case cancelled
}

/// What reaching a phone without its announcements needs from the core (D-026). All calls block
/// (adb, the network): off the main thread.
protocol WifiReaching: AnyObject, Sendable {
    /// The paired phone's last address (any phone when nil).
    func rememberedAddress(deviceId: String?) -> RememberedAddress?
    /// `adb connect` to a typed address, after checking it is Wireless debugging (and, with
    /// `expect`, that phone). Returns the phone's id.
    func connectAddress(_ hostPort: String, expect deviceId: String?) throws -> String
    /// Through the cable: connect the phone's Wireless debugging by the port it reports. Nil:
    /// Wireless debugging is off.
    func connectOverCable(deviceId: String) throws -> String?
    /// The remembered `ip:port`, if the phone still answers there (no scan). Returns its id.
    func reconnectRemembered(deviceId: String?) -> String?
    /// A port scan of the phone's remembered address. Only after the user agreed to it.
    func findByScanning(deviceId: String, progress: @escaping @Sendable (Double) -> Void,
                        cancelled: @escaping @Sendable () -> Bool) throws -> PortScanResult
}

/// Device ▸ Connect by Address… (D-026): for networks that drop the phone's announcements, so
/// adb never learns its Wireless debugging port. Type the "IP address & Port" the phone shows,
/// or, after a clear warning, let Phonestra scan the phone's last address for it.
@MainActor
final class AddressWindowController: NSWindowController, NSWindowDelegate {
    private static var shared: AddressWindowController?

    /// `deviceId`: the phone to find (its remembered address fills the field); nil: the most
    /// recent one.
    static func show(session: SessionController, deviceId: String? = nil) {
        guard let reacher = SourceFactory.makeReacher() else { return }
        let first = shared == nil
        let controller = shared ?? AddressWindowController(reacher: reacher, session: session)
        shared = controller
        controller.showWindow(nil)
        if first { controller.window?.center() }
        NSApp.activate()
        controller.load(deviceId: deviceId)
    }

    /// Dev action `connectAddress`: type `address` and press Connect.
    static func devConnect(session: SessionController, address: String) {
        show(session: session)
        shared?.addressField.stringValue = address
        shared?.connectTyped()
    }

    /// Dev actions `addressWindow` / `askScan`: the window, and its warning (for a look).
    static func devShow(session: SessionController, ask: Bool) {
        show(session: session)
        guard ask, let shared else { return }
        // The remembered address loads in the background first.
        scheduleOnMain(after: 0.5) { _ in shared.askToScan() }
    }

    /// Dev action `findPhone`: the scan, without the question (the test run is the consent).
    static func devScan(session: SessionController) {
        show(session: session)
        scheduleOnMain(after: 0.5) { _ in shared?.startScan() }
    }

    private let reacher: WifiReaching
    private weak var session: SessionController?
    private let addressField = NSTextField()
    private let connectButton = NSButton(title: "Connect", target: nil, action: nil)
    private let scanText = NSTextField(wrappingLabelWithString: "")
    private let scanButton = NSButton(title: "Find the Port Automatically…", target: nil, action: nil)
    private let progress = NSProgressIndicator()
    private let status = NSTextField(wrappingLabelWithString: "")
    private let cancelButton = NSButton(title: "Stop", target: nil, action: nil)
    private var target: RememberedAddress?
    private var busy = false
    private let cancelFlag = CancelFlag()

    private init(reacher: WifiReaching, session: SessionController) {
        self.reacher = reacher
        self.session = session
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 500, height: 380), styleMask: [.titled, .closable],
                              backing: .buffered, defer: false)
        window.title = "Connect by Address"
        window.isReleasedWhenClosed = false
        super.init(window: window)
        window.delegate = self
        build()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    private func build() {
        let intro = NSTextField(wrappingLabelWithString: "For a paired phone that doesn't show up by itself. Some Wi-Fi networks don't pass the announcements phones make, so Phonestra can't learn the port the phone uses.")
        intro.textColor = .secondaryLabelColor
        let steps = NSTextField(wrappingLabelWithString: "On the phone: Settings › Developer options › Wireless debugging. Type the address shown under “IP address & Port” (the port changes every time Wireless debugging is turned on).")
        addressField.placeholderString = "e.g. 192.168.1.20:37123"
        addressField.font = .monospacedSystemFont(ofSize: NSFont.systemFontSize, weight: .regular)
        addressField.target = self
        addressField.action = #selector(connectTyped)
        connectButton.target = self
        connectButton.action = #selector(connectTyped)
        connectButton.keyEquivalent = "\r"
        let typed = NSStackView(views: [addressField, connectButton])
        typed.orientation = .horizontal
        typed.spacing = 8
        addressField.widthAnchor.constraint(greaterThanOrEqualToConstant: 240).isActive = true

        let separator = NSBox()
        separator.boxType = .separator
        scanText.textColor = .secondaryLabelColor
        scanButton.target = self
        scanButton.action = #selector(askToScan)
        progress.isIndeterminate = false
        progress.minValue = 0
        progress.maxValue = 1
        progress.isHidden = true
        cancelButton.target = self
        cancelButton.action = #selector(stopScan)
        cancelButton.isHidden = true
        let scanRow = NSStackView(views: [scanButton, progress, cancelButton])
        scanRow.orientation = .horizontal
        scanRow.spacing = 8
        progress.widthAnchor.constraint(equalToConstant: 160).isActive = true

        status.textColor = .secondaryLabelColor
        let content = NSStackView(views: [intro, steps, typed, separator, scanText, scanRow, status])
        content.orientation = .vertical
        content.alignment = .leading
        content.spacing = 12
        content.edgeInsets = NSEdgeInsets(top: 20, left: 22, bottom: 20, right: 22)
        for label in [intro, steps, scanText, status] {
            label.preferredMaxLayoutWidth = 456
        }
        separator.widthAnchor.constraint(equalTo: content.widthAnchor, constant: -44).isActive = true
        window?.contentView = content
    }

    private func load(deviceId: String?) {
        guard !busy else { return }
        setStatus("")
        let reacher = reacher
        DispatchQueue.global(qos: .userInitiated).async {
            let remembered = reacher.rememberedAddress(deviceId: deviceId)
            onMainRunLoop {
                self.target = remembered
                if let remembered {
                    if self.addressField.stringValue.isEmpty { self.addressField.stringValue = "\(remembered.ip):" }
                    self.scanText.stringValue = "Or let Phonestra look for the port: it tries the ports of \(remembered.ip), where \(remembered.name) was last seen, until it finds Wireless debugging."
                    self.scanButton.isEnabled = true
                } else {
                    self.scanText.stringValue = "Phonestra can also look for the port by itself, once it knows the phone's address: it learns it when the phone pairs or connects over Wi-Fi."
                    self.scanButton.isEnabled = false
                }
                self.window?.makeFirstResponder(self.addressField)
                self.addressField.currentEditor()?.moveToEndOfDocument(nil)
            }
        }
    }

    // MARK: - Typed address

    @objc private func connectTyped() {
        guard !busy else { return }
        let address = addressField.stringValue.trimmingCharacters(in: .whitespaces)
        guard let colon = address.lastIndex(of: ":"), Int(address[address.index(after: colon)...]) != nil else {
            return setStatus("Type the address with its port, as the phone shows it (e.g. 192.168.1.20:37123).")
        }
        setBusy(true)
        setStatus("Connecting to \(address)…")
        Log.shared.info("connect by address", tag: "ui")
        let reacher = reacher
        DispatchQueue.global(qos: .userInitiated).async {
            let result = Result { try reacher.connectAddress(address, expect: nil) }
            onMainRunLoop { self.finished(result.map { PortScanResult.found(deviceId: $0) }) }
        }
    }

    // MARK: - Scan (after the warning)

    @objc private func askToScan() {
        guard !busy, let target else { return }
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = "Scan the phone's network ports?"
        alert.informativeText = """
            To find Wireless debugging, Phonestra will try the network ports of \(target.ip) one by one (\(target.name), last seen \(Self.when(target.seen))). It takes up to about 40 seconds and contacts no other device.

            This is a port scan. On office, school or other managed networks, security monitoring can flag port scans as an attack and alert the network's administrators. Only scan on a network you trust, such as your home network. Otherwise, type the port shown on the phone instead.
            """
        alert.addButton(withTitle: "Scan")
        alert.addButton(withTitle: "Cancel")
        // Return means Cancel: a stray Return (typing in another app as this window
        // comes forward) must never start a port scan. Found in testing.
        alert.buttons[0].keyEquivalent = ""
        alert.buttons[1].keyEquivalent = "\r"
        guard let window else { return }
        alert.beginSheetModal(for: window) { [weak self] response in
            guard response == .alertFirstButtonReturn else {
                Log.shared.info("port scan declined", tag: "ui")
                return
            }
            self?.startScan()
        }
    }

    private func startScan() {
        guard !busy, let target else { return }
        Log.shared.info("port scan of the phone's last address: agreed", tag: "ui")
        setBusy(true)
        cancelFlag.value = false
        progress.doubleValue = 0
        progress.isHidden = false
        cancelButton.isHidden = false
        setStatus("Scanning \(target.ip) for Wireless debugging…")
        let reacher = reacher
        let flag = cancelFlag
        let deviceId = target.deviceId
        DispatchQueue.global(qos: .userInitiated).async {
            let result = Result {
                try reacher.findByScanning(deviceId: deviceId, progress: { fraction in
                    onMainRunLoop { self.progress.doubleValue = fraction }
                }, cancelled: { flag.value })
            }
            onMainRunLoop { self.finished(result) }
        }
    }

    @objc private func stopScan() {
        cancelFlag.value = true
        setStatus("Stopping…")
    }

    // MARK: - Outcome

    private func finished(_ result: Result<PortScanResult, Error>) {
        setBusy(false)
        progress.isHidden = true
        cancelButton.isHidden = true
        switch result {
        case .success(.found(let deviceId)):
            Log.shared.info("connected by address: \(deviceId)", tag: "ui")
            setStatus("✓ Connected over Wi-Fi.")
            session?.connectOverWifi(deviceId: deviceId)
            NSApp.sendAction(#selector(AppDelegate.showMainWindow(_:)), to: nil, from: self)
            scheduleOnMain(after: 1.5) { [weak self] _ in self?.close() }
        case .success(.notFound):
            setStatus("No Wireless debugging port answered at \(target?.ip ?? "that address"). Check that Wireless debugging is on, or type the address shown on the phone.")
        case .success(.cancelled):
            setStatus("Stopped.")
        case .failure(let error):
            Log.shared.warn("connect by address: \(error)", tag: "ui")
            setStatus((error as? StreamError)?.message ?? error.localizedDescription)
        }
    }

    private func setBusy(_ on: Bool) {
        busy = on
        connectButton.isEnabled = !on
        addressField.isEnabled = !on
        scanButton.isEnabled = !on && target != nil
    }

    private func setStatus(_ text: String) {
        status.stringValue = text
    }

    func windowWillClose(_ notification: Notification) {
        cancelFlag.value = true
    }

    private static func when(_ date: Date) -> String {
        let formatter = RelativeDateTimeFormatter()
        formatter.unitsStyle = .full
        return formatter.localizedString(for: date, relativeTo: Date())
    }
}

/// Read from the scanning thread, set from the window.
private final class CancelFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var flag = false

    var value: Bool {
        get { lock.withLock { flag } }
        set { lock.withLock { flag = newValue } }
    }
}
