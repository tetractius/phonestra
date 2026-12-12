import AppKit
import ApplicationServices
import PhonestraKit

/// Takes a short list of system shortcuts (⌘Tab, ⌘Space, ⌃ arrows: `SystemShortcuts`) from
/// macOS while Phonestra's window has the phone's keyboard, and hands them to the video view
/// (D-022). A CGEventTap sees keys before the Dock, Spotlight and Mission Control; it needs the
/// Accessibility permission (the stable local signature keeps the grant across updates, D-016).
///
/// The tap runs on its own thread, so a busy main thread never delays the Mac's keyboard; it is
/// "armed" only while Phonestra is frontmost with the phone's keyboard, and otherwise lets every
/// event through untouched. ⌃⌥⌘Esc disarms it at once (`onEscape`).
final class SystemShortcutCapture: @unchecked Sendable {
    private let deliver: @MainActor (NSEvent) -> Void
    private let onEscape: @MainActor () -> Void
    private let lock = NSLock()
    private var armedValue = false
    private var tap: CFMachPort?
    private var runLoop: CFRunLoop?

    init(deliver: @escaping @MainActor (NSEvent) -> Void, onEscape: @escaping @MainActor () -> Void) {
        self.deliver = deliver
        self.onEscape = onEscape
    }

    /// Whether captured keys go to the phone right now.
    var armed: Bool {
        get { lock.withLock { armedValue } }
        set { lock.withLock { armedValue = newValue } }
    }

    var isInstalled: Bool { lock.withLock { tap != nil } }

    static var isTrusted: Bool { AXIsProcessTrusted() }

    /// macOS's "Phonestra would like to control this computer" prompt (it opens System Settings).
    static func requestTrust() {
        let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
        _ = AXIsProcessTrustedWithOptions([key: true] as CFDictionary)
    }

    static func openAccessibilitySettings() {
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
            NSWorkspace.shared.open(url)
        }
    }

    /// Creates the tap. False without the Accessibility permission.
    @discardableResult
    func install() -> Bool {
        guard !isInstalled else { return true }
        let mask = CGEventMask(1 << CGEventType.keyDown.rawValue) | CGEventMask(1 << CGEventType.keyUp.rawValue)
        let callback: CGEventTapCallBack = { _, type, event, refcon in
            guard let refcon else { return Unmanaged.passUnretained(event) }
            return Unmanaged<SystemShortcutCapture>.fromOpaque(refcon).takeUnretainedValue().handle(type, event)
        }
        guard let tap = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: .defaultTap,
                                          eventsOfInterest: mask, callback: callback,
                                          userInfo: Unmanaged.passUnretained(self).toOpaque()) else {
            Log.shared.warn("system shortcuts: no event tap (Accessibility permission missing)", tag: "input")
            return false
        }
        let source = CFMachPortCreateRunLoopSource(nil, tap, 0)
        lock.withLock { self.tap = tap }
        let ready = DispatchSemaphore(value: 0)
        let thread = Thread { [self] in
            let loop = CFRunLoopGetCurrent()
            lock.withLock { runLoop = loop }
            CFRunLoopAddSource(loop, source, .commonModes)
            CGEvent.tapEnable(tap: tap, enable: true)
            ready.signal()
            CFRunLoopRun()
        }
        thread.name = "phonestra-shortcut-tap"
        thread.qualityOfService = .userInteractive
        thread.start()
        ready.wait()
        Log.shared.info("system shortcuts: event tap installed", tag: "input")
        return true
    }

    func uninstall() {
        let (tap, loop) = lock.withLock { () -> (CFMachPort?, CFRunLoop?) in
            defer { self.tap = nil; runLoop = nil; armedValue = false }
            return (self.tap, runLoop)
        }
        if let tap {
            CGEvent.tapEnable(tap: tap, enable: false)
            CFMachPortInvalidate(tap)
        }
        if let loop { CFRunLoopStop(loop) }
    }

    /// On the tap thread. Returning nil takes the event from macOS.
    private func handle(_ type: CGEventType, _ event: CGEvent) -> Unmanaged<CGEvent>? {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if let tap = lock.withLock({ tap }) { CGEvent.tapEnable(tap: tap, enable: true) }
            return Unmanaged.passUnretained(event)
        }
        guard type == .keyDown || type == .keyUp, armed else { return Unmanaged.passUnretained(event) }
        let code = UInt16(truncatingIfNeeded: event.getIntegerValueField(.keyboardEventKeycode))
        let flags = event.flags
        let command = flags.contains(.maskCommand), control = flags.contains(.maskControl), option = flags.contains(.maskAlternate)
        if type == .keyDown, SystemShortcuts.isEscapeHotkey(keyCode: code, command: command, control: control, option: option) {
            armed = false
            DispatchQueue.main.async { [onEscape] in MainActor.assumeIsolated { onEscape() } }
            return nil
        }
        guard SystemShortcuts.captures(keyCode: code, command: command, control: control, option: option),
              let copy = event.copy() else { return Unmanaged.passUnretained(event) }
        DispatchQueue.main.async { [deliver] in
            MainActor.assumeIsolated {
                if let ns = NSEvent(cgEvent: copy) { deliver(ns) }
            }
        }
        return nil
    }
}
