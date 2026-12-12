import AppKit
import Carbon.HIToolbox
import PhonestraKit
import ImageIO
import XCTest

final class PointerMappingTests: XCTestCase {
    func testVideoRectFillsBoundsOfTheSameAspect() {
        let bounds = CGRect(x: 0, y: 0, width: 960, height: 600)
        XCTAssertEqual(PointerMapping.videoRect(videoSize: CGSize(width: 1920, height: 1200), in: bounds), bounds)
    }

    func testVideoRectIsLetterboxedAndPillarboxed() {
        // 16:9 picture in a 16:10 view: bands above and below.
        let letterbox = PointerMapping.videoRect(videoSize: CGSize(width: 1920, height: 1080), in: CGRect(x: 0, y: 0, width: 1000, height: 625))
        assertRect(letterbox, CGRect(x: 0, y: 31.25, width: 1000, height: 562.5))
        // 16:10 picture in a 2:1 view: bands left and right.
        let pillarbox = PointerMapping.videoRect(videoSize: CGSize(width: 1920, height: 1200), in: CGRect(x: 0, y: 0, width: 1200, height: 600))
        assertRect(pillarbox, CGRect(x: 120, y: 0, width: 960, height: 600))
    }

    private func assertRect(_ a: CGRect, _ b: CGRect, file: StaticString = #filePath, line: UInt = #line) {
        for (x, y) in [(a.minX, b.minX), (a.minY, b.minY), (a.width, b.width), (a.height, b.height)] {
            XCTAssertEqual(x, y, accuracy: 1e-9, "\(a) vs \(b)", file: file, line: line)
        }
    }

    func testNormalisedPositionsHaveATopLeftOrigin() throws {
        let rect = CGRect(x: 0, y: 0, width: 1000, height: 625)
        XCTAssertEqual(PointerMapping.normalized(CGPoint(x: 0, y: 625), in: rect, clamp: false), CGPoint(x: 0, y: 0)) // top-left
        XCTAssertEqual(PointerMapping.normalized(CGPoint(x: 1000, y: 0), in: rect, clamp: false), CGPoint(x: 1, y: 1)) // bottom-right
        XCTAssertEqual(PointerMapping.normalized(CGPoint(x: 500, y: 312.5), in: rect, clamp: false), CGPoint(x: 0.5, y: 0.5))
        let p = try XCTUnwrap(PointerMapping.normalized(CGPoint(x: 250, y: 500), in: rect, clamp: false))
        XCTAssertEqual(p.x, 0.25, accuracy: 1e-9)
        XCTAssertEqual(p.y, 0.2, accuracy: 1e-9)
    }

    func testLetterboxBandsAreOutsideThePicture() throws {
        let rect = PointerMapping.videoRect(videoSize: CGSize(width: 1920, height: 1080), in: CGRect(x: 0, y: 0, width: 1000, height: 625))
        // In the top band (view y 600 > 593.75): no hover there…
        XCTAssertNil(PointerMapping.normalized(CGPoint(x: 500, y: 600), in: rect, clamp: false))
        XCTAssertNil(PointerMapping.normalized(CGPoint(x: 500, y: 10), in: rect, clamp: false))
        // …but a drag that goes there sticks to the edge.
        XCTAssertEqual(PointerMapping.normalized(CGPoint(x: 500, y: 600), in: rect, clamp: true), CGPoint(x: 0.5, y: 0))
        XCTAssertEqual(PointerMapping.normalized(CGPoint(x: 500, y: 10), in: rect, clamp: true), CGPoint(x: 0.5, y: 1))
        // The picture's own top edge maps to 0, not to the band's.
        let top = try XCTUnwrap(PointerMapping.normalized(CGPoint(x: 0, y: 593.75), in: rect, clamp: false))
        XCTAssertEqual(top.y, 0, accuracy: 1e-9)
        let mid = try XCTUnwrap(PointerMapping.normalized(CGPoint(x: 1000, y: 312.5), in: rect, clamp: false))
        XCTAssertEqual(mid.x, 1, accuracy: 1e-9)
        XCTAssertEqual(mid.y, 0.5, accuracy: 1e-9)
    }

