import AppKit
import PhonestraKit

/// The menu bar, built in code (no nib). Items without an explicit target go up the responder
/// chain (standard AppKit actions); Phonestra's own items target the app delegate.
///
/// Shortcuts (D-020): while the video has focus every key goes to the phone, so the app's own
/// shortcuts are ⌃⌘ combinations, which VideoView leaves to the menu (`ShortcutPolicy`). ⌘Q is
/// the one plain ⌘ shortcut kept; ⌘W, ⌘H, ⌘M… reach the phone as Ctrl+W, Ctrl+H, Ctrl+M.
@MainActor
enum MainMenu {
    private static let appShortcut: NSEvent.ModifierFlags = [.control, .command]

    static func build(target: AppDelegate, debugMenu: Bool) -> NSMenu {
        let main = NSMenu()

        let app = submenu(in: main, title: "Phonestra")
        app.addItem(withTitle: "About Phonestra", action: #selector(AppDelegate.showAbout(_:)), keyEquivalent: "").target = target
        app.addItem(.separator())
        // No Services menu: macOS Services can carry their own key equivalents, and one of them
        // (Xcode's Instruments) fired while typing to the phone and launched Instruments. The
        // app has nothing to offer Services or take from them.
        item(in: app, "Hide Phonestra", #selector(NSApplication.hide(_:)), "h")
        item(in: app, "Hide Others", #selector(NSApplication.hideOtherApplications(_:)), "h", extra: .option)
        app.addItem(withTitle: "Show All", action: #selector(NSApplication.unhideAllApplications(_:)), keyEquivalent: "")
        app.addItem(.separator())
        app.addItem(withTitle: "Quit Phonestra", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q") // ⌘Q

        let device = submenu(in: main, title: "Device")
        item(in: device, "Connect", #selector(AppDelegate.connect(_:)), "k", target: target)
        item(in: device, "Disconnect", #selector(AppDelegate.disconnect(_:)), "k", extra: .shift, target: target)
        device.addItem(.separator())
        // D-027: what the window shows.
        for (index, mode) in ScreenMode.allCases.enumerated() {
            let entry = device.addItem(withTitle: mode.menuTitle, action: #selector(AppDelegate.selectScreenMode(_:)), keyEquivalent: "")
            entry.target = target
            entry.tag = index
        }
        device.addItem(.separator())
        device.addItem(withTitle: "Switch to USB", action: #selector(AppDelegate.switchToUSB(_:)), keyEquivalent: "").target = target
        device.addItem(withTitle: "Switch to Wi-Fi", action: #selector(AppDelegate.switchToWifi(_:)), keyEquivalent: "").target = target
        device.addItem(withTitle: "Phones on Wi-Fi…", action: #selector(AppDelegate.showWifiPhones(_:)), keyEquivalent: "").target = target
        device.addItem(withTitle: "Connect by Address…", action: #selector(AppDelegate.connectByAddress(_:)), keyEquivalent: "").target = target
        device.addItem(withTitle: "Pair Phone over Wi-Fi…", action: #selector(AppDelegate.pairOverWifi(_:)), keyEquivalent: "").target = target
        device.addItem(.separator())
        device.addItem(withTitle: "Connect Automatically", action: #selector(AppDelegate.toggleConnectAutomatically(_:)), keyEquivalent: "").target = target
        device.addItem(withTitle: "Turn Phone Screen Off While Connected", action: #selector(AppDelegate.toggleScreenOff(_:)), keyEquivalent: "").target = target
        device.addItem(withTitle: "Play Phone Sound on This Mac", action: #selector(AppDelegate.togglePlaySound(_:)), keyEquivalent: "").target = target

        let presets = submenu(in: main, title: "Preset")
        for (index, preset) in Preset.builtin.enumerated() {
            item(in: presets, preset.menuTitle, #selector(AppDelegate.selectPreset(_:)), "\(index + 1)", target: target).tag = index
        }

        // Phase 4b (D-023): Wi-Fi quality. USB keeps its own profile.
        let quality = submenu(in: main, title: "Quality")
        quality.addItem(withTitle: "Wi-Fi Bit Rate", action: nil, keyEquivalent: "")
        for mbps in [4, 8, 12, 16] {
            let entry = quality.addItem(withTitle: "\(mbps) Mbit/s\(mbps == 8 ? " (default)" : "")", action: #selector(AppDelegate.selectWifiBitRate(_:)), keyEquivalent: "")
            entry.tag = mbps
            entry.indentationLevel = 1
            entry.target = target
        }

        let view = submenu(in: main, title: "View")
        item(in: view, "Actual Size", #selector(AppDelegate.actualSize(_:)), "0", target: target)
        item(in: view, "Fit to Screen", #selector(AppDelegate.fitToScreen(_:)), "9", target: target)

        let keyboard = submenu(in: main, title: "Keyboard")
        // Phase 4 (D-022). The title is set in validateMenuItem (permission hint).
        keyboard.addItem(withTitle: "Capture System Shortcuts", action: #selector(AppDelegate.toggleCaptureSystemShortcuts(_:)), keyEquivalent: "").target = target
        keyboard.addItem(withTitle: "Press ⌃⌥⌘Esc to give them back to the Mac at once", action: nil, keyEquivalent: "")
        keyboard.addItem(.separator())
        let layouts = NSMenu(title: "Phone Layout")
        keyboard.addItem(withTitle: "Phone Layout", action: nil, keyEquivalent: "").submenu = layouts
        for layout in PhoneLayout.allCases {
            let entry = layouts.addItem(withTitle: layout.menuTitle, action: #selector(AppDelegate.selectPhoneLayout(_:)), keyEquivalent: "")
            entry.representedObject = layout.rawValue
            entry.target = target
        }
        // Disabled hints (no action): the phone must use the same layout for this keyboard.
        layouts.addItem(.separator())
        layouts.addItem(withTitle: "Choose the same layout on the phone for “Phonestra Keyboard”:", action: nil, keyEquivalent: "")
        layouts.addItem(withTitle: "Settings › General management › Physical keyboard", action: nil, keyEquivalent: "")

        // Clipboard (Phase 3, D-021). Text always syncs; images need the phone helper.
        let clipboard = submenu(in: main, title: "Clipboard")
        clipboard.addItem(withTitle: "Share Images", action: #selector(AppDelegate.toggleImageClipboard(_:)), keyEquivalent: "").target = target
        clipboard.addItem(withTitle: "Remove Location from Phone Photos", action: #selector(AppDelegate.toggleStripImageLocation(_:)), keyEquivalent: "").target = target

        let window = submenu(in: main, title: "Window")
        item(in: window, "Close", #selector(NSWindow.performClose(_:)), "w")
        item(in: window, "Minimize", #selector(NSWindow.performMiniaturize(_:)), "m")
        window.addItem(withTitle: "Zoom", action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        window.addItem(.separator())
        window.addItem(withTitle: "Phonestra", action: #selector(AppDelegate.showMainWindow(_:)), keyEquivalent: "").target = target
        window.addItem(.separator())
        window.addItem(withTitle: "Bring All to Front", action: #selector(NSApplication.arrangeInFront(_:)), keyEquivalent: "")
        NSApp.windowsMenu = window

        if debugMenu {
            let debug = submenu(in: main, title: "Debug")
            item(in: debug, "Simulate Size Change", #selector(AppDelegate.simulateSizeChange(_:)), "r", extra: .option, target: target)
            debug.addItem(withTitle: "Corrupt Next 10 Frames", action: #selector(AppDelegate.corruptFrames(_:)), keyEquivalent: "").target = target
        }
        return main
    }

    /// An item with a ⌃⌘ (plus `extra`) shortcut.
    @discardableResult
    private static func item(in menu: NSMenu, _ title: String, _ action: Selector, _ key: String,
                             extra: NSEvent.ModifierFlags = [], target: AnyObject? = nil) -> NSMenuItem {
        let item = menu.addItem(withTitle: title, action: action, keyEquivalent: key)
        item.keyEquivalentModifierMask = appShortcut.union(extra)
        item.target = target
        return item
    }

    private static func submenu(in main: NSMenu, title: String) -> NSMenu {
        let menu = NSMenu(title: title)
        main.addItem(withTitle: title, action: nil, keyEquivalent: "").submenu = menu
        return menu
    }
}
