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
        let unauthorized = PhoneDevice(serial: "R5CX00TEST01", model: nil, state: .unauthorized)
        XCTAssertEqual(auto.update([unauthorized]).connect, false)
        XCTAssertEqual(AutoConnect.summary([unauthorized]), .unauthorized)
        let ready = PhoneDevice(serial: "R5CX00TEST01", model: "SM-S928B", state: .ready)
        let r = auto.update([ready])
        XCTAssertTrue(r.connect)
        XCTAssertEqual(r.summary, .ready(name: "SM-S928B"))
        XCTAssertFalse(auto.update([ready]).connect, "still plugged in (e.g. after Disconnect)")
        XCTAssertFalse(auto.update([]).connect)
        XCTAssertTrue(auto.update([ready]).connect, "plugged in again")
    }
}
