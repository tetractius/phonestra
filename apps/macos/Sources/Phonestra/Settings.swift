import Foundation
import PhonestraKit

/// UserDefaults-backed settings (domain `io.filtri.phonestra` in the app bundle).
enum Settings {
    private static let presetKey = "preset"
    private static let phoneLayoutKey = "phoneLayout"
    private static let scrollScaleKey = "scrollScale"
    private static let imageClipboardKey = "imageClipboard"
    private static let stripImageLocationKey = "stripImageLocation"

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
