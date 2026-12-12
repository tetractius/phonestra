import Foundation

/// A window on the phone's DeX desktop, as the core lists them (front first).
public struct PhoneWindow: Equatable, Sendable {
    public var taskId: Int32
    public var package: String
    public var component: String
    /// The app's name ("Calculator"); the package name when the helper isn't running.
    public var label: String
    /// PNG; empty when unknown.
    public var icon: Data

    public init(taskId: Int32, package: String, component: String, label: String, icon: Data) {
        self.taskId = taskId
        self.package = package
        self.component = component
        self.label = label
        self.icon = icon
    }
}

/// The visual ⌥Tab switcher's state (D-022): KDE/GNOME style. Hold ⌥ (or ⌘, when system
/// shortcuts are captured), press Tab to step through the phone's windows shown as app icons,
/// release the modifier to bring the selected one to the front; Esc cancels. A quick ⌥Tab
/// (released before the list arrives) switches to the previous window, as before.
///
/// Pure: `handle` says whether the key goes on to the phone and which effects the app should
/// perform. Main thread.
public final class AppSwitcher {
    public enum Trigger: Equatable, Sendable {
        case option, command
    }

    public enum Effect: Equatable {
        /// Ask the source for `windows()` off the main thread, then call `loaded(_:generation:)`.
        case fetchWindows(generation: Int)
        case show([PhoneWindow], selected: Int)
        case select(Int)
        case hide
        case activate(PhoneWindow)
        /// ⌘ was used for the switcher: its release must not count as a lone ⌘ tap (app drawer).
        case cancelCommandTap
    }

    public enum Verdict: Equatable {
        case forward, swallow
    }

    private enum Phase {
        case idle
        /// The modifier is held.
        case active(Trigger)
        /// Released before the list arrived: activate when it does.
        case releasedWaiting
    }

    private var phase = Phase.idle
    /// Net Tab presses (⇧Tab and ← count -1).
    private var steps = 0
    private var windows: [PhoneWindow]?
    /// Bumped per switch; late lists of an earlier switch are dropped.
    public private(set) var generation = 0
    /// Key-downs swallowed: their key-ups are swallowed too.
    private var swallowedKeys: Set<UInt16> = []

    public init() {}

    public var isActive: Bool {
        if case .idle = phase { return false }
        return true
    }

    static let tab: UInt16 = 0x30
    static let escape: UInt16 = 0x35
    static let returnKey: UInt16 = 0x24
    static let left: UInt16 = 0x7B
    static let right: UInt16 = 0x7C
    static let space: UInt16 = 0x31

    public func handle(_ event: KeyEvent) -> (Verdict, [Effect]) {
        if !event.down {
            if swallowedKeys.remove(event.code) != nil { return (.swallow, []) }
            if case .active(let trigger) = phase, Self.isModifier(event.code), !Self.holds(trigger, event) {
                return (.forward, release())
            }
            return (.forward, [])
        }
        if Self.isModifier(event.code) {
            if case .active(let trigger) = phase, !Self.holds(trigger, event) {
                return (.forward, release())
            }
            return (.forward, [])
        }
        if event.code == Self.tab, !event.control, let trigger = Self.trigger(of: event) {
            swallowedKeys.insert(event.code)
            return (.swallow, tabPressed(trigger, backwards: event.shift))
        }
        // ⌘Space (only reaches the app while system shortcuts are captured): nothing goes to the
        // phone, so the ⌘ release is a lone ⌘ tap, which opens the app drawer with search.
        if event.code == Self.space, event.command, !event.control, !event.option, !isActive {
            swallowedKeys.insert(event.code)
            return (.swallow, [])
        }
        guard case .active = phase else { return (.forward, []) }
        // While switching, no other key reaches the phone.
        swallowedKeys.insert(event.code)
        switch event.code {
        case Self.escape:
            phase = .idle
            return (.swallow, [.hide])
        case Self.left:
            return (.swallow, step(-1))
        case Self.right:
            return (.swallow, step(1))
        case Self.returnKey:
            return (.swallow, finish())
        default:
            return (.swallow, [])
        }
    }

