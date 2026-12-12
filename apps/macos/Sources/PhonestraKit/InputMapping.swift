import AppKit
import Carbon.HIToolbox

// Pure conversions from AppKit events to the core's input model (D-020). Kept out of the view so
// they are unit-tested; VideoView only routes events here and the results to the source.

/// Window points → positions normalised to the video picture.
public enum PointerMapping {
    /// Where an aspect-fit (`resizeAspect`) picture of `videoSize` sits in `bounds`: the
    /// AVSampleBufferDisplayLayer's own placement, so letterboxing never skews positions.
    public static func videoRect(videoSize: CGSize, in bounds: CGRect) -> CGRect {
        guard videoSize.width > 0, videoSize.height > 0, bounds.width > 0, bounds.height > 0 else { return bounds }
        let scale = min(bounds.width / videoSize.width, bounds.height / videoSize.height)
        let size = CGSize(width: videoSize.width * scale, height: videoSize.height * scale)
        return CGRect(x: bounds.midX - size.width / 2, y: bounds.midY - size.height / 2, width: size.width, height: size.height)
    }

    /// `point` in the view's (unflipped, bottom-left origin) coordinates → (0..1, 0..1) with the
    /// origin at the picture's top-left, as the phone counts. Outside the picture: nil, or the
    /// nearest edge when `clamp` (drags and releases that leave the window).
    public static func normalized(_ point: CGPoint, in videoRect: CGRect, clamp: Bool) -> CGPoint? {
        guard videoRect.width > 0, videoRect.height > 0 else { return nil }
        let x = (point.x - videoRect.minX) / videoRect.width
        let y = (videoRect.maxY - point.y) / videoRect.height
        let inside = (0...1).contains(x) && (0...1).contains(y)
        guard inside || clamp else { return nil }
        return CGPoint(x: min(max(x, 0), 1), y: min(max(y, 0), 1))
    }
}

/// Trackpad and wheel deltas → wheel "notches" (1.0 = one wheel step, D-020).
public enum ScrollMapping {
    /// Notches per point of precise (trackpad, Magic Mouse) scrolling. Tuned by feel; a setting.
    public static let defaultScale = 0.1

    /// - Precise deltas are points: × `scale`. Line deltas (a wheel) are notches already.
    /// - Vertical keeps the sign macOS reports, which already reflects "natural scrolling":
    ///   positive = the content moves down = Android scrolls up (AXIS_VSCROLL > 0).
    /// - Horizontal is negated: macOS reports positive = scroll left, Android's AXIS_HSCROLL is
    ///   positive = right (scrcpy/SDL negate it the same way).
    public static func notches(deltaX: Double, deltaY: Double, precise: Bool, scale: Double) -> (dx: Double, dy: Double) {
        let factor = precise ? scale : 1
        return (dx: -deltaX * factor, dy: deltaY * factor)
    }

    public static func notches(from event: NSEvent, scale: Double) -> (dx: Double, dy: Double) {
        notches(deltaX: Double(event.scrollingDeltaX), deltaY: Double(event.scrollingDeltaY),
                precise: event.hasPreciseScrollingDeltas, scale: scale)
    }
}

/// NSEvent key events → `KeyEvent`s.
public enum KeyEventMapping {
    /// `kVK_ANSI_V`: with ⌘ or ⌃ the phone gets Ctrl+V (shortcuts go by position).
    public static let vKeyCode: UInt16 = 0x09
    public static let capsLockKeyCode: UInt16 = 0x39

    /// keyDown / keyUp → one event (nil for other types). Key-down text is `characters` of the
    /// active input source, minus AppKit's private-use function-key characters (arrows, F-keys:
    /// U+F700–U+F8FF), which aren't text.
    public static func keyEvent(from event: NSEvent) -> KeyEvent? {
        guard event.type == .keyDown || event.type == .keyUp else { return nil }
        let down = event.type == .keyDown
        let text = down ? textOf(event.characters ?? "") : ""
        return make(code: event.keyCode, down: down, isRepeat: down && event.isARepeat, text: text, flags: event.modifierFlags)
    }

    /// flagsChanged → the modifier key's down or up (decided from the flags after the change);
    /// Caps Lock → down + up per toggle; Fn → its own down/up (the core ignores it). Unknown
    /// key codes → none.
    public static func modifierEvents(from event: NSEvent) -> [KeyEvent] {
        guard event.type == .flagsChanged else { return [] }
        return modifierEvents(code: event.keyCode, flags: event.modifierFlags)
    }

    public static func modifierEvents(code: UInt16, flags: NSEvent.ModifierFlags) -> [KeyEvent] {
        if code == capsLockKeyCode {
            return [make(code: code, down: true, flags: flags), make(code: code, down: false, flags: flags)]
        }
        guard let down = modifierIsDown(code: code, flags: flags) else { return [] }
        return [make(code: code, down: down, flags: flags)]
    }

