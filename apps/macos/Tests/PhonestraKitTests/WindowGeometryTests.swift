import CoreGraphics
import PhonestraKit
import XCTest

final class WindowGeometryTests: XCTestCase {
    let wide = CGSize(width: 1920, height: 1200) // 16:10

    func testFitIsLimitedByTheTighterSide() {
        XCTAssertEqual(WindowGeometry.fit(aspect: wide, in: CGSize(width: 1000, height: 1000)), CGSize(width: 1000, height: 625))
        XCTAssertEqual(WindowGeometry.fit(aspect: wide, in: CGSize(width: 2000, height: 500)), CGSize(width: 800, height: 500))
    }

    func testFitNeverExceedsBoundsAndKeepsTheAspect() {
        for preset in Preset.builtin {
            for bounds in [CGSize(width: 1512, height: 920), CGSize(width: 1285.2, height: 801.3), CGSize(width: 333, height: 777)] {
                let size = WindowGeometry.fit(aspect: preset.pixelSize, in: bounds)
                XCTAssertLessThanOrEqual(size.width, bounds.width)
                XCTAssertLessThanOrEqual(size.height, bounds.height)
                XCTAssertEqual(size.width / size.height, preset.pixelSize.width / preset.pixelSize.height, accuracy: 0.01)
            }
        }
    }

    func testDefaultSizeOnA14InchMacBook() {
        // 1512×982 pt screen, 945 pt visible below the menu bar, 28 pt title bar, 85%.
        let size = WindowGeometry.fitContent(aspect: wide, visibleFrame: CGSize(width: 1512, height: 945),
                                             chrome: CGSize(width: 0, height: 28), fraction: 0.85)
        XCTAssertEqual(size, CGSize(width: 1240, height: 775))
        XCTAssertLessThanOrEqual(size.height + 28, 945 * 0.85)
    }

    func testActualSizeOnRetina() {
        XCTAssertEqual(WindowGeometry.actualSize(pixels: wide, backingScale: 2), CGSize(width: 960, height: 600))
        XCTAssertEqual(WindowGeometry.actualSize(pixels: CGSize(width: 3840, height: 2160), backingScale: 2), CGSize(width: 1920, height: 1080))
        XCTAssertEqual(WindowGeometry.actualSize(pixels: CGSize(width: 1280, height: 720), backingScale: 1), CGSize(width: 1280, height: 720))
        XCTAssertEqual(WindowGeometry.actualSize(pixels: wide, backingScale: 0), wide) // no screen: treat as 1×
    }

    func testAspectChangeKeepsWidth() {
        XCTAssertEqual(WindowGeometry.keepingWidth(CGSize(width: 1200, height: 750), aspect: CGSize(width: 1920, height: 1080)),
                       CGSize(width: 1200, height: 675))
        XCTAssertEqual(WindowGeometry.keepingWidth(CGSize(width: 1200, height: 675), aspect: wide), CGSize(width: 1200, height: 750))
    }

    func testSameAspect() {
        XCTAssertTrue(WindowGeometry.sameAspect(wide, CGSize(width: 960, height: 600)))
        XCTAssertTrue(WindowGeometry.sameAspect(CGSize(width: 1920, height: 1080), CGSize(width: 3840, height: 2160)))
        XCTAssertFalse(WindowGeometry.sameAspect(wide, CGSize(width: 1920, height: 1080)))
    }

    func testAnchoredTopLeftKeepsTheTitleBarInPlace() {
        let old = CGRect(x: 100, y: 200, width: 800, height: 528)
        let new = WindowGeometry.anchoredTopLeft(old, size: CGSize(width: 800, height: 478))
        XCTAssertEqual(new.minX, old.minX)
        XCTAssertEqual(new.maxY, old.maxY)
        XCTAssertEqual(new.size, CGSize(width: 800, height: 478))
    }

    func testCentered() {
        XCTAssertEqual(WindowGeometry.centered(CGSize(width: 100, height: 50), in: CGRect(x: 0, y: 25, width: 300, height: 200)),
                       CGRect(x: 100, y: 100, width: 100, height: 50))
    }

    func testTitles() {
        XCTAssertEqual(WindowTitle.make(deviceName: nil, width: nil, height: nil), "Phonestra")
        XCTAssertEqual(WindowTitle.make(deviceName: "SM-S928B", width: 1920, height: 1200), "Phonestra — SM-S928B — 1920×1200")
        XCTAssertEqual(WindowTitle.make(deviceName: "SM-S928B", width: nil, height: nil), "Phonestra — SM-S928B")
        XCTAssertEqual(WindowTitle.fps(59.7), "60 fps")
        XCTAssertEqual(WindowTitle.fps(0.4), "0.4 fps")
    }

    /// D-027: the phone's own screen rotates; DeX preset switches keep the width as before.
    func testAdaptingKeepsTheLongSideWhenThePhoneRotates() {
        let portrait = CGSize(width: 1080, height: 2400), landscape = CGSize(width: 2400, height: 1080)
        // A tall window of 405×900 pt turns into a wide one 900 pt long.
        XCTAssertEqual(WindowGeometry.adapting(CGSize(width: 405, height: 900), from: portrait, to: landscape), CGSize(width: 900, height: 405))
        XCTAssertEqual(WindowGeometry.adapting(CGSize(width: 900, height: 405), from: landscape, to: portrait), CGSize(width: 405, height: 900))
        // From the landscape DeX desktop to the portrait phone screen: the long side stays.
        XCTAssertEqual(WindowGeometry.adapting(CGSize(width: 960, height: 600), from: CGSize(width: 1920, height: 1200), to: portrait), CGSize(width: 432, height: 960))
        // Same orientation (a DeX preset switch): the width stays, as keepingWidth.
        XCTAssertEqual(WindowGeometry.adapting(CGSize(width: 1200, height: 750), from: CGSize(width: 1920, height: 1200), to: CGSize(width: 1920, height: 1080)),
                       WindowGeometry.keepingWidth(CGSize(width: 1200, height: 750), aspect: CGSize(width: 1920, height: 1080)))
    }
}
