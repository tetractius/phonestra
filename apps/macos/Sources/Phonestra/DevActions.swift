import AppKit
import PhonestraKit

/// Scripted menu actions for headless testing, e.g.
/// `PHONESTRA_DEV_ACTIONS="4:actualSize,7:sizeChange,10:preset3,14:fitToScreen,18:quit"`
/// (seconds after launch : action). Runs the same methods the menu items call. `input` plays
/// synthetic mouse, scroll and key events (⌘C, ⌘V, ⌃⌘2 included) into the video view.
@MainActor
enum DevActions {
    static func scheduleIfRequested(for app: AppDelegate) {
        guard let spec = ProcessInfo.processInfo.environment["PHONESTRA_DEV_ACTIONS"], !spec.isEmpty else { return }
        for entry in spec.split(separator: ",") {
            let parts = entry.split(separator: ":", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
            guard parts.count == 2, let delay = Double(parts[0]) else {
                Log.shared.warn("dev action \"\(entry)\" isn't seconds:action", tag: "dev")
                continue
            }
            let action = parts[1]
            scheduleOnMain(after: delay) { _ in
                Log.shared.info("action: \(action)", tag: "dev")
                perform(action, app: app)
            }
        }
    }

    private static func perform(_ action: String, app: AppDelegate) {
        switch action {
        case "actualSize": app.actualSize(nil)
        case "fitToScreen": app.fitToScreen(nil)
        case "sizeChange": app.simulateSizeChange(nil)
        case "corrupt": app.corruptFrames(nil)
        case "connect": app.connect(nil)
        case "disconnect": app.disconnect(nil)
        case "close": NSApp.windows.first { $0.isVisible }?.performClose(nil)
        case "input": SyntheticInput.play()
        // `typeText`: types $PHONESTRA_DEV_TYPE (commas allowed) as key events whose characters are
        // the text, like a Mac input source produces them.
        case "typeText": SyntheticInput.type(ProcessInfo.processInfo.environment["PHONESTRA_DEV_TYPE"] ?? "")
        // `pasteKey`: ⌘V as a real key event (pasteboard check + Ctrl+V on the phone).
        case "pasteKey": SyntheticInput.commandKey(keyCode: 9, character: "v")
        // `commandTap`: ⌘ pressed and released alone (core: Meta tap → DeX app drawer).
        case "commandTap": SyntheticInput.modifierTap(keyCode: 0x37, flag: .command)
        // `optionTab`: ⌥Tab (core: APP_SWITCH → DeX window overview).
        case "optionTab": SyntheticInput.optionTab()
        // `ctrlOptionTab`: ⌃⌥Tab (core: DeX desktop overview, closed by a second press).
        case "ctrlOptionTab": SyntheticInput.optionTab(extra: [.control], extraCode: 0x3B)
        // `closeAppKey`: ⌘⌥Q (core maps it to Alt+F4: close the phone app).
        case "closeAppKey": SyntheticInput.commandKey(keyCode: 0x0C, character: "œ", extra: [.option])
        // `clickAt:X/Y`: left click at normalised video coordinates (0..1 from the top-left).
        case let a where a.hasPrefix("clickAt:"):
            let xy = a.dropFirst("clickAt:".count).split(separator: "/").compactMap { Double($0) }
            if xy.count == 2 { SyntheticInput.click(nx: xy[0], ny: xy[1]) }
        // Phase 4: hold ⌥ (`optionDown`), press Tab (`tab`, `shiftTab`), release (`optionUp`):
        // the visual switcher. `capturedCommandTab`: ⌘ down and a ⌘Tab as the system-shortcut tap
        // delivers it; `commandUp` releases ⌘. `capturedCommandSpace`: ⌘Space the same way.
        case "optionDown": SyntheticInput.flags(0x3A, [.option])
        case "optionUp": SyntheticInput.flags(0x3A, [])
        case "tab": SyntheticInput.key(0x30, "\t", [.option])
        case "shiftTab": SyntheticInput.key(0x30, "\t", [.option, .shift])
        case "capturedCommandTab":
            SyntheticInput.flags(0x37, [.command])
            SyntheticInput.captured(0x30, "\t", [.command])
        case "capturedCommandSpace":
            SyntheticInput.flags(0x37, [.command])
            SyntheticInput.captured(0x31, " ", [.command])
        case "commandUp": SyntheticInput.flags(0x37, [])
        case "escape": SyntheticInput.key(0x35, "\u{1b}", [.option])
        // `drop:/a,/b` is not possible (commas split actions): `drop:/path` drops one file.
        case let a where a.hasPrefix("drop:"): app.devDrop([URL(fileURLWithPath: String(a.dropFirst("drop:".count)))])
        case "screenOffToggle": app.toggleScreenOff(nil)
        // `switcherDemo`: the switcher over the idle window with generated icons (no phone content),
        // for a look at its layout. `switcherDemoHide` removes it.
        case "switcherDemo": app.devSwitcherDemo(true)
        case "switcherDemoHide": app.devSwitcherDemo(false)
        case "quit": NSApp.terminate(nil)
        // Phase 4b (D-023): the Device and Quality menu items.
        case "switchToWifi": app.switchToWifi(nil)
        case "switchToUSB": app.switchToUSB(nil)
        case "connectWifi": app.devConnect(over: .wifi)
        // D-024: the scanner window and its first row's button; the adb download without the question.
        case "phones": app.showWifiPhones(nil)
        case "phonesConnectFirst": PhonesWindowController.pressFirstRow()
        case "downloadAdb": app.devDownloadAdb()
        // D-025: Device ▸ Play Phone Sound on This Mac.
        case "togglePlaySound": app.togglePlaySound(nil)
        // D-026: Connect by Address (PHONESTRA_DEV_ADDRESS), its scan without the question (the
        // test run is the consent), and Wi-Fi through the cable now.
        case "connectAddress": app.devConnectAddress(ProcessInfo.processInfo.environment["PHONESTRA_DEV_ADDRESS"] ?? "")
        case "findPhone": app.devFindPhone()
        case "addressWindow": app.devAddressWindow(ask: false)
        case "askScan": app.devAddressWindow(ask: true)
        case "prepareWifi": app.devPrepareWifi()
        // D-027: Device ▸ Show Phone Screen / Show DeX Desktop.
        case "phoneScreen", "dexDesktop":
            let item = NSMenuItem()
            item.tag = ScreenMode.allCases.firstIndex(of: action == "phoneScreen" ? .phone : .desktop) ?? 0
            app.selectScreenMode(item)
        case let rate where rate.hasPrefix("wifiBitRate"):
            if let mbps = Int(rate.dropFirst("wifiBitRate".count)) {
                let item = NSMenuItem()
                item.tag = mbps
                app.selectWifiBitRate(item)
            }
        case let preset where preset.hasPrefix("preset"):
            if let n = Int(preset.dropFirst("preset".count)) { app.selectPreset(index: n - 1) }
        default:
            Log.shared.warn("unknown dev action \(action)", tag: "dev")
        }
    }
}

/// Synthetic events through the same paths real ones take: mouse buttons through the window's
/// hit-testing, keys through NSApplication's key-equivalent routing (view, then menu, then
/// keyDown). Hover and scroll go to the view directly (AppKit only generates those itself).
@MainActor
enum SyntheticInput {
    static func click(nx: Double, ny: Double) {
        guard let window = NSApp.windows.first(where: { $0.isVisible && videoView(in: $0) != nil }),
              let view = videoView(in: window) else { return }
        let b = view.bounds
        let y = view.isFlipped ? b.minY + ny * b.height : b.maxY - ny * b.height
        let point = view.convert(CGPoint(x: b.minX + nx * b.width, y: y), to: nil)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            NSEvent.mouseEvent(with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                               windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)
                .map(window.sendEvent)
        }
    }

