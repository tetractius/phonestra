import AppKit
import CoreImage
import PhonestraKit

/// What the pairing window needs from the core (Phase 4b, D-023). All calls block (adb).
protocol WirelessPairing: AnyObject, Sendable {
    /// A fresh service name and password, and the QR text the phone scans
    /// (`WIFI:T:ADB;S:<name>;P:<password>;;`).
    func qrPairingPayload() throws -> (name: String, password: String, qrText: String)
    /// `host:port` of a phone's pairing service seen by adb's mDNS; `name` nil: any.
    func findPairingService(name: String?) -> String?
    /// `adb pair`, retried once on adb's "protocol fault". Returns what adb paired with, and the
    /// phone's id (`ro.serialno`) when adb names it.
    func pair(hostPort: String, code: String) throws -> (pairedTo: String, deviceId: String?)
}

/// Device ▸ Pair Phone over Wi-Fi… (D-023): once per Mac. The QR way (the default) needs no
/// typing; the code way finds the phone's address by itself and asks for the 6 digits.
@MainActor
final class PairingWindowController: NSWindowController, NSWindowDelegate, NSTextFieldDelegate {
    private static var shared: PairingWindowController?

    /// `codeAddress`: a phone already showing "Pair device with pairing code" (the scanner saw its
    /// pairing service): open the code way with its address filled in. Otherwise the QR way.
    static func show(codeAddress: String? = nil) {
        guard let pairing = SourceFactory.makePairing() else { return }
        let controller = shared ?? PairingWindowController(pairing: pairing)
        shared = controller
        controller.showWindow(nil)
        controller.window?.center()
        NSApp.activate()
        controller.start(codeAddress: codeAddress)
    }

    private let pairing: WirelessPairing
    private let mode = NSSegmentedControl(labels: ["QR Code", "Pairing Code"], trackingMode: .selectOne, target: nil, action: nil)
    private let qrImage = NSImageView()
    private let qrSteps = NSTextField(wrappingLabelWithString: "")
    private let codeSteps = NSTextField(wrappingLabelWithString: "")
    private let codeField = NSTextField()
    private let addressField = NSTextField()
    private let pairButton = NSButton(title: "Pair", target: nil, action: nil)
    /// Shown after pairing when the phone's announcements don't reach this Mac (D-026).
    private let addressButton = NSButton(title: "Connect by Address…", target: nil, action: nil)
    private let spinner = NSProgressIndicator()
    private let status = NSTextField(wrappingLabelWithString: "")
    private var qrPane: NSView!
    private var codePane: NSView!
    /// Bumped to stop the background loops (window closed, mode changed, paired); read from them.
    private let runToken = RunToken()
    private var run: Int {
        get { runToken.value }
        set { runToken.value = newValue }
    }
    private var paired = false

