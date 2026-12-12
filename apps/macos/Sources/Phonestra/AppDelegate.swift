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

    func applicationDidFinishLaunching(_ notification: Notification) {
        Log.shared.open()
        let info = Bundle.main.infoDictionary
        Log.shared.info("Phonestra \(info?["CFBundleShortVersionString"] as? String ?? "dev") (\(info?["CFBundleVersion"] as? String ?? "-")) starting; macOS \(ProcessInfo.processInfo.operatingSystemVersionString); source: \(SourceFactory.description); log \(Log.shared.path ?? "-")")

        windowController = MainWindowController(renderer: renderer, initialPixels: Settings.preset.pixelSize)
        session = SessionController(renderer: renderer, window: windowController, makeSource: SourceFactory.make)
        windowController.onClose = { [weak self] in
            guard let self, !quitting else { return }
            Log.shared.info("window closed: disconnecting", tag: "ui")
            session.disconnect()
        }
        windowController.onPlaceholderButton = { [weak self] in
            guard let self else { return }
            session.state == .idle ? session.connect(userInitiated: true) : session.disconnect()
        }
        if !SourceFactory.usesDevFiles && !SourceFactory.hasCore {
            windowController.showMessage("This build has no phone core (build-app.sh --dev).\nSet PHONESTRA_DEV_FILE to play a recording.")
        }

        NSApp.mainMenu = MainMenu.build(target: self, debugMenu: SourceFactory.usesDevFiles)
        windowController.showWindow(nil)
        NSApp.activate()

        // Connect right away; with no phone this quietly stays on the placeholder.
        if SourceFactory.usesDevFiles || SourceFactory.hasCore {
            session.connect(userInitiated: false)
        }
        DevActions.scheduleIfRequested(for: self)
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

    func applicationWillTerminate(_ notification: Notification) {
        quitting = true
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
        session.disconnect()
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
            return session.state != .stopping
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