    static func commandKey(keyCode: UInt16, character: String, extra: NSEvent.ModifierFlags = []) {
        guard let window = NSApp.windows.first(where: { $0.isVisible && videoView(in: $0) != nil }) else { return }
        for type in [NSEvent.EventType.keyDown, .keyUp] {
            NSEvent.keyEvent(with: type, location: .zero, modifierFlags: NSEvent.ModifierFlags.command.union(extra), timestamp: ProcessInfo.processInfo.systemUptime,
                             windowNumber: window.windowNumber, context: nil, characters: character,
                             charactersIgnoringModifiers: character, isARepeat: false, keyCode: keyCode)
                .map { type == .keyDown ? NSApp.sendEvent($0) : window.sendEvent($0) }
        }
    }

    static func modifierTap(keyCode: UInt16, flag: NSEvent.ModifierFlags) {
        guard let window = NSApp.windows.first(where: { $0.isVisible && videoView(in: $0) != nil }) else { return }
        for flags in [flag, []] {
            NSEvent.keyEvent(with: .flagsChanged, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                             windowNumber: window.windowNumber, context: nil, characters: "", charactersIgnoringModifiers: "",
                             isARepeat: false, keyCode: keyCode)
                .map(window.sendEvent)
        }
    }

    /// ⌥ down, Tab down/up, ⌥ up: one ⌥Tab, as a keyboard produces it.
    static func optionTab(extra: NSEvent.ModifierFlags = [], extraCode: UInt16? = nil) {
        guard let window = NSApp.windows.first(where: { $0.isVisible && videoView(in: $0) != nil }) else { return }
        let opt = NSEvent.ModifierFlags.option.union(extra)
        var steps: [(NSEvent.EventType, NSEvent.ModifierFlags, UInt16, String)] = []
        if let code = extraCode { steps.append((.flagsChanged, extra, code, "")) }
        steps += [(.flagsChanged, opt, 0x3A, ""), (.keyDown, opt, 0x30, "\t"), (.keyUp, opt, 0x30, "\t"), (.flagsChanged, extra, 0x3A, "")]
        if let code = extraCode { steps.append((.flagsChanged, [], code, "")) }
        for (type, flags, code, chars) in steps {
            // Key-downs go through NSApp (key-equivalent pass first, like real keys); a window's
            // own sendEvent would treat ⌃Tab as focus navigation.
            NSEvent.keyEvent(with: type, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                             windowNumber: window.windowNumber, context: nil, characters: chars, charactersIgnoringModifiers: chars,
                             isARepeat: false, keyCode: code)
                .map { type == .keyDown ? NSApp.sendEvent($0) : window.sendEvent($0) }
        }
    }