    private init(pairing: WirelessPairing) {
        self.pairing = pairing
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 460, height: 600), styleMask: [.titled, .closable],
                              backing: .buffered, defer: false)
        window.title = "Pair Phone over Wi-Fi"
        window.isReleasedWhenClosed = false
        super.init(window: window)
        window.delegate = self
        build()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    private func build() {
        let intro = NSTextField(wrappingLabelWithString: "Pair once, and Phonestra connects over Wi-Fi by itself whenever the phone is on the same network as this Mac with Wireless debugging on.")
        intro.textColor = .secondaryLabelColor
        mode.selectedSegment = 0
        mode.target = self
        mode.action = #selector(modeChanged)

        qrImage.imageScaling = .scaleProportionallyUpOrDown
        qrImage.widthAnchor.constraint(equalToConstant: 240).isActive = true
        qrImage.heightAnchor.constraint(equalToConstant: 240).isActive = true
        qrSteps.stringValue = "On the phone: Settings › Developer options › Wireless debugging (turn it on) › Pair device with QR code. Then scan this code."
        qrPane = stack([qrImage, qrSteps], alignment: .centerX)

        codeSteps.stringValue = "On the phone: Settings › Developer options › Wireless debugging (turn it on) › Pair device with pairing code. Type the code it shows."
        codeField.placeholderString = "Wi-Fi pairing code (6 digits)"
        addressField.placeholderString = "IP address and port (found by itself)"
        pairButton.bezelStyle = .push
        pairButton.keyEquivalent = "\r"
        pairButton.target = self
        pairButton.action = #selector(pairWithCode)
        codeField.delegate = self
        codePane = stack([codeSteps, codeField, addressField, pairButton], alignment: .leading)
        codePane.isHidden = true
        for field in [codeField, addressField] {
            field.widthAnchor.constraint(equalToConstant: 300).isActive = true
        }

        spinner.style = .spinning
        spinner.controlSize = .small
        status.textColor = .secondaryLabelColor
        let statusRow = NSStackView(views: [spinner, status])
        statusRow.orientation = .horizontal
        statusRow.alignment = .firstBaseline

        addressButton.bezelStyle = .push
        addressButton.target = self
        addressButton.action = #selector(connectByAddress)
        addressButton.isHidden = true
        let content = stack([intro, mode, qrPane, codePane, statusRow, addressButton], alignment: .centerX)
        content.edgeInsets = NSEdgeInsets(top: 20, left: 24, bottom: 20, right: 24)
        content.spacing = 18
        for label in [intro, qrSteps, codeSteps, status] {
            label.preferredMaxLayoutWidth = 400
        }
        window?.contentView = content
    }

    private func stack(_ views: [NSView], alignment: NSLayoutConstraint.Attribute) -> NSStackView {
        let s = NSStackView(views: views)
        s.orientation = .vertical
        s.alignment = alignment
        s.spacing = 12
        return s
    }

    // MARK: - Flow

    private func start(codeAddress: String?) {
        paired = false
        if let codeAddress {
            mode.selectedSegment = 1
            addressField.stringValue = codeAddress
        }
        modeChanged()
        if codeAddress != nil { window?.makeFirstResponder(codeField) }
    }

    @objc private func modeChanged() {
        run += 1
        pairButton.isEnabled = true
        addressButton.isHidden = true
        let qr = mode.selectedSegment == 0
        qrPane.isHidden = !qr
        codePane.isHidden = qr
        if qr { startQR() } else { startCodeDiscovery() }
    }

    /// Shows a fresh QR code and waits (up to 3 minutes) for the phone's pairing service with
    /// that name, then pairs.
    private func startQR() {
        let payload: (name: String, password: String, qrText: String)
        do { payload = try pairing.qrPairingPayload() } catch {
            qrImage.image = nil
            return setStatus("Couldn't make a pairing code: \((error as? StreamError)?.message ?? error.localizedDescription)", busy: false)
        }
        qrImage.image = Self.qrCode(payload.qrText)
        setStatus("Waiting for the phone to scan the code…", busy: true)
        let token = run
        let pairing = pairing
        let runToken = runToken
        DispatchQueue.global(qos: .userInitiated).async {
            let deadline = ProcessInfo.processInfo.systemUptime + 180
            while ProcessInfo.processInfo.systemUptime < deadline {
                guard runToken.value == token else { return }
                if let hostPort = pairing.findPairingService(name: payload.name) {
                    onMainRunLoop { self.setStatus("Pairing…", busy: true) }
                    let result = Result { try pairing.pair(hostPort: hostPort, code: payload.password) }
                    onMainRunLoop { self.finished(result, token: token) }
                    return
                }
                Thread.sleep(forTimeInterval: 1)
            }
            onMainRunLoop {
                guard self.run == token else { return }
                self.setStatus("The code expired. Switch tabs to get a new one.", busy: false)
            }
        }
    }

    /// Fills in the address of the phone's pairing service when it appears.
    private func startCodeDiscovery() {
        setStatus("Looking for the phone's pairing service…", busy: true)
        let token = run
        let pairing = pairing
        let runToken = runToken
        DispatchQueue.global(qos: .userInitiated).async {
            for _ in 0..<120 {
                guard runToken.value == token else { return }
                if let hostPort = pairing.findPairingService(name: nil) {
                    onMainRunLoop {
                        guard self.run == token else { return }
                        if self.addressField.stringValue.isEmpty { self.addressField.stringValue = hostPort }
                        self.setStatus("Found the phone. Type the code and press Pair.", busy: false)
                    }
                    return
                }
                Thread.sleep(forTimeInterval: 1.5)
            }
        }
    }

    @objc private func pairWithCode() {
        let code = codeField.stringValue.filter(\.isNumber)
        let address = addressField.stringValue.trimmingCharacters(in: .whitespaces)
        guard code.count == 6 else { return setStatus("The pairing code has 6 digits.", busy: false) }
        guard address.contains(":") else { return setStatus("Type the IP address and port shown under the code (e.g. 192.168.1.20:37123).", busy: false) }
        run += 1
        let token = run
        setStatus("Pairing…", busy: true)
        let pairing = pairing
        DispatchQueue.global(qos: .userInitiated).async {
            let result = Result { try pairing.pair(hostPort: address, code: code) }
            onMainRunLoop { self.finished(result, token: token) }
        }
    }

    private func finished(_ result: Result<(pairedTo: String, deviceId: String?), Error>, token: Int) {
        guard run == token else { return }
        switch result {
        case .success(let what):
            paired = true
            // The code is used up: a second press could only fail (0.7.0 let it, confusingly).
            pairButton.isEnabled = false
            Log.shared.info("paired over Wi-Fi (\(what.pairedTo))", tag: "ui")
            setStatus("✓ Paired. Checking that this Mac can find the phone over Wi-Fi…", busy: true)
            checkReach(deviceId: what.deviceId, token: token)
        case .failure(let error):
            Log.shared.warn("pairing failed: \(error)", tag: "ui")
            let message = (error as? StreamError)?.message ?? error.localizedDescription
            setStatus("Pairing failed: \(message)\nTry again (a new code or QR code).", busy: false)
            if mode.selectedSegment == 0 { startQR() }
        }
    }

    /// After pairing, adb connects the phone by itself when it hears its announcement (within
    /// ~2–8 s). If it doesn't, this network drops announcements (D-026): say so, and offer the
    /// address way instead of promising automatic connections.
    private func checkReach(deviceId: String?, token: Int) {
        guard let scanner = SourceFactory.makeScanner() else {
            return setStatus("✓ Paired. You can close this window.", busy: false)
        }
        let runToken = runToken
        DispatchQueue.global(qos: .userInitiated).async {
            var heard = false
            for _ in 0..<10 where !heard {
                guard runToken.value == token else { return }
                let phones = (try? scanner.scanWifiPhones()) ?? []
                heard = phones.contains { ($0.deviceId == deviceId || deviceId == nil) && $0.paired && ($0.announced || $0.connected) }
                if !heard { Thread.sleep(forTimeInterval: 1) }
            }
            onMainRunLoop {
                guard self.run == token else { return }
                if heard {
                    Log.shared.info("pairing: the phone is reachable over Wi-Fi", tag: "ui")
                    self.setStatus("✓ Paired. Phonestra connects over Wi-Fi by itself whenever the phone has Wireless debugging on. You can close this window.", busy: false)
                } else {
                    Log.shared.info("pairing: the phone's announcements don't reach this Mac", tag: "ui")
                    self.setStatus("✓ Paired, but this Mac doesn't hear the phone on this Wi-Fi: the network doesn't pass the announcements phones make, so Phonestra can't find it by itself. Connect by address instead: type the “IP address & Port” the phone shows under Wireless debugging.", busy: false)
                    self.addressButton.isHidden = false
                }
            }
        }
    }

    @objc private func connectByAddress() {
        NSApp.sendAction(#selector(AppDelegate.connectByAddress(_:)), to: nil, from: self)
        close()
    }

    /// A new code typed after pairing: Pair works again.
    func controlTextDidChange(_ obj: Notification) {
        if (obj.object as? NSTextField) === codeField { pairButton.isEnabled = true }
    }

    private func setStatus(_ text: String, busy: Bool) {
        status.stringValue = text
        spinner.isHidden = !busy
        busy ? spinner.startAnimation(nil) : spinner.stopAnimation(nil)
    }

    func windowWillClose(_ notification: Notification) {
        run += 1 // stops the loops
    }

    /// A crisp black-on-white QR code (nearest-neighbour scaling) with a quiet zone.
    static func qrCode(_ text: String) -> NSImage? {
        guard let filter = CIFilter(name: "CIQRCodeGenerator") else { return nil }
        filter.setValue(Data(text.utf8), forKey: "inputMessage")
        filter.setValue("M", forKey: "inputCorrectionLevel")
        guard let output = filter.outputImage else { return nil }
        let scaled = output.transformed(by: CGAffineTransform(scaleX: 10, y: 10))
        let padded = scaled.transformed(by: CGAffineTransform(translationX: 40, y: 40))
            .composited(over: CIImage(color: .white).cropped(to: scaled.extent.insetBy(dx: -40, dy: -40).offsetBy(dx: 40, dy: 40)))
        guard let cg = CIContext().createCGImage(padded, from: padded.extent) else { return nil }
        return NSImage(cgImage: cg, size: NSSize(width: cg.width, height: cg.height))
    }
}

/// The pairing window's run counter, readable from its background loops.
private final class RunToken: @unchecked Sendable {
    private let lock = NSLock()
    private var current = 0

    var value: Int {
        get { lock.withLock { current } }
        set { lock.withLock { current = newValue } }
    }
}