    func testOutsideTheWindowClampsBothAxes() {
        let rect = CGRect(x: 120, y: 0, width: 960, height: 600)
        XCTAssertNil(PointerMapping.normalized(CGPoint(x: 100, y: 300), in: rect, clamp: false)) // pillar band
        XCTAssertEqual(PointerMapping.normalized(CGPoint(x: -40, y: 900), in: rect, clamp: true), CGPoint(x: 0, y: 0))
        XCTAssertEqual(PointerMapping.normalized(CGPoint(x: 5000, y: -3), in: rect, clamp: true), CGPoint(x: 1, y: 1))
    }

    func testDegenerateSizes() {
        let bounds = CGRect(x: 0, y: 0, width: 100, height: 100)
        XCTAssertEqual(PointerMapping.videoRect(videoSize: .zero, in: bounds), bounds)
        XCTAssertNil(PointerMapping.normalized(.zero, in: .zero, clamp: true))
    }

    func testMouseButtonNumbers() {
        XCTAssertEqual((0...4).map { MouseButton(buttonNumber: $0) }, [.left, .right, .middle, .back, .forward])
        XCTAssertNil(MouseButton(buttonNumber: 5))
    }
}

final class ScrollMappingTests: XCTestCase {
    func testPreciseDeltasAreScaledLineDeltasAreNotches() {
        let precise = ScrollMapping.notches(deltaX: 5, deltaY: 10, precise: true, scale: 0.1)
        XCTAssertEqual(precise.dy, 1, accuracy: 1e-9) // fingers down (natural) → positive → scroll up
        XCTAssertEqual(precise.dx, -0.5, accuracy: 1e-9) // macOS + = left, Android + = right
        let wheel = ScrollMapping.notches(deltaX: 0, deltaY: -3, precise: false, scale: 0.1)
        XCTAssertEqual(wheel.dy, -3)
        XCTAssertEqual(wheel.dx, 0)
        XCTAssertEqual(ScrollMapping.notches(deltaX: 0, deltaY: 10, precise: true, scale: 0.25).dy, 2.5, accuracy: 1e-9)
    }

    func testFromRealScrollEvents() throws {
        // Pixel units: what a trackpad sends (hasPreciseScrollingDeltas).
        let trackpad = try XCTUnwrap(CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2, wheel1: 12, wheel2: -5, wheel3: 0)
            .flatMap(NSEvent.init(cgEvent:)))
        XCTAssertTrue(trackpad.hasPreciseScrollingDeltas)
        let t = ScrollMapping.notches(from: trackpad, scale: 0.1)
        XCTAssertEqual(t.dy, 1.2, accuracy: 1e-6)
        XCTAssertEqual(t.dx, 0.5, accuracy: 1e-6)
        // Line units: a wheel.
        let wheel = try XCTUnwrap(CGEvent(scrollWheelEvent2Source: nil, units: .line, wheelCount: 2, wheel1: 3, wheel2: -1, wheel3: 0)
            .flatMap(NSEvent.init(cgEvent:)))
        XCTAssertFalse(wheel.hasPreciseScrollingDeltas)
        let w = ScrollMapping.notches(from: wheel, scale: 0.1)
        XCTAssertEqual(w.dy, 3, accuracy: 1e-6)
        XCTAssertEqual(w.dx, 1, accuracy: 1e-6)
    }
}

final class KeyEventMappingTests: XCTestCase {
    private func keyEvent(_ type: NSEvent.EventType, _ chars: String, code: UInt16, flags: NSEvent.ModifierFlags = [], isRepeat: Bool = false) throws -> NSEvent {
        try XCTUnwrap(NSEvent.keyEvent(with: type, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: 0, context: nil,
                                       characters: chars, charactersIgnoringModifiers: chars, isARepeat: isRepeat, keyCode: code))
    }

    private func flagsChanged(_ code: UInt16, _ flags: NSEvent.ModifierFlags) throws -> [KeyEvent] {
        KeyEventMapping.modifierEvents(from: try keyEvent(.flagsChanged, "", code: code, flags: flags))
    }