    static func flags(_ code: UInt16, _ flags: NSEvent.ModifierFlags) {
        guard let window = NSApp.windows.first(where: { $0.isVisible && videoView(in: $0) != nil }) else { return }
        NSEvent.keyEvent(with: .flagsChanged, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                         windowNumber: window.windowNumber, context: nil, characters: "", charactersIgnoringModifiers: "",
                         isARepeat: false, keyCode: code)
            .map(window.sendEvent)
    }

    /// A key-down and key-up with `flags` held, key-downs through NSApp like real keys.
    static func key(_ code: UInt16, _ chars: String, _ flags: NSEvent.ModifierFlags) {
        guard let window = NSApp.windows.first(where: { $0.isVisible && videoView(in: $0) != nil }) else { return }
        for type in [NSEvent.EventType.keyDown, .keyUp] {
            NSEvent.keyEvent(with: type, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                             windowNumber: window.windowNumber, context: nil, characters: chars, charactersIgnoringModifiers: chars,
                             isARepeat: false, keyCode: code)
                .map { type == .keyDown ? NSApp.sendEvent($0) : window.sendEvent($0) }
        }
    }

    /// As SystemShortcutCapture hands a captured key to the view.
    static func captured(_ code: UInt16, _ chars: String, _ flags: NSEvent.ModifierFlags) {
        guard let window = NSApp.windows.first(where: { $0.isVisible && videoView(in: $0) != nil }),
              let view = videoView(in: window) else { return }
        for type in [NSEvent.EventType.keyDown, .keyUp] {
            NSEvent.keyEvent(with: type, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                             windowNumber: window.windowNumber, context: nil, characters: chars, charactersIgnoringModifiers: chars,
                             isARepeat: false, keyCode: code)
                .map(view.handleCapturedKey)
        }
    }

