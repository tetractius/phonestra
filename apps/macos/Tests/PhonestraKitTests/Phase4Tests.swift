import XCTest
@testable import PhonestraKit

final class AppSwitcherTests: XCTestCase {
    private let windows = ["A", "B", "C"].enumerated().map { i, name in
        PhoneWindow(taskId: Int32(i), package: "p.\(name)", component: "p.\(name)/.Main", label: name, icon: Data())
    }

    private func key(_ code: UInt16, down: Bool = true, shift: Bool = false, option: Bool = false, command: Bool = false) -> KeyEvent {
        KeyEvent(code: code, down: down, shift: shift, option: option, command: command)
    }

    private let optionDown = KeyEvent(code: 0x3A, down: true, option: true)
    private let optionUp = KeyEvent(code: 0x3A, down: false)
    private let tab: UInt16 = 0x30

    func testHoldOptionTabTwiceAndRelease() {
        let s = AppSwitcher()
        XCTAssertEqual(s.handle(optionDown).0, .forward)
        let (v1, e1) = s.handle(key(tab, option: true))
        XCTAssertEqual(v1, .swallow)
        XCTAssertEqual(e1, [.fetchWindows(generation: 1)])
        XCTAssertEqual(s.handle(key(tab, down: false, option: true)).0, .swallow, "the Tab up of a swallowed down")
        XCTAssertEqual(s.loaded(windows, generation: 1), [.show(windows, selected: 1)])
        XCTAssertEqual(s.handle(key(tab, option: true)).1, [.select(2)])
        XCTAssertEqual(s.handle(key(tab, option: true)).1, [.select(0)], "wraps")
        XCTAssertEqual(s.handle(key(tab, shift: true, option: true)).1, [.select(2)], "⇧Tab goes back")
        let (v, e) = s.handle(optionUp)
        XCTAssertEqual(v, .forward, "the phone must see Alt released")
        XCTAssertEqual(e, [.hide, .activate(windows[2])])
        XCTAssertFalse(s.isActive)
    }

    func testQuickOptionTabSwitchesToThePreviousWindowWhenTheListArrives() {
        let s = AppSwitcher()
        _ = s.handle(optionDown)
        _ = s.handle(key(tab, option: true))
        XCTAssertEqual(s.handle(optionUp).1, [], "list not there yet")
        XCTAssertEqual(s.loaded(windows, generation: 1), [.activate(windows[1])])
    }

    func testEscapeCancelsAndOtherKeysAreSwallowedWhileSwitching() {
        let s = AppSwitcher()
        _ = s.handle(optionDown)
        _ = s.handle(key(tab, option: true))
        _ = s.loaded(windows, generation: 1)
        XCTAssertEqual(s.handle(key(0x0C, option: true)).0, .swallow, "⌥Q while switching")
        XCTAssertEqual(s.handle(key(0x35, option: true)).1, [.hide])
        XCTAssertEqual(s.handle(optionUp).1, [], "release after Esc does nothing")
    }

    func testCommandTabCancelsTheLoneCommandTapAndStaleListsAreDropped() {
        let s = AppSwitcher()
        XCTAssertEqual(s.handle(KeyEvent(code: 0x37, down: true, command: true)).0, .forward)
        XCTAssertEqual(s.handle(key(tab, command: true)).1, [.fetchWindows(generation: 1), .cancelCommandTap])
        _ = s.handle(KeyEvent(code: 0x37, down: false))
        _ = s.handle(KeyEvent(code: 0x37, down: true, command: true))
        _ = s.handle(key(tab, command: true)) // a second switch before the first list came
        XCTAssertEqual(s.loaded(windows, generation: 1), [], "stale")
        XCTAssertEqual(s.loaded(windows, generation: 2), [.show(windows, selected: 1)])
        XCTAssertEqual(s.choose(0), [.hide, .activate(windows[0])])
    }

