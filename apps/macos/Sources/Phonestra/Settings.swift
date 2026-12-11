import Foundation
import PhonestraKit

/// UserDefaults-backed settings (domain `io.filtri.phonestra` in the app bundle).
enum Settings {
    private static let presetKey = "preset"

    /// The selected preset, stored as "1920x1200/200"; unknown values fall back to the default.
    static var preset: Preset {
        get { UserDefaults.standard.string(forKey: presetKey).flatMap(Preset.init(storageValue:)) ?? .default }
        set { UserDefaults.standard.set(newValue.storageValue, forKey: presetKey) }
    }
}
