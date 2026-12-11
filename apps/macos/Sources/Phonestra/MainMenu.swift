import AppKit
import PhonestraKit

/// The menu bar, built in code (no nib). Items without an explicit target go up the responder
/// chain (standard AppKit actions); Phonestra's own items target the app delegate.
@MainActor
enum MainMenu {
    static func build(target: AppDelegate, debugMenu: Bool) -> NSMenu {
        let main = NSMenu()

        let app = submenu(in: main, title: "Phonestra")
        app.addItem(withTitle: "About Phonestra", action: #selector(AppDelegate.showAbout(_:)), keyEquivalent: "").target = target
        app.addItem(.separator())
        let services = NSMenu(title: "Services")
        app.addItem(withTitle: "Services", action: nil, keyEquivalent: "").submenu = services
        NSApp.servicesMenu = services
        app.addItem(.separator())
        app.addItem(withTitle: "Hide Phonestra", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        app.addItem(withTitle: "Hide Others", action: #selector(NSApplication.hideOtherApplications(_:)), keyEquivalent: "h")
            .keyEquivalentModifierMask = [.command, .option]
        app.addItem(withTitle: "Show All", action: #selector(NSApplication.unhideAllApplications(_:)), keyEquivalent: "")
        app.addItem(.separator())
        app.addItem(withTitle: "Quit Phonestra", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")

        let device = submenu(in: main, title: "Device")
        device.addItem(withTitle: "Connect", action: #selector(AppDelegate.connect(_:)), keyEquivalent: "k").target = target
        let disconnect = device.addItem(withTitle: "Disconnect", action: #selector(AppDelegate.disconnect(_:)), keyEquivalent: "k")
        disconnect.keyEquivalentModifierMask = [.command, .shift]
        disconnect.target = target

        let presets = submenu(in: main, title: "Preset")
        for (index, preset) in Preset.builtin.enumerated() {
            let item = presets.addItem(withTitle: preset.menuTitle, action: #selector(AppDelegate.selectPreset(_:)), keyEquivalent: "\(index + 1)")
            item.tag = index
            item.target = target
        }

        let view = submenu(in: main, title: "View")
        view.addItem(withTitle: "Actual Size", action: #selector(AppDelegate.actualSize(_:)), keyEquivalent: "0").target = target
        view.addItem(withTitle: "Fit to Screen", action: #selector(AppDelegate.fitToScreen(_:)), keyEquivalent: "9").target = target
        view.addItem(.separator())
        view.addItem(withTitle: "Enter Full Screen", action: #selector(NSWindow.toggleFullScreen(_:)), keyEquivalent: "f")
            .keyEquivalentModifierMask = [.command, .control]

        let window = submenu(in: main, title: "Window")
        window.addItem(withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        window.addItem(withTitle: "Zoom", action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        window.addItem(.separator())
        window.addItem(withTitle: "Phonestra", action: #selector(AppDelegate.showMainWindow(_:)), keyEquivalent: "").target = target
        window.addItem(.separator())
        window.addItem(withTitle: "Bring All to Front", action: #selector(NSApplication.arrangeInFront(_:)), keyEquivalent: "")
        NSApp.windowsMenu = window

        if debugMenu {
            let debug = submenu(in: main, title: "Debug")
            debug.addItem(withTitle: "Simulate Size Change", action: #selector(AppDelegate.simulateSizeChange(_:)), keyEquivalent: "r")
                .keyEquivalentModifierMask = [.command, .option]
            debug.items.last?.target = target
            debug.addItem(withTitle: "Corrupt Next 10 Frames", action: #selector(AppDelegate.corruptFrames(_:)), keyEquivalent: "").target = target
        }
        return main
    }

    private static func submenu(in main: NSMenu, title: String) -> NSMenu {
        let menu = NSMenu(title: title)
        main.addItem(withTitle: title, action: nil, keyEquivalent: "").submenu = menu
        return menu
    }
}