    func testKeyDownAndUp() throws {
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyDown, "a", code: 0x00)), KeyEvent(code: 0x00, down: true, text: "a"))
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyUp, "a", code: 0x00)), KeyEvent(code: 0x00, down: false, text: ""))
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyDown, "A", code: 0x00, flags: .shift)),
                       KeyEvent(code: 0x00, down: true, text: "A", shift: true))
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyDown, "a", code: 0x00, isRepeat: true))?.isRepeat, true)
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyUp, "a", code: 0x00, isRepeat: true))?.isRepeat, false)
    }

    func testModifiersAndInputSourceCharactersPassThrough() throws {
        // ⌘C: text and ⌘ go to the core, which sends Ctrl+C by position.
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyDown, "c", code: 0x08, flags: .command)),
                       KeyEvent(code: 0x08, down: true, text: "c", command: true))
        // U.S. input source ⌥3 = £, British Shift+3 = £: whatever the active source produced.
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyDown, "£", code: 0x14, flags: .option)),
                       KeyEvent(code: 0x14, down: true, text: "£", option: true))
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyDown, "£", code: 0x14, flags: .shift)),
                       KeyEvent(code: 0x14, down: true, text: "£", shift: true))
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyDown, "\u{01}", code: 0x00, flags: .control)),
                       KeyEvent(code: 0x00, down: true, text: "\u{01}", control: true))
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyDown, "A", code: 0x00, flags: .capsLock)),
                       KeyEvent(code: 0x00, down: true, text: "A", capsLock: true))
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyDown, "\r", code: 0x24))?.text, "\r")
    }

    func testFunctionKeyCharactersAreNotText() throws {
        let up = String(UnicodeScalar(NSUpArrowFunctionKey)!)
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyDown, up, code: 0x7E, flags: [.function, .numericPad])),
                       KeyEvent(code: 0x7E, down: true, text: ""))
        let f5 = String(UnicodeScalar(NSF5FunctionKey)!)
        XCTAssertEqual(KeyEventMapping.keyEvent(from: try keyEvent(.keyDown, f5, code: 0x60, flags: .function))?.text, "")
    }

    func testFlagsChangedIsNotAKeyEvent() throws {
        XCTAssertNil(KeyEventMapping.keyEvent(from: try keyEvent(.flagsChanged, "", code: 0x38, flags: .shift)))
        XCTAssertEqual(KeyEventMapping.modifierEvents(from: try keyEvent(.keyDown, "a", code: 0)), [])
    }

    /// Each modifier: down when its flag (and its side's device bit) is set, up when cleared.
    func testEachModifierDecodesDownAndUp() throws {
        let modifiers: [(code: UInt16, device: UInt, flag: NSEvent.ModifierFlags)] = [
            (0x38, 0x0002, .shift), (0x3C, 0x0004, .shift),
            (0x3B, 0x0001, .control), (0x3E, 0x2000, .control),
            (0x3A, 0x0020, .option), (0x3D, 0x0040, .option),
            (0x37, 0x0008, .command), (0x36, 0x0010, .command),
        ]
        for m in modifiers {
            let held = NSEvent.ModifierFlags(rawValue: m.flag.rawValue | m.device)
            let down = try flagsChanged(m.code, held)
            XCTAssertEqual(down.count, 1, "0x\(String(m.code, radix: 16))")
            XCTAssertEqual(down.first?.down, true, "0x\(String(m.code, radix: 16)) down")
            XCTAssertEqual(down.first?.text, "")
            XCTAssertEqual(down.first?.shift, m.flag == .shift)
            XCTAssertEqual(down.first?.control, m.flag == .control)
            XCTAssertEqual(down.first?.option, m.flag == .option)
            XCTAssertEqual(down.first?.command, m.flag == .command)
            XCTAssertEqual(try flagsChanged(m.code, []), [KeyEvent(code: m.code, down: false)], "0x\(String(m.code, radix: 16)) up")
            // Without device bits (synthetic events) the device-independent flag decides.
            XCTAssertEqual(try flagsChanged(m.code, m.flag).first?.down, true, "0x\(String(m.code, radix: 16)) generic")
        }
    }

    func testReleasingOneSideWhileTheOtherIsHeld() throws {
        // Both Shifts held, left released: .shift stays set, only the right Shift's bit remains.
        let rightOnly = NSEvent.ModifierFlags(rawValue: NSEvent.ModifierFlags.shift.rawValue | 0x0004)
        XCTAssertEqual(try flagsChanged(0x38, rightOnly).first?.down, false)
        XCTAssertEqual(try flagsChanged(0x3C, rightOnly).first?.down, true)
        let leftCommandOnly = NSEvent.ModifierFlags(rawValue: NSEvent.ModifierFlags.command.rawValue | 0x0008)
        XCTAssertEqual(try flagsChanged(0x36, leftCommandOnly).first?.down, false)
        XCTAssertEqual(try flagsChanged(0x37, leftCommandOnly).first?.down, true)
        // Device bits of another modifier family don't count.
        let optionAndShift = NSEvent.ModifierFlags(rawValue: NSEvent.ModifierFlags([.option, .shift]).rawValue | 0x0020 | 0x0002)
        XCTAssertEqual(try flagsChanged(0x37, optionAndShift).first?.down, false)
        XCTAssertEqual(try flagsChanged(0x3A, optionAndShift).first?.down, true)
    }

    func testCapsLockSendsDownAndUpPerToggle() throws {
        XCTAssertEqual(try flagsChanged(0x39, .capsLock),
                       [KeyEvent(code: 0x39, down: true, capsLock: true), KeyEvent(code: 0x39, down: false, capsLock: true)])
        XCTAssertEqual(try flagsChanged(0x39, []), [KeyEvent(code: 0x39, down: true), KeyEvent(code: 0x39, down: false)])
    }

    func testFnIsForwardedAndUnknownCodesAreNot() throws {
        XCTAssertEqual(try flagsChanged(0x3F, .function), [KeyEvent(code: 0x3F, down: true)])
        XCTAssertEqual(try flagsChanged(0x3F, []), [KeyEvent(code: 0x3F, down: false)])
        XCTAssertEqual(try flagsChanged(0x00, .shift), [])
    }

    func testPasteDetection() {
        XCTAssertTrue(KeyEventMapping.isPaste(KeyEvent(code: 0x09, down: true, text: "v", command: true)))
        XCTAssertTrue(KeyEventMapping.isPaste(KeyEvent(code: 0x09, down: true, text: "\u{16}", control: true)))
        XCTAssertTrue(KeyEventMapping.isPaste(KeyEvent(code: 0x09, down: true, text: "V", shift: true, command: true)))
        XCTAssertFalse(KeyEventMapping.isPaste(KeyEvent(code: 0x09, down: true, text: "v")))
        XCTAssertFalse(KeyEventMapping.isPaste(KeyEvent(code: 0x09, down: false, command: true)))
        XCTAssertFalse(KeyEventMapping.isPaste(KeyEvent(code: 0x09, down: true, isRepeat: true, text: "v", command: true)))
        XCTAssertFalse(KeyEventMapping.isPaste(KeyEvent(code: 0x08, down: true, text: "c", command: true)))
    }

    func testDescriptionNeverShowsTheText() {
        let event = KeyEvent(code: 0x14, down: true, text: "£", option: true)
        XCTAssertEqual(event.description, "key 0x14 down ⌥")
        XCTAssertFalse(event.description.contains("£"))
    }
}

