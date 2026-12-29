import AppKit
import PhonestraKit

/// The menu-bar icon (D-022): the connection at a glance, and the everyday commands without the
/// window. The menu is rebuilt each time it opens; its items target the app delegate, which
/// enables and ticks them (`validateMenuItem`), as in the main menu.
@MainActor
final class StatusItemController: NSObject, NSMenuDelegate {
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private weak var target: AppDelegate?
    /// "Connected to SM-S928B · 1920×1200 · 60 fps", "Waiting for a phone"…
    var statusLine: () -> String = { "" }

    init(target: AppDelegate) {
        self.target = target
        super.init()
        let menu = NSMenu()
        menu.delegate = self
        menu.autoenablesItems = true
        item.menu = menu
        item.button?.toolTip = "Phonestra"
        update(connected: false, phoneAvailable: false)
    }

    /// Streaming: the phone icon with waves; a ready phone: plain; nothing: dimmed.
    func update(connected: Bool, phoneAvailable: Bool) {
        let name = connected ? "iphone.radiowaves.left.and.right" : "iphone"
        let image = NSImage(systemSymbolName: name, accessibilityDescription: "Phonestra")
        image?.isTemplate = true
        item.button?.image = image
        item.button?.appearsDisabled = !connected && !phoneAvailable
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        guard let target else { return }
        let status = menu.addItem(withTitle: statusLine(), action: nil, keyEquivalent: "")
        status.isEnabled = false
        menu.addItem(.separator())
        add(menu, "Connect", #selector(AppDelegate.connect(_:)), target)
        add(menu, "Disconnect", #selector(AppDelegate.disconnect(_:)), target)
        add(menu, "Show Phonestra Window", #selector(AppDelegate.showMainWindow(_:)), target)
        add(menu, "Switch to USB", #selector(AppDelegate.switchToUSB(_:)), target)
        add(menu, "Switch to Wi-Fi", #selector(AppDelegate.switchToWifi(_:)), target)
        add(menu, "Phones on Wi-Fi…", #selector(AppDelegate.showWifiPhones(_:)), target)
        add(menu, "Connect by Address…", #selector(AppDelegate.connectByAddress(_:)), target)
        menu.addItem(.separator())
        for (index, mode) in ScreenMode.allCases.enumerated() {
            add(menu, mode.menuTitle, #selector(AppDelegate.selectScreenMode(_:)), target).tag = index
        }
        let presets = NSMenu(title: "Preset")
        for (index, preset) in Preset.builtin.enumerated() {
            add(presets, preset.menuTitle, #selector(AppDelegate.selectPreset(_:)), target).tag = index
        }
        menu.addItem(withTitle: "Preset", action: nil, keyEquivalent: "").submenu = presets
        menu.addItem(.separator())
        add(menu, "Connect Automatically", #selector(AppDelegate.toggleConnectAutomatically(_:)), target)
        add(menu, "Turn Phone Screen Off While Connected", #selector(AppDelegate.toggleScreenOff(_:)), target)
        add(menu, "Play Phone Sound on This Mac", #selector(AppDelegate.togglePlaySound(_:)), target)
        menu.addItem(.separator())
        menu.addItem(withTitle: "Quit Phonestra", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "")
    }

    @discardableResult
    private func add(_ menu: NSMenu, _ title: String, _ action: Selector, _ target: AppDelegate) -> NSMenuItem {
        let entry = menu.addItem(withTitle: title, action: action, keyEquivalent: "")
        entry.target = target
        return entry
    }
}