    static func type(_ text: String) {
        guard let window = NSApp.windows.first(where: { $0.isVisible && videoView(in: $0) != nil }) else { return }
        for ch in text {
            let s = String(ch)
            let flags: NSEvent.ModifierFlags = ch.isUppercase ? [.shift] : []
            for type in [NSEvent.EventType.keyDown, .keyUp] {
                NSEvent.keyEvent(with: type, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                                 windowNumber: window.windowNumber, context: nil, characters: s,
                                 charactersIgnoringModifiers: s.lowercased(), isARepeat: false, keyCode: 0)
                    .map(window.sendEvent)
            }
        }
    }

    static func play() {
        guard let window = NSApp.windows.first(where: { $0.isVisible && videoView(in: $0) != nil }),
              let view = videoView(in: window) else {
            Log.shared.warn("input: no visible video view", tag: "dev")
            return
        }
        let center = view.convert(CGPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
        func at(_ dx: CGFloat, _ dy: CGFloat) -> CGPoint { CGPoint(x: center.x + dx, y: center.y + dy) }
        func mouse(_ type: NSEvent.EventType, _ point: CGPoint) -> NSEvent? {
            NSEvent.mouseEvent(with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                               windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
                               pressure: type == .leftMouseUp || type == .rightMouseUp ? 0 : 1)
        }
        let keyWindow = NSApp.keyWindow === window
        Log.shared.info("input: playing synthetic events (\(keyWindow ? "key window" : "window not key: emulating key routing"))", tag: "dev")

        for i in 0..<10 { mouse(.mouseMoved, at(CGFloat(i) * 4, 0)).map(view.mouseMoved) }
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseDragged, .leftMouseDragged, .leftMouseUp, .rightMouseDown, .rightMouseUp] {
            mouse(type, at(20, -10)).map(window.sendEvent)
        }
        // A drag released outside the window: the up is clamped to the picture's edge.
        mouse(.leftMouseDown, at(0, 0)).map(window.sendEvent)
        mouse(.leftMouseDragged, CGPoint(x: -40, y: center.y)).map(window.sendEvent)
        mouse(.leftMouseUp, CGPoint(x: -40, y: center.y)).map(window.sendEvent)
        for _ in 0..<3 { view.scroll(locationInWindow: center, dx: 0, dy: 1.5) }

        func key(_ type: NSEvent.EventType, _ chars: String, _ code: UInt16, _ flags: NSEvent.ModifierFlags) {
            guard let event = NSEvent.keyEvent(with: type, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                                               windowNumber: window.windowNumber, context: nil, characters: chars,
                                               charactersIgnoringModifiers: chars, isARepeat: false, keyCode: code) else { return }
            if keyWindow {
                NSApp.sendEvent(event)
            } else if type == .keyDown, window.performKeyEquivalent(with: event) || NSApp.mainMenu?.performKeyEquivalent(with: event) == true {
                return
            } else {
                window.sendEvent(event)
            }
        }
        key(.flagsChanged, "", 0x38, [.shift]); key(.keyDown, "A", 0x00, [.shift]); key(.keyUp, "A", 0x00, [.shift]); key(.flagsChanged, "", 0x38, [])
        key(.flagsChanged, "", 0x37, [.command])
        key(.keyDown, "c", 0x08, [.command]); key(.keyUp, "c", 0x08, [.command])
        key(.keyDown, "v", 0x09, [.command]); key(.keyUp, "v", 0x09, [.command])
        key(.keyDown, "w", 0x0D, [.command]); key(.keyUp, "w", 0x0D, [.command])
        key(.flagsChanged, "", 0x37, [])
        // ⌃⌘2 must reach the menu (Preset ▸ 1920×1080), not the phone.
        key(.flagsChanged, "", 0x3B, [.control]); key(.flagsChanged, "", 0x37, [.control, .command])
        key(.keyDown, "2", 0x13, [.control, .command]); key(.keyUp, "2", 0x13, [.control, .command])
        key(.flagsChanged, "", 0x37, [.control]); key(.flagsChanged, "", 0x3B, [])
        Log.shared.info("input: synthetic events done", tag: "dev")
    }

    private static func videoView(in window: NSWindow) -> VideoView? {
        window.contentView?.subviews.lazy.compactMap { $0 as? VideoView }.first
    }
}