final class ShortcutPolicyTests: XCTestCase {
    private func mac(_ chars: String, _ flags: NSEvent.ModifierFlags) -> Bool {
        ShortcutPolicy.keepsOnMac(charactersIgnoringModifiers: chars, flags: flags)
    }

    func testCommandCombinationsGoToThePhone() {
        for c in ["c", "v", "x", "z", "a", "w", "h", "m", "t", "1", "k"] {
            XCTAssertFalse(mac(c, .command), "⌘\(c)")
        }
        XCTAssertFalse(mac("Z", [.command, .shift]))
        XCTAssertFalse(mac("c", .control))
        XCTAssertFalse(mac("q", []))
        XCTAssertFalse(mac("q", .control))
        XCTAssertFalse(mac("q", [.command, .option]))
    }

    func testControlCommandCombinationsAndCommandQStayOnTheMac() {
        XCTAssertTrue(mac("q", .command))
        XCTAssertTrue(mac("Q", [.command, .capsLock]))
        for c in ["k", "1", "2", "3", "4", "0", "9", "w", "m", "h", "f"] {
            XCTAssertTrue(mac(c, [.control, .command]), "⌃⌘\(c)")
        }
        XCTAssertTrue(mac("K", [.control, .command, .shift]))
        XCTAssertTrue(mac("r", [.control, .command, .option]))
    }