    func testOneWindowShowsNothingAndPlainTabIsForwarded() {
        let s = AppSwitcher()
        XCTAssertEqual(s.handle(key(tab)).0, .forward)
        _ = s.handle(optionDown)
        _ = s.handle(key(tab, option: true))
        XCTAssertEqual(s.loaded(Array(windows.prefix(1)), generation: 1), [])
        XCTAssertEqual(s.handle(optionUp).1, [.hide])
    }

    func testCommandSpaceIsSwallowedSoTheCommandReleaseOpensTheDrawer() {
        let s = AppSwitcher()
        XCTAssertEqual(s.handle(key(0x31, command: true)).0, .swallow)
        XCTAssertEqual(s.handle(key(0x31, down: false, command: true)).0, .swallow)
        XCTAssertEqual(s.handle(key(0x31)).0, .forward, "plain Space")
    }

    func testSystemShortcutList() {
        XCTAssertTrue(SystemShortcuts.captures(keyCode: 0x30, command: true, control: false, option: false))
        XCTAssertTrue(SystemShortcuts.captures(keyCode: 0x31, command: true, control: false, option: false))
        XCTAssertFalse(SystemShortcuts.captures(keyCode: 0x31, command: false, control: true, option: false), "⌃Space: input source stays on the Mac")
        XCTAssertTrue(SystemShortcuts.captures(keyCode: 0x7E, command: false, control: true, option: false))
        XCTAssertFalse(SystemShortcuts.captures(keyCode: 0x15, command: true, control: true, option: false), "⌃⌘4…: screenshots stay")
        XCTAssertTrue(SystemShortcuts.isEscapeHotkey(keyCode: 0x35, command: true, control: true, option: true))
        XCTAssertFalse(SystemShortcuts.isEscapeHotkey(keyCode: 0x35, command: true, control: false, option: true))
    }
}

final class AutoConnectTests: XCTestCase {
    func testConnectsOnlyWhenAPhoneBecomesReady() {
        var auto = AutoConnect()
        XCTAssertEqual(auto.update([]).summary, .noPhone)
        let unauthorized = PhoneDevice(serial: "R5CX00TEST01", model: nil, usb: .unauthorized)
        XCTAssertEqual(auto.update([unauthorized]).connect, false)
        XCTAssertEqual(AutoConnect.summary([unauthorized]), .unauthorized)
        let ready = PhoneDevice(serial: "R5CX00TEST01", model: "SM-S928B", usb: .ready)
        let r = auto.update([ready])
        XCTAssertTrue(r.connect)
        XCTAssertEqual(r.summary, .ready(name: "SM-S928B"))
        XCTAssertFalse(auto.update([ready]).connect, "still plugged in (e.g. after Disconnect)")
        XCTAssertFalse(auto.update([]).connect)
        XCTAssertTrue(auto.update([ready]).connect, "plugged in again")
    }

    func testEachTransportCountsOnItsOwn() {
        var auto = AutoConnect()
        let both = PhoneDevice(serial: "R5CX00TEST01", model: "SM-S928B", usb: .ready, wifi: .ready)
        let wifiOnly = PhoneDevice(serial: "R5CX00TEST01", model: "SM-S928B", wifi: .ready)
        XCTAssertTrue(auto.update([wifiOnly]).connect, "at the desk: Wi-Fi alone connects (D-023)")
        XCTAssertEqual(wifiOnly.state, .wireless)
        XCTAssertTrue(auto.update([both]).connect, "plugged in while reachable over Wi-Fi")
        XCTAssertFalse(auto.update([wifiOnly]).connect, "unplugged: Wi-Fi was there already (the app offers it)")
        XCTAssertFalse(auto.update([]).connect, "Wi-Fi dropped")
        XCTAssertTrue(auto.update([wifiOnly]).connect, "Wi-Fi back: reconnect")
        XCTAssertEqual(AutoConnect.summary([wifiOnly]), .ready(name: "SM-S928B"))
    }

