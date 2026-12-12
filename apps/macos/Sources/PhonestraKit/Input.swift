import Foundation

// Phase 2 input model on the Swift side (D-020). Mirrors the core's FFI records
// (crates/phonestra-ffi/src/lib.rs: FfiKeyEvent, FfiMouseButton, FfiKeyboardConfig) so the app
// and its tests don't depend on the generated bindings; CoreStreamSource converts.

/// One raw macOS key event. The core decides positional vs character translation (D-020).
public struct KeyEvent: Equatable, Sendable, CustomStringConvertible {
    /// `NSEvent.keyCode` (Carbon `kVK_*`).
    public var code: UInt16
    public var down: Bool
    /// The Mac's auto-repeat (the core drops these; Android repeats held keys itself).
    public var isRepeat: Bool
    /// `NSEvent.characters` of the active input source on key-down; "" on key-up and for
    /// modifier (flagsChanged) events.
    public var text: String
    public var shift: Bool
    public var control: Bool
    public var option: Bool
    public var command: Bool
    public var capsLock: Bool

    public init(code: UInt16, down: Bool, isRepeat: Bool = false, text: String = "",
                shift: Bool = false, control: Bool = false, option: Bool = false, command: Bool = false, capsLock: Bool = false) {
        self.code = code
        self.down = down
        self.isRepeat = isRepeat
        self.text = text
        self.shift = shift
        self.control = control
        self.option = option
        self.command = command
        self.capsLock = capsLock
    }

    /// For logs; never includes the typed text.
    public var description: String {
        let mods = [shift ? "⇧" : "", control ? "⌃" : "", option ? "⌥" : "", command ? "⌘" : "", capsLock ? "⇪" : ""].joined()
        return String(format: "key 0x%02X %@%@%@", code, down ? "down" : "up", isRepeat ? " repeat" : "", mods.isEmpty ? "" : " " + mods)
    }
}

/// Mouse buttons the phone knows (scrcpy SDK mouse: PRIMARY, SECONDARY, TERTIARY, BACK, FORWARD).
public enum MouseButton: String, Sendable, CaseIterable {
    case left, right, middle, back, forward

    /// `NSEvent.buttonNumber`: 0 left, 1 right, 2 middle, 3 back, 4 forward; others → nil.
    public init?(buttonNumber: Int) {
        switch buttonNumber {
        case 0: self = .left
        case 1: self = .right
        case 2: self = .middle
        case 3: self = .back
        case 4: self = .forward
        default: return nil
        }
    }
}

/// Physical keyboard shape of the Mac (`KBGetLayoutType`): ISO has the extra key left of Z.
public enum KeyboardShape: String, Sendable {
    case ansi, iso, jis
}

/// The layout chosen on the phone for "Phonestra Keyboard" (D-020).
public enum PhoneLayout: String, Sendable, CaseIterable {
    case englishUK = "en-GB"
    case englishUS = "en-US"

    public static let `default` = PhoneLayout.englishUK

    /// As Android names it in Settings › General management › Physical keyboard.
    public var menuTitle: String {
        switch self {
        case .englishUK: "English (UK)"
        case .englishUS: "English (US)"
        }
    }
}

/// What a Mac modifier key becomes on the phone.
public enum PhoneModifier: String, Sendable {
    case ctrl, alt, meta, none
}

/// Keyboard configuration for the core (`FfiKeyboardConfig`).
public struct KeyboardConfig: Equatable, Sendable, CustomStringConvertible {
    public var shape: KeyboardShape
    public var phoneLayout: PhoneLayout
    public var command: PhoneModifier
    public var control: PhoneModifier
    public var option: PhoneModifier

    /// D-020 defaults: ⌘ → Ctrl (so ⌘C/⌘V/⌘Z/⌘A work), ⌃ → Ctrl, ⌥ → Alt.
    public init(shape: KeyboardShape, phoneLayout: PhoneLayout,
                command: PhoneModifier = .ctrl, control: PhoneModifier = .ctrl, option: PhoneModifier = .alt) {
        self.shape = shape
        self.phoneLayout = phoneLayout
        self.command = command
        self.control = control
        self.option = option
    }

    public var description: String {
        "\(shape.rawValue.uppercased()) keyboard, phone layout \(phoneLayout.menuTitle), ⌘→\(command.rawValue) ⌃→\(control.rawValue) ⌥→\(option.rawValue)"
    }
}

/// Per-session input options (`FfiSessionOptions.keyboard` / `.clipboardSync`).
public struct InputOptions: Equatable, Sendable {
    public var keyboard: KeyboardConfig
    /// Server clipboard autosync, both directions.
    public var clipboardSync: Bool
    /// Images both ways (Phase 3, D-021).
    public var imageClipboard: Bool
    /// Not input, but per session like the rest: the phone's own screen off while connected
    /// (Phase 4, D-022).
    public var screenOff: Bool

    public init(keyboard: KeyboardConfig, clipboardSync: Bool, imageClipboard: Bool = false, screenOff: Bool = false) {
        self.keyboard = keyboard
        self.clipboardSync = clipboardSync
        self.imageClipboard = imageClipboard
        self.screenOff = screenOff
    }
}