    func testWithRealEvents() throws {
        let q = try XCTUnwrap(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0, windowNumber: 0, context: nil,
                                               characters: "q", charactersIgnoringModifiers: "q", isARepeat: false, keyCode: 0x0C))
        XCTAssertTrue(ShortcutPolicy.keepsOnMac(q))
        let flags = try XCTUnwrap(NSEvent.keyEvent(with: .flagsChanged, location: .zero, modifierFlags: [.control, .command], timestamp: 0, windowNumber: 0,
                                                   context: nil, characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: 0x37))
        XCTAssertFalse(ShortcutPolicy.keepsOnMac(flags)) // modifier events always go to the phone
    }
}

final class KeyboardShapeTests: XCTestCase {
    func testCarbonKeyboardTypes() {
        // Gestalt.h: gestaltUSBAndyANSIKbd 204, gestaltUSBAndyISOKbd 205, gestaltUSBAndyJISKbd 206.
        XCTAssertEqual(KeyboardShape(keyboardType: 204), .ansi)
        XCTAssertEqual(KeyboardShape(keyboardType: 205), .iso)
        XCTAssertEqual(KeyboardShape(keyboardType: 206), .jis)
        _ = KeyboardShape(keyboardType: KeyboardShape.lastUsedKeyboardType) // whatever this Mac has
    }
}

final class ClipboardSyncTests: XCTestCase {
    final class FakePasteboard: PasteboardAccess {
        var changeCount = 10
        var text: String?
        var image: ClipImage?
        var writes = 0

        /// Another app (or the user) copies.
        func copy(_ text: String?) {
            changeCount += 1
            self.text = text
            image = nil
        }

        func copy(image: ClipImage) {
            changeCount += 1
            text = nil
            self.image = image
        }

        func write(_ text: String) -> Int {
            writes += 1
            copy(text)
            return changeCount
        }

        func write(image: ClipImage) -> Int {
            writes += 1
            copy(image: image)
            return changeCount
        }
    }

    func testImagesAreSentOnlyWhenEnabledAndNotEchoed() {
        let board = FakePasteboard()
        let sync = ClipboardSync(pasteboard: board)
        sync.begin()
        let shot = ClipImage(mime: "image/png", data: Data([1, 2, 3]))
        board.copy(image: shot)
        XCTAssertNil(sync.pollChange(images: false), "images off: an image change sends nothing")
        board.copy(image: shot)
        XCTAssertEqual(sync.pollChange(images: true), .image(shot))
        XCTAssertNil(sync.pollChange(images: true))
        board.copy(image: shot) // re-copied: the phone has it already
        XCTAssertNil(sync.pollChange(images: true))
        // From the phone: written, not echoed, and text still works afterwards.
        let photo = ClipImage(mime: "image/jpeg", data: Data([9, 9]))
        sync.received(image: photo, stripLocation: false)
        XCTAssertEqual(board.image, photo)
        XCTAssertNil(sync.pollChange(images: true), "our own write is not sent back")
        board.copy("text again")
        XCTAssertEqual(sync.pollChange(images: true), .text("text again"))
    }

    func testFirstPasteOfASessionSendsAnImageCopiedBeforeConnecting() {
        let board = FakePasteboard()
        let shot = ClipImage(mime: "image/png", data: Data([4, 5]))
        board.copy(image: shot)
        let sync = ClipboardSync(pasteboard: board)
        sync.begin()
        XCTAssertNil(sync.pollChange(images: true))
        XCTAssertEqual(sync.pollBeforePaste(images: true), .image(shot))
        XCTAssertNil(sync.pollBeforePaste(images: true), "once")
        sync.begin()
        XCTAssertNil(sync.pollBeforePaste(images: false), "images off: no text either, so nothing")
    }