    func testWifiPausedAfterDisconnectButCableStillConnects() {
        var auto = AutoConnect()
        let wifiOnly = PhoneDevice(serial: "R5CX00TEST01", model: "SM-S928B", wifi: .ready)
        let both = PhoneDevice(serial: "R5CX00TEST01", model: "SM-S928B", usb: .ready, wifi: .ready)
        XCTAssertTrue(auto.update([wifiOnly]).connect)
        auto.wifiPaused = true // the user pressed Disconnect
        XCTAssertFalse(auto.update([]).connect)
        XCTAssertFalse(auto.update([wifiOnly]).connect, "the phone's Wi-Fi came back by itself")
        XCTAssertTrue(auto.update([both]).connect, "plugging in is a request")
        auto.wifiPaused = false
        XCTAssertFalse(auto.update([wifiOnly]).connect)
        XCTAssertFalse(auto.update([]).connect)
        XCTAssertTrue(auto.update([wifiOnly]).connect)
    }
}

final class WindowRestoreTests: XCTestCase {
    func testNoticeOnlyWhenWindowsWereLost() {
        XCTAssertNil(WindowRestore(requested: 3, back: 3, closed: 0, stayed: 0).notice)
        XCTAssertEqual(WindowRestore(requested: 3, back: 2, closed: 1, stayed: 0).notice, "1 window closed on the phone while it was disconnected.")
        XCTAssertEqual(WindowRestore(requested: 3, back: 1, closed: 2, stayed: 0).notice, "2 windows closed on the phone while it was disconnected.")
    }

    /// Windows that couldn't be moved are still open on the phone: never call them closed.
    func testNoticeTellsWindowsLeftOnThePhoneFromClosedOnes() {
        XCTAssertEqual(WindowRestore(requested: 3, back: 0, closed: 0, stayed: 3).notice,
                       "3 windows stayed on the phone's screen: open the apps again to bring them here.")
        XCTAssertEqual(WindowRestore(requested: 2, back: 0, closed: 1, stayed: 1).notice,
                       "1 window closed on the phone while it was disconnected. 1 window stayed on the phone's screen: open the app again to bring it here.")
    }

    func testWifiTitleShowsBitRate() {
        XCTAssertEqual(WindowTitle.streaming(transport: .wifi, fps: 60, kbitPerSecond: 7900), "Wi-Fi · 60 fps · 7.9 Mbit/s")
        XCTAssertFalse(WindowTitle.streaming(transport: .usb, fps: 60, kbitPerSecond: 7900).contains("Mbit/s"))
    }
}

final class WifiPhoneTests: XCTestCase {
    func testRowsOfferConnectPairOrInUse() {
        let mine = WifiPhone(deviceId: "R5CX00TEST01", hostPort: "192.168.1.50:37123", paired: true, connected: true, model: "SM_S928B")
        let stranger = WifiPhone(deviceId: "R5CX00TEST02", hostPort: "192.168.1.60:39001", paired: false, connected: false)
        XCTAssertEqual(mine.displayName, "SM-S928B")
        XCTAssertEqual(stranger.displayName, "Android phone")
        XCTAssertEqual(mine.detail, "R5CX00TEST01 · 192.168.1.50")
        XCTAssertEqual(mine.action(sessionDeviceId: nil, sessionTransport: nil), .connect)
        XCTAssertEqual(mine.action(sessionDeviceId: "R5CX00TEST01", sessionTransport: .usb), .connect, "switch to Wi-Fi")
        XCTAssertEqual(mine.action(sessionDeviceId: "R5CX00TEST01", sessionTransport: .wifi), .inUse)
        XCTAssertEqual(stranger.action(sessionDeviceId: "R5CX00TEST01", sessionTransport: .wifi), .pair)
        XCTAssertEqual(mine.status, "Connected over Wi-Fi")
        XCTAssertEqual(stranger.status, "Not paired with this Mac")
        var showingCode = stranger
        showingCode.pairingHostPort = "192.168.1.60:41234"
        XCTAssertEqual(showingCode.status, "Showing a pairing code")
        XCTAssertEqual(WifiPhone(deviceId: "X", hostPort: "[fe80::1]:5", paired: true, connected: false).detail, "X · [fe80::1]")
        XCTAssertEqual(WifiPhone(deviceId: "X", hostPort: "", paired: true, connected: true).detail, "X")
    }

