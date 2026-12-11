import PhonestraKit
import XCTest

final class PresetTests: XCTestCase {
    func testBuiltinMatchesTheCore() {
        // crates/phonestra-core/src/preset.rs, Preset::BUILTIN (menu order) and DEFAULT.
        XCTAssertEqual(Preset.builtin.map(\.storageValue), ["1920x1200/200", "1920x1080/200", "1280x720/160", "3840x2160/400"])
        XCTAssertEqual(Preset.default, Preset.builtin[0])
    }

    func testMenuTitles() {
        XCTAssertEqual(Preset.builtin.map(\.menuTitle), [
            "1920×1200 · 200 dpi (Default)",
            "1920×1080 · 200 dpi",
            "1280×720 · 160 dpi",
            "3840×2160 · 400 dpi",
        ])
        XCTAssertEqual(Preset.default.sizeLabel, "1920×1200")
    }

    func testStorageRoundTrip() {
        for preset in Preset.builtin {
            XCTAssertEqual(Preset(storageValue: preset.storageValue), preset)
        }
    }

    func testStorageRejectsUnknownValues() {
        XCTAssertNil(Preset(storageValue: "1920x1200/300"))
        XCTAssertNil(Preset(storageValue: "garbage"))
        XCTAssertNil(Preset(storageValue: ""))
    }
}