    func testLocationIsStrippedLosslessly() throws {
        // An 8×8 JPEG with a GPS dictionary, as phone photos have.
        let ctx = CGContext(data: nil, width: 8, height: 8, bitsPerComponent: 8, bytesPerRow: 0,
                            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
        ctx.setFillColor(CGColor(red: 1, green: 0.5, blue: 0, alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: 8, height: 8))
        let out = NSMutableData()
        let dest = try XCTUnwrap(CGImageDestinationCreateWithData(out, "public.jpeg" as CFString, 1, nil))
        let gps: [CFString: Any] = [kCGImagePropertyGPSLatitude: 51.5, kCGImagePropertyGPSLatitudeRef: "N",
                                    kCGImagePropertyGPSLongitude: 0.12, kCGImagePropertyGPSLongitudeRef: "W"]
        CGImageDestinationAddImage(dest, ctx.makeImage()!, [kCGImagePropertyGPSDictionary: gps] as CFDictionary)
        XCTAssertTrue(CGImageDestinationFinalize(dest))
        let photo = ClipImage(mime: "image/jpeg", data: out as Data)
        func hasGPS(_ image: ClipImage) -> Bool {
            let src = CGImageSourceCreateWithData(image.data as CFData, nil)!
            let props = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any] ?? [:]
            return props[kCGImagePropertyGPSDictionary] != nil
        }
        XCTAssertTrue(hasGPS(photo))
        let clean = photo.strippingLocation()
        XCTAssertFalse(hasGPS(clean))
        XCTAssertEqual(clean.mime, "image/jpeg")
        XCTAssertNotNil(NSBitmapImageRep(data: clean.data), "still a valid image")
        XCTAssertEqual(clean.strippingLocation(), clean, "nothing to strip: unchanged")
    }

    func testMacChangesAreSentOnce() {
        let board = FakePasteboard()
        board.text = "before the session"
        let sync = ClipboardSync(pasteboard: board)
        sync.begin()
        XCTAssertNil(sync.poll(), "what was there at the start is not pushed by the poll")
        board.copy("hello")
        XCTAssertEqual(sync.poll(), "hello")
        XCTAssertNil(sync.poll())
        board.copy("")
        XCTAssertNil(sync.poll(), "empty text is not sent")
        board.copy(nil)
        XCTAssertNil(sync.poll(), "no text (an image) is not sent")
    }

    func testPhoneTextIsNotEchoed() {
        let board = FakePasteboard()
        let sync = ClipboardSync(pasteboard: board)
        sync.begin()
        sync.received("from the phone")
        XCTAssertEqual(board.text, "from the phone")
        XCTAssertEqual(board.writes, 1)
        XCTAssertNil(sync.poll(), "our own write is not sent back")
        XCTAssertNil(sync.pollBeforePaste(), "nor on ⌘V")
        // Something (a clipboard manager) re-copies the same text: the phone has it already.
        board.copy("from the phone")
        XCTAssertNil(sync.poll())
        board.copy("from the Mac")
        XCTAssertEqual(sync.poll(), "from the Mac")
        // Receiving what the pasteboard already shows doesn't touch it.
        sync.received("from the Mac")
        XCTAssertEqual(board.writes, 1)
        XCTAssertNil(sync.poll())
    }

    func testTextSentToThePhoneIsNotResentAfterItComesBack() {
        let board = FakePasteboard()
        let sync = ClipboardSync(pasteboard: board)
        sync.begin()
        board.copy("abc")
        XCTAssertEqual(sync.poll(), "abc")
        board.copy("abc") // same text copied again
        XCTAssertNil(sync.poll())
        board.copy("def")
        XCTAssertEqual(sync.poll(), "def")
        board.copy("abc") // a different text than the phone's: sent again
        XCTAssertEqual(sync.poll(), "abc")
    }

    func testFirstPasteOfASessionSendsWhatTheMacHas() {
        let board = FakePasteboard()
        board.text = "copied before connecting"
        let sync = ClipboardSync(pasteboard: board)
        sync.begin()
        XCTAssertNil(sync.poll())
        XCTAssertEqual(sync.pollBeforePaste(), "copied before connecting")
        XCTAssertNil(sync.pollBeforePaste(), "once")
        board.copy("new")
        XCTAssertEqual(sync.pollBeforePaste(), "new", "a change since the last poll goes first")
        // A new session starts over.
        sync.begin()
        XCTAssertEqual(sync.pollBeforePaste(), "new")
    }

    func testAChangeBeforeTheFirstPasteCountsAsTheExchange() {
        let board = FakePasteboard()
        board.text = "old"
        let sync = ClipboardSync(pasteboard: board)
        sync.begin()
        board.copy("fresh")
        XCTAssertEqual(sync.poll(), "fresh")
        XCTAssertNil(sync.pollBeforePaste())
    }
}