    /// D-026: a paired phone the network's announcements don't bring: found by address.
    func testPairedPhoneThatIsntAnnouncedOffersFind() {
        let remembered = WifiPhone(deviceId: "R5CX00TEST01", hostPort: "", paired: true, connected: false, model: "SM-S928B",
                                   announced: false, lastAddress: "192.168.1.50:41235")
        XCTAssertEqual(remembered.action(sessionDeviceId: nil, sessionTransport: nil), .find)
        XCTAssertEqual(remembered.action(sessionDeviceId: "R5CX00TEST01", sessionTransport: .usb), .find, "on USB: find it on Wi-Fi")
        XCTAssertEqual(remembered.status, "Not announced on this Wi-Fi")
        XCTAssertEqual(remembered.detail, "R5CX00TEST01 · 192.168.1.50", "its last address")
        var byAddress = remembered
        byAddress.connected = true
        byAddress.hostPort = "192.168.1.50:41235"
        XCTAssertEqual(byAddress.action(sessionDeviceId: nil, sessionTransport: nil), .connect, "connected by address")
        XCTAssertEqual(byAddress.status, "Connected over Wi-Fi")
        var stranger = remembered
        stranger.paired = false
        XCTAssertEqual(stranger.action(sessionDeviceId: nil, sessionTransport: nil), .pair)
        XCTAssertEqual(WifiPhone(deviceId: "X", hostPort: "", paired: true, connected: false, announced: false, lastAddress: "192.168.1.50").detail,
                       "X · 192.168.1.50", "an address without a port")
    }

    func testListKeepsAPhoneAScanMissedForTenSeconds() {
        let mine = WifiPhone(deviceId: "R5CX00TEST01", hostPort: "192.168.1.50:37123", paired: true, connected: true)
        let stranger = WifiPhone(deviceId: "R5CX00TEST02", hostPort: "192.168.1.60:39001", paired: false, connected: false)
        var list = WifiPhoneList()
        let t0 = Date(timeIntervalSince1970: 1_000)
        XCTAssertEqual(list.update([stranger, mine], now: t0), [mine, stranger], "paired first")
        XCTAssertEqual(list.update([], now: t0 + 2), [mine, stranger], "a scan that missed both")
        // Connected, announcement missed: the address seen before is kept.
        var unannounced = mine
        unannounced.hostPort = ""
        XCTAssertEqual(list.update([unannounced], now: t0 + 9), [mine, stranger])
        XCTAssertEqual(list.update([unannounced], now: t0 + 11), [mine], "gone after 10 s")
        XCTAssertEqual(list.update([], now: t0 + 22), [])
    }
}

/// D-027: the DeX desktop or the phone's own screen.
final class ScreenModeTests: XCTestCase {
    func testDeXStaysTheDefaultAndStoredNamesAreStable() {
        XCTAssertEqual(ConnectOptions().screen, .desktop)
        XCTAssertEqual(ScreenMode.allCases, [.desktop, .phone], "menu order, and the menu tags")
        XCTAssertEqual(ScreenMode.desktop.rawValue, "desktop")
        XCTAssertEqual(ScreenMode.phone.rawValue, "phone", "stored in defaults as screenMode")
        XCTAssertEqual(ScreenMode(rawValue: "tablet"), nil)
        XCTAssertEqual(ScreenMode.phone.menuTitle, "Show Phone Screen")
        XCTAssertEqual(ScreenMode.desktop.menuTitle, "Show DeX Desktop")
    }
}