    /// The window list for switch `generation` arrived (empty on failure).
    public func loaded(_ list: [PhoneWindow], generation gen: Int) -> [Effect] {
        guard gen == generation else { return [] }
        switch phase {
        case .idle:
            return []
        case .active:
            windows = list
            return list.count >= 2 ? [.show(list, selected: index(in: list))] : []
        case .releasedWaiting:
            phase = .idle
            return list.count >= 2 ? [.activate(list[index(in: list)])] : []
        }
    }

    /// A tile was clicked.
    public func choose(_ i: Int) -> [Effect] {
        guard case .active = phase, let windows, windows.indices.contains(i) else { return [] }
        phase = .idle
        return [.hide, .activate(windows[i])]
    }

    /// Focus lost, session ended: forget everything.
    public func cancel() -> [Effect] {
        let wasActive = isActive
        phase = .idle
        windows = nil
        swallowedKeys.removeAll()
        return wasActive ? [.hide] : []
    }

    // MARK: - Private

    private func tabPressed(_ trigger: Trigger, backwards: Bool) -> [Effect] {
        if case .active = phase {
            return step(backwards ? -1 : 1)
        }
        generation += 1
        phase = .active(trigger)
        steps = backwards ? -1 : 1
        windows = nil
        var effects: [Effect] = [.fetchWindows(generation: generation)]
        if trigger == .command { effects.append(.cancelCommandTap) }
        return effects
    }

    private func step(_ delta: Int) -> [Effect] {
        steps += delta
        guard let windows, windows.count >= 2 else { return [] }
        return [.select(index(in: windows))]
    }

    private func release() -> [Effect] {
        guard windows != nil else {
            phase = .releasedWaiting
            return []
        }
        return finish()
    }

    private func finish() -> [Effect] {
        phase = .idle
        guard let windows, windows.count >= 2 else { return [.hide] }
        return [.hide, .activate(windows[index(in: windows)])]
    }

    private func index(in list: [PhoneWindow]) -> Int {
        ((steps % list.count) + list.count) % list.count
    }

    private static func trigger(of event: KeyEvent) -> Trigger? {
        if event.option, !event.command { return .option }
        if event.command, !event.option { return .command }
        return nil
    }

    private static func holds(_ trigger: Trigger, _ event: KeyEvent) -> Bool {
        trigger == .option ? event.option : event.command
    }

    /// Modifier keys (flagsChanged): always forwarded, so the phone's modifier state stays
    /// right; releasing the trigger's modifier ends the switch.
    private static func isModifier(_ code: UInt16) -> Bool {
        (0x36...0x3F).contains(code) // ⌘ ⌘ ⌘ ⇧ ⇪ ⌥ ⌃ ⇧ ⌥ ⌃ fn
    }
}

/// Which keys Phonestra takes from macOS while its window has the phone's keyboard and
/// Keyboard ▸ Capture System Shortcuts is on (D-022). Deliberately short: the input-source
/// switch (Fn/🌐, ⌃Space), screenshots and Force Quit always stay with the Mac.
public enum SystemShortcuts {
    /// ⌘Tab / ⇧⌘Tab (app switcher), ⌘Space (app drawer), ⌃ arrows (Mission Control, Spaces).
    public static func captures(keyCode: UInt16, command: Bool, control: Bool, option: Bool) -> Bool {
        switch keyCode {
        case 0x30: command && !control && !option // Tab
        case 0x31: command && !control && !option // Space
        case 0x7B, 0x7C, 0x7D, 0x7E: control && !command && !option // ← → ↓ ↑
        default: false
        }
    }

    /// ⌃⌥⌘Esc: stop capturing at once (hard-coded, always works while capturing).
    public static func isEscapeHotkey(keyCode: UInt16, command: Bool, control: Bool, option: Bool) -> Bool {
        keyCode == 0x35 && command && control && option
    }
}
