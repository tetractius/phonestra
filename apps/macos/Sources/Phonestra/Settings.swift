import Foundation
import PhonestraKit

/// UserDefaults-backed settings (domain `io.filtri.phonestra` in the app bundle).
enum Settings {
    private static let presetKey = "preset"
    private static let phoneLayoutKey = "phoneLayout"
    private static let scrollScaleKey = "scrollScale"
    private static let imageClipboardKey = "imageClipboard"
    private static let stripImageLocationKey = "stripImageLocation"

    private static let wifiBitRateKey = "wifiBitRateMbps"
    private static let wifiPhoneNameKey = "wifiPhoneName"

    /// Quality ▸ Wi-Fi Bit Rate, Mbit/s (Phase 4b, D-023). Default 8.
    static var wifiBitRateMbps: Int {
        get { (UserDefaults.standard.object(forKey: wifiBitRateKey) as? Int).flatMap { [4, 8, 12, 16].contains($0) ? $0 : nil } ?? 8 }
        set { UserDefaults.standard.set(newValue, forKey: wifiBitRateKey) }
    }

    /// The last phone seen over Wi-Fi ("SM-S928B"), for the "Wireless debugging is off" hint.
    static var wifiPhoneName: String? {
        get { UserDefaults.standard.string(forKey: wifiPhoneNameKey) }
        set { UserDefaults.standard.set(newValue, forKey: wifiPhoneNameKey) }
    }

    private static let connectAutomaticallyKey = "connectAutomatically"
    private static let screenModeKey = "screenMode"
    private static let turnScreenOffKey = "turnPhoneScreenOff"
    private static let captureSystemShortcutsKey = "captureSystemShortcuts"
    private static let askedForAccessibilityKey = "askedForAccessibility"
    private static let playSoundKey = "playSound"

    /// Connect when a phone is plugged in (Phase 4, D-022). Default on.
    static var connectAutomatically: Bool {
        get { UserDefaults.standard.object(forKey: connectAutomaticallyKey) as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: connectAutomaticallyKey) }
    }

    /// Phase 4d (D-025): play the phone's sound on this Mac (its speaker is silent meanwhile).
    /// Default on.
    static var playSound: Bool {
        get { UserDefaults.standard.object(forKey: playSoundKey) as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: playSoundKey) }
    }

    /// The phone's own screen off while connected (plan, Phase 4). Default on.
    static var turnScreenOff: Bool {
        get { UserDefaults.standard.object(forKey: turnScreenOffKey) as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: turnScreenOffKey) }
    }

    /// Keyboard ▸ Capture System Shortcuts (⌘Tab, ⌘Space, ⌃ arrows). Default on; needs the
    /// Accessibility permission.
    static var captureSystemShortcuts: Bool {
        get { UserDefaults.standard.object(forKey: captureSystemShortcutsKey) as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: captureSystemShortcutsKey) }
    }

    /// macOS's Accessibility prompt was shown once (never nag).
    static var askedForAccessibility: Bool {
        get { UserDefaults.standard.bool(forKey: askedForAccessibilityKey) }
        set { UserDefaults.standard.set(newValue, forKey: askedForAccessibilityKey) }
    }

    /// Clipboard ▸ Share Images (Phase 3, D-021). Default on.
    static var imageClipboard: Bool {
        get { UserDefaults.standard.object(forKey: imageClipboardKey) as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: imageClipboardKey) }
    }

    /// Clipboard ▸ Remove Location from Phone Photos. Default on: Gallery copies carry GPS.
    static var stripImageLocation: Bool {
        get { UserDefaults.standard.object(forKey: stripImageLocationKey) as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: stripImageLocationKey) }
    }

    /// Device ▸ Show DeX Desktop / Show Phone Screen (D-027), stored as "desktop" / "phone".
    /// Default: the DeX desktop.
    static var screenMode: ScreenMode {
        get { UserDefaults.standard.string(forKey: screenModeKey).flatMap(ScreenMode.init(rawValue:)) ?? .desktop }
        set { UserDefaults.standard.set(newValue.rawValue, forKey: screenModeKey) }
    }

    /// The selected preset, stored as "1920x1200/200"; unknown values fall back to the default.
    static var preset: Preset {
        get { UserDefaults.standard.string(forKey: presetKey).flatMap(Preset.init(storageValue:)) ?? .default }
        set { UserDefaults.standard.set(newValue.storageValue, forKey: presetKey) }
    }

    /// The layout chosen on the phone for "Phonestra Keyboard" (Keyboard ▸ Phone Layout), stored
    /// as "en-GB" / "en-US".
    static var phoneLayout: PhoneLayout {
        get { UserDefaults.standard.string(forKey: phoneLayoutKey).flatMap(PhoneLayout.init(rawValue:)) ?? .default }
        set { UserDefaults.standard.set(newValue.rawValue, forKey: phoneLayoutKey) }
    }

    /// Notches per point of trackpad scrolling (no UI yet:
    /// `defaults write io.filtri.phonestra scrollScale -float 0.15`). Read per event, so a change
    /// applies at once. Out-of-range values fall back to the default.
    static var scrollScale: Double {
        let value = UserDefaults.standard.double(forKey: scrollScaleKey) // 0 when unset
        return value > 0 && value <= 10 ? value : ScrollMapping.defaultScale
    }
}