    /// Whether the modifier key `code` is held according to `flags`. The device-dependent bits
    /// (IOKit's NX_DEVICE*KEYMASK, low 16 bits of the raw flags) tell left from right, so
    /// releasing one Shift while the other is held reads as "up". Events without them (some
    /// synthetic ones) fall back to the device-independent flag. Nil: not a modifier key.
    public static func modifierIsDown(code: UInt16, flags: NSEvent.ModifierFlags) -> Bool? {
        guard let key = modifierKeys[code] else { return nil }
        let raw = flags.rawValue
        if key.familyMask != 0, raw & key.familyMask != 0 {
            return raw & key.deviceMask != 0
        }
        return flags.contains(key.flag)
    }

    private struct ModifierKey {
        let deviceMask: UInt
        /// Both sides' device bits.
        let familyMask: UInt
        let flag: NSEvent.ModifierFlags
    }

    private static let modifierKeys: [UInt16: ModifierKey] = [
        0x38: ModifierKey(deviceMask: 0x0002, familyMask: 0x0006, flag: .shift), // Shift
        0x3C: ModifierKey(deviceMask: 0x0004, familyMask: 0x0006, flag: .shift), // right Shift
        0x3B: ModifierKey(deviceMask: 0x0001, familyMask: 0x2001, flag: .control), // Control
        0x3E: ModifierKey(deviceMask: 0x2000, familyMask: 0x2001, flag: .control), // right Control
        0x3A: ModifierKey(deviceMask: 0x0020, familyMask: 0x0060, flag: .option), // Option
        0x3D: ModifierKey(deviceMask: 0x0040, familyMask: 0x0060, flag: .option), // right Option
        0x37: ModifierKey(deviceMask: 0x0008, familyMask: 0x0018, flag: .command), // Command
        0x36: ModifierKey(deviceMask: 0x0010, familyMask: 0x0018, flag: .command), // right Command
        0x3F: ModifierKey(deviceMask: 0, familyMask: 0, flag: .function), // Fn / 🌐
    ]

    static func textOf(_ characters: String) -> String {
        characters.unicodeScalars.contains { (0xF700...0xF8FF).contains($0.value) } ? "" : characters
    }

    static func make(code: UInt16, down: Bool, isRepeat: Bool = false, text: String = "", flags: NSEvent.ModifierFlags) -> KeyEvent {
        KeyEvent(code: code, down: down, isRepeat: isRepeat, text: text,
                 shift: flags.contains(.shift), control: flags.contains(.control), option: flags.contains(.option),
                 command: flags.contains(.command), capsLock: flags.contains(.capsLock))
    }

    /// A key-down the phone will see as Ctrl+V (⌘V or ⌃V by position): sync the pasteboard first.
    public static func isPaste(_ event: KeyEvent) -> Bool {
        event.down && !event.isRepeat && event.code == vKeyCode && (event.command || event.control)
    }
}

/// Which key-downs stay with the Mac while the video has focus (D-020). Everything else goes to
/// the phone, ⌘-combinations included (⌘ → Ctrl there).
public enum ShortcutPolicy {
    /// Every ⌃⌘ combination (the app's menu shortcuts live there; the phone loses nothing,
    /// since ⌘ and ⌃ both become Ctrl) and ⌘Q.
    public static func keepsOnMac(charactersIgnoringModifiers: String?, flags: NSEvent.ModifierFlags) -> Bool {
        let mods = flags.intersection([.command, .control, .option, .shift])
        if mods.isSuperset(of: [.command, .control]) { return true }
        return mods == [.command] && charactersIgnoringModifiers?.lowercased() == "q"
    }

    public static func keepsOnMac(_ event: NSEvent) -> Bool {
        guard event.type == .keyDown || event.type == .keyUp else { return false }
        return keepsOnMac(charactersIgnoringModifiers: event.charactersIgnoringModifiers, flags: event.modifierFlags)
    }
}

extension KeyboardShape {
    /// From a Carbon keyboard type (`LMGetKbdType()`, or a key event's
    /// `CGEventField.keyboardEventKeyboardType`) via `KBGetLayoutType`. Unknown → ANSI.
    public init(keyboardType: Int) {
        switch KBGetLayoutType(Int16(truncatingIfNeeded: keyboardType)) {
        case PhysicalKeyboardLayoutType(kKeyboardISO): self = .iso
        case PhysicalKeyboardLayoutType(kKeyboardJIS): self = .jis
        default: self = .ansi
        }
    }

    /// The keyboard last typed on.
    public static var lastUsedKeyboardType: Int { Int(LMGetKbdType()) }

    /// The keyboard type a key event came from (0 when the event doesn't say).
    public static func keyboardType(of event: NSEvent) -> Int {
        Int(event.cgEvent?.getIntegerValueField(.keyboardEventKeyboardType) ?? 0)
    }
}
