import AppKit
import PhonestraKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuItemValidation {
    private let renderer = VideoRenderer()
    private var windowController: MainWindowController!
    private var session: SessionController!
    private var terminating = false
    /// Set once the app really quits (AppKit then closes the window; that's not a "disconnect").
    private var quitting = false
    /// Phase 4 (D-022).
    private var statusItem: StatusItemController!
    private var shortcutCapture: SystemShortcutCapture!
    private var trustTimer: Timer?
    /// The core's `adb track-devices` watcher; nil without the core.
    private var deviceWatcher: AnyObject?

    func applicationDidFinishLaunching(_ notification: Notification) {
        Log.shared.open()
        let info = Bundle.main.infoDictionary
        Log.shared.info("Phonestra \(info?["CFBundleShortVersionString"] as? String ?? "dev") (\(info?["CFBundleVersion"] as? String ?? "-")) starting; macOS \(ProcessInfo.processInfo.operatingSystemVersionString); source: \(SourceFactory.description); log \(Log.shared.path ?? "-")")
        Self.raiseOpenFileLimit()

        windowController = MainWindowController(renderer: renderer, initialPixels: Settings.preset.pixelSize)
        session = SessionController(renderer: renderer, window: windowController, makeSource: SourceFactory.make)
        windowController.onClose = { [weak self] in
            guard let self, !quitting else { return }
            Log.shared.info("window closed: disconnecting", tag: "ui")
            session.disconnect(byUser: true)
        }
        windowController.onPlaceholderButton = { [weak self] in
            guard let self else { return }
            session.state == .idle ? session.connect(userInitiated: true) : session.disconnect(byUser: true)
        }
        if !SourceFactory.usesDevFiles && !SourceFactory.hasCore {
            windowController.showMessage("This build has no phone core (build-app.sh --dev).\nSet PHONESTRA_DEV_FILE to play a recording.")
        }

        NSApp.mainMenu = MainMenu.build(target: self, debugMenu: SourceFactory.usesDevFiles)
        statusItem = StatusItemController(target: self)
        statusItem.statusLine = { [weak self] in self?.session.statusLine ?? "" }
        shortcutCapture = SystemShortcutCapture(
            deliver: { [weak self] event in self?.windowController.keyboardView.handleCapturedKey(event) },
            onEscape: { [weak self] in self?.escapeHotkey() })
        session.onStateChange = { [weak self] in self?.sessionStateChanged() }
        for name in [NSApplication.didBecomeActiveNotification, NSApplication.didResignActiveNotification] {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.updateShortcutCapture() }
            }
        }
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification] {
            NotificationCenter.default.addObserver(forName: name, object: windowController.window, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.updateShortcutCapture() }
            }
        }
        windowController.showWindow(nil)
        NSApp.activate()

        session.onAdbInstalled = { [weak self] in self?.startWatchingDevices() }
        startWatchingDevices()
        DevActions.scheduleIfRequested(for: self)
    }

    /// Plug-in → connected: the watcher's first report connects to a phone that is already
    /// there. Without it (no core, recordings), connect right away; with no phone this quietly
    /// stays on the placeholder. Without adb, that connect offers to download it (D-024), and
    /// this runs again once it is installed.
    private func startWatchingDevices() {
        deviceWatcher = SourceFactory.makeDeviceWatcher(
            onChange: { [weak self] devices in onMainRunLoop { self?.session.devicesChanged(devices) } },
            onFailure: { [weak self] _ in
                guard let self else { return }
                deviceWatcher = nil
                session.connect(userInitiated: false)
            })
        if deviceWatcher == nil, SourceFactory.usesDevFiles || SourceFactory.hasCore {
            session.connect(userInitiated: false)
        }
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard session.state != .idle else { return .terminateNow }
        guard !terminating else { return .terminateLater }
        terminating = true
        Log.shared.info("quit: stopping the session first")
        var replied = false
        let reply = {
            guard !replied else { return }
            replied = true
            NSApp.reply(toApplicationShouldTerminate: true)
        }
        session.disconnect(completion: reply)
        // The core's stop() takes up to ~3 s; never hang the quit on it.
        scheduleOnMain(after: 6) { _ in
            if !replied { Log.shared.warn("quit: session didn't stop within 6 s; quitting anyway") }
            reply()
        }
        return .terminateLater
    }

    /// D-026: a port scan keeps up to 256 connections open at once, and a Mac app may open only
    /// 256 files by default (`launchctl limit maxfiles`). The hard limit allows far more.
    private static func raiseOpenFileLimit() {
        var limit = rlimit()
        guard getrlimit(RLIMIT_NOFILE, &limit) == 0 else { return }
        let wanted = min(rlim_t(4096), limit.rlim_max)
        guard limit.rlim_cur < wanted else { return }
        let before = limit.rlim_cur
        limit.rlim_cur = wanted
        if setrlimit(RLIMIT_NOFILE, &limit) == 0 {
            Log.shared.info("open-file limit \(before) → \(wanted)", tag: "app")
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        quitting = true
        // Its adb would also end by itself once this process is gone (FINDINGS §18); this is the
        // orderly way.
        SourceFactory.stopDeviceWatcher(deviceWatcher)
        deviceWatcher = nil
        Log.shared.info("quit")
        Log.shared.flush()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag { windowController.showWindow(nil) }
        return true
    }

    func applicationSupportsSecureRestorableState(_ app: NSApplication) -> Bool { true }

    // MARK: - Actions

    @objc func showAbout(_ sender: Any?) {
        let credits = """
        Your phone's DeX desktop in a Mac window.
        Video source: \(SourceFactory.description).
        Includes scrcpy-server 5.0.1 + PR #7055 (Apache-2.0, modified; see Resources/THIRD_PARTY).
        """
        NSApp.orderFrontStandardAboutPanel(options: [
            .credits: NSAttributedString(string: credits, attributes: [.font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize)]),
        ])
    }

    @objc func showMainWindow(_ sender: Any?) {
        windowController.showWindow(nil)
    }

    @objc func connect(_ sender: Any?) {
        windowController.showWindow(nil)
        session.connect(userInitiated: true)
    }

    @objc func disconnect(_ sender: Any?) {
        session.disconnect(byUser: true)
    }

    @objc func selectPreset(_ sender: NSMenuItem) {
        selectPreset(index: sender.tag)
    }

    func selectPreset(index: Int) {
        guard Preset.builtin.indices.contains(index) else { return }
        session.selectPreset(Preset.builtin[index])
    }

    @objc func selectPhoneLayout(_ sender: NSMenuItem) {
        guard let layout = (sender.representedObject as? String).flatMap(PhoneLayout.init(rawValue:)) else { return }
        session.selectPhoneLayout(layout)
    }

    /// Clipboard ▸ Share Images: applies to the next session (the helper starts with it); while
    /// connected, turning it off stops sending and receiving at once.
    @objc func toggleImageClipboard(_ sender: Any?) {
        Settings.imageClipboard.toggle()
        session.input.setImagesEnabled(Settings.imageClipboard)
        Log.shared.info("share images: \(Settings.imageClipboard ? "on" : "off")", tag: "ui")
    }

    @objc func toggleStripImageLocation(_ sender: Any?) {
        Settings.stripImageLocation.toggle()
        Log.shared.info("remove location from phone photos: \(Settings.stripImageLocation ? "on" : "off")", tag: "ui")
    }

    // MARK: - Phase 4b (D-023)

    @objc func switchToUSB(_ sender: Any?) { session.reconnect(over: .usb) }
    @objc func switchToWifi(_ sender: Any?) { session.reconnect(over: .wifi) }

    @objc func selectWifiBitRate(_ sender: NSMenuItem) {
        session.setWifiBitRate(sender.tag)
    }

    /// Dev: the adb download without the confirmation (`downloadAdb`).
    func devDownloadAdb() {
        session.downloadAdb(confirmed: true)
    }

    /// Dev: Connect by Address with a typed address (`connectAddress`).
    func devConnectAddress(_ address: String) {
        AddressWindowController.devConnect(session: session, address: address)
    }

    /// Dev: Connect by Address, and its scan warning (`addressWindow`, `askScan`).
    func devAddressWindow(ask: Bool) {
        AddressWindowController.devShow(session: session, ask: ask)
    }

    /// Dev: the port scan of the last address, without the question (`findPhone`).
    func devFindPhone() {
        AddressWindowController.devScan(session: session)
    }

    /// Dev: Wi-Fi through the cable now, not after the usual delay (`prepareWifi`).
    func devPrepareWifi() {
        session.prepareWifiOverCable(force: true)
    }

    /// Dev: connect over one transport only (`connectWifi`).
    func devConnect(over transport: PhoneTransport) {
        session.connect(userInitiated: true, transport: .only(transport))
    }

    @objc func pairOverWifi(_ sender: Any?) {
        PairingWindowController.show()
    }

    @objc func showWifiPhones(_ sender: Any?) {
        PhonesWindowController.show(session: session)
    }

    /// D-026: for networks that drop the phone's announcements.
    @objc func connectByAddress(_ sender: Any?) {
        AddressWindowController.show(session: session)
    }

    // MARK: - Phase 4 (D-022)

    @objc func toggleConnectAutomatically(_ sender: Any?) {
        Settings.connectAutomatically.toggle()
        Log.shared.info("connect automatically: \(Settings.connectAutomatically ? "on" : "off")", tag: "ui")
    }

    @objc func toggleScreenOff(_ sender: Any?) {
        session.setScreenOff(!Settings.turnScreenOff)
    }

    @objc func togglePlaySound(_ sender: Any?) {
        session.setPlaySound(!Settings.playSound)
    }

    /// Device ▸ Show DeX Desktop / Show Phone Screen (D-027); the tag is the mode's index in
    /// `ScreenMode.allCases`.
    @objc func selectScreenMode(_ sender: NSMenuItem) {
        guard ScreenMode.allCases.indices.contains(sender.tag) else { return }
        session.setScreenMode(ScreenMode.allCases[sender.tag])
    }

    @objc func toggleCaptureSystemShortcuts(_ sender: Any?) {
        // On but not permitted (the title says "Allow Phonestra in Accessibility"): the click
        // means "take me there", not "turn it off".
        if Settings.captureSystemShortcuts, !SystemShortcutCapture.isTrusted {
            SystemShortcutCapture.openAccessibilitySettings()
            waitForTrust()
            return
        }
        Settings.captureSystemShortcuts.toggle()
        Log.shared.info("capture system shortcuts: \(Settings.captureSystemShortcuts ? "on" : "off")", tag: "ui")
        if Settings.captureSystemShortcuts, !SystemShortcutCapture.isTrusted {
            Settings.askedForAccessibility = true
            SystemShortcutCapture.requestTrust()
            SystemShortcutCapture.openAccessibilitySettings()
            waitForTrust()
        }
        updateShortcutCapture()
    }

    func devSwitcherDemo(_ on: Bool) {
        guard on else { return windowController.hideSwitcherDemo() }
        let apps = [("Calculator", "plus.forwardslash.minus"), ("Settings", "gearshape.fill"), ("Notes", "note.text"),
                    ("Gallery", "photo.fill"), ("My Files", "folder.fill")]
        let windows = apps.enumerated().map { i, app in
            let image = NSImage(systemSymbolName: app.1, accessibilityDescription: nil)?
                .withSymbolConfiguration(.init(pointSize: 64, weight: .regular).applying(.init(paletteColors: [.systemOrange])))
            let png = image?.tiffRepresentation.flatMap { NSBitmapImageRep(data: $0)?.representation(using: .png, properties: [:]) } ?? Data()
            return PhoneWindow(taskId: Int32(i), package: "demo.\(i)", component: "demo.\(i)/.Main", label: app.0, icon: png)
        }
        windowController.showSwitcherDemo(windows, selected: 1)
        Log.shared.info("switcher demo in window \(windowController.window?.windowNumber ?? 0)", tag: "dev")
    }

    /// Dev action `drop:/path` (drag and drop can't be scripted).
    func devDrop(_ urls: [URL]) {
        session.pushFiles(urls)
    }

    private func sessionStateChanged() {
        statusItem.update(connected: session.state == .streaming, phoneAvailable: session.phoneAvailable)
        PhonesWindowController.sessionChanged()
        updateShortcutCapture()
    }

    /// Arms the capture only while the phone has the keyboard; installs the tap once permitted.
    /// Asks for the Accessibility permission once, on the first session that would use it.
    private func updateShortcutCapture() {
        let wanted = Settings.captureSystemShortcuts && session.state == .streaming
        if wanted, !shortcutCapture.isInstalled {
            if SystemShortcutCapture.isTrusted {
                shortcutCapture.install()
            } else if !Settings.askedForAccessibility {
                Settings.askedForAccessibility = true
                Log.shared.info("system shortcuts: asking for the Accessibility permission", tag: "ui")
                SystemShortcutCapture.requestTrust()
                waitForTrust()
            }
        }
        shortcutCapture.armed = wanted && NSApp.isActive && windowController.hasPhoneKeyboard
    }

    /// Installs the tap as soon as the permission is granted (checked every 2 s for 3 minutes).
    private func waitForTrust() {
        trustTimer?.invalidate()
        var checks = 0
        trustTimer = scheduleOnMain(after: 2, repeats: true) { [weak self] timer in
            checks += 1
            guard let self else { return timer.invalidate() }
            if SystemShortcutCapture.isTrusted {
                Log.shared.info("system shortcuts: Accessibility permission granted", tag: "ui")
                timer.invalidate()
                self.updateShortcutCapture()
            } else if checks >= 90 {
                timer.invalidate()
            }
        }
    }

    /// ⌃⌥⌘Esc: system shortcuts are the Mac's again, until turned back on in the menu.
    private func escapeHotkey() {
        Settings.captureSystemShortcuts = false
        shortcutCapture.armed = false
        Log.shared.info("system shortcuts: released by ⌃⌥⌘Esc", tag: "ui")
        windowController.showNotice("System shortcuts are the Mac's again (Keyboard ▸ Capture System Shortcuts)", seconds: 6)
    }

    @objc func actualSize(_ sender: Any?) { windowController.actualSize(sender) }
    @objc func fitToScreen(_ sender: Any?) { windowController.fitToScreen(sender) }

    @objc func simulateSizeChange(_ sender: Any?) {
        guard let file = session.fileSource, session.state == .streaming else { return }
        Log.shared.info("debug: simulating a size change (same parameter sets)", tag: "ui")
        DispatchQueue.global().async { file.simulateSizeChange() }
    }

    @objc func corruptFrames(_ sender: Any?) {
        guard session.state == .streaming else { return }
        Log.shared.info("debug: corrupting the next 10 frames", tag: "ui")
        if let file = session.fileSource {
            file.corruptNextFrames(10)
        } else {
            session.bridge?.corruptNextFrames(10)
        }
    }

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        switch item.action {
        case #selector(connect(_:)):
            return session.state == .idle
        case #selector(disconnect(_:)):
            return session.state == .connecting || session.state == .streaming
        case #selector(selectPreset(_:)):
            item.state = Preset.builtin.indices.contains(item.tag) && Preset.builtin[item.tag] == Settings.preset ? .on : .off
            // Presets size the DeX desktop; the phone's screen has its own size (D-027).
            return session.state != .stopping && Settings.screenMode == .desktop
        case #selector(selectScreenMode(_:)):
            item.state = ScreenMode.allCases.indices.contains(item.tag) && ScreenMode.allCases[item.tag] == Settings.screenMode ? .on : .off
            return session.state != .stopping && session.state != .connecting
        case #selector(switchToUSB(_:)):
            return session.state == .streaming && session.currentTransport == .wifi && session.phoneReady(over: .usb)
        case #selector(switchToWifi(_:)):
            return session.state == .streaming && session.currentTransport == .usb && session.phoneReady(over: .wifi)
        case #selector(selectWifiBitRate(_:)):
            item.state = item.tag == Settings.wifiBitRateMbps ? .on : .off
            return session.state != .stopping
        case #selector(pairOverWifi(_:)), #selector(showWifiPhones(_:)), #selector(connectByAddress(_:)):
            return SourceFactory.hasCore && !SourceFactory.usesDevFiles
        case #selector(toggleConnectAutomatically(_:)):
            item.state = Settings.connectAutomatically ? .on : .off
            return deviceWatcher != nil
        case #selector(toggleScreenOff(_:)):
            item.state = Settings.turnScreenOff ? .on : .off
            return true
        case #selector(togglePlaySound(_:)):
            item.state = Settings.playSound ? .on : .off
            return session.state != .stopping && session.state != .connecting
        case #selector(toggleCaptureSystemShortcuts(_:)):
            item.state = Settings.captureSystemShortcuts ? .on : .off
            item.title = "Capture System Shortcuts (⌘Tab, ⌘Space, ⌃Arrows)"
                + (Settings.captureSystemShortcuts && !SystemShortcutCapture.isTrusted ? ": Allow Phonestra in Accessibility" : "")
            return true
        case #selector(toggleImageClipboard(_:)):
            item.state = Settings.imageClipboard ? .on : .off
            return true
        case #selector(toggleStripImageLocation(_:)):
            item.state = Settings.stripImageLocation ? .on : .off
            return Settings.imageClipboard
        case #selector(selectPhoneLayout(_:)):
            item.state = item.representedObject as? String == Settings.phoneLayout.rawValue ? .on : .off
            return true
        case #selector(actualSize(_:)), #selector(fitToScreen(_:)):
            return windowController.window?.isVisible == true
        case #selector(simulateSizeChange(_:)), #selector(corruptFrames(_:)):
            return session.state == .streaming && session.fileSource != nil
        default:
            return true
        }
    }
}
