import AppKit
import AVFoundation
import PhonestraKit

/// Where VideoView sends the phone's input (InputForwarder). Positions are normalised to the
/// video picture (0..1, origin top-left).
@MainActor
protocol VideoInputHandler: AnyObject {
    /// `keyboardType`: the Carbon keyboard type the event came from (0 = unknown).
    func inputKey(_ event: KeyEvent, keyboardType: Int)
    func inputMouseMove(_ position: CGPoint)
    func inputMouseButton(_ button: MouseButton, down: Bool, at position: CGPoint)
    func inputScroll(at position: CGPoint, dx: Double, dy: Double)
    /// Release every held key and button (focus lost).
    func inputRelease()
}

/// Hosts the renderer's `AVSampleBufferDisplayLayer` as the view's own backing layer, so AppKit
/// sizes it with the view (no sublayer frame bookkeeping, no implicit resize animations).
///
/// While a session streams (`capturing`) it is the window's first responder and turns keyboard,
/// mouse and trackpad events into the phone's input (D-020):
/// - every key goes to the phone, ⌘-combinations included (`performKeyEquivalent` runs before the
///   menu), except the Mac's own: ⌃⌘ combinations and ⌘Q (`ShortcutPolicy`);
/// - no `interpretKeyEvents`: raw key codes and the input source's characters, no system beep;
/// - pointer positions are mapped into the picture's rect (letterboxing can't skew them); hover
///   outside the picture is ignored, drags and releases are clamped to its edge.
final class VideoView: NSView {
    private let displayLayer: AVSampleBufferDisplayLayer
    weak var input: VideoInputHandler?

    /// Pixel size of the picture the layer shows (the aspect-fit rect is computed from it).
    var videoSize = CGSize(width: 1920, height: 1200)

    /// True while a session streams. Turning it off forgets held keys and buttons (the session
    /// that knew about them is gone).
    var capturing = false {
        didSet {
            guard capturing != oldValue else { return }
            heldButtons.removeAll()
            pressedKeys.removeAll()
        }
    }

    private var heldButtons: Set<MouseButton> = []
    /// Key codes sent down and not yet up: only those get a key-up (a key-down the Mac kept, or
    /// one pressed before capturing began, must not send a stray up).
    private var pressedKeys: Set<UInt16> = []
    private var trackingArea: NSTrackingArea?
    private var keyUpMonitor: Any?

    private var keyDownMonitor: Any?

    /// Files dropped on the picture while streaming (Phase 4, D-022).
    var onDropFiles: (([URL]) -> Void)?

    init(displayLayer: AVSampleBufferDisplayLayer) {
        self.displayLayer = displayLayer
        super.init(frame: NSRect(x: 0, y: 0, width: 960, height: 600))
        wantsLayer = true
        layerContentsRedrawPolicy = .never
        registerForDraggedTypes([.fileURL])
        // AppKit never calls keyUp: while ⌘ is held (NSApplication swallows it), so a ⌘C would
        // leave C held on the phone and Android would auto-repeat it. A local monitor sees those
        // key-ups before AppKit drops them.
        keyUpMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyUp) { [weak self] event in
            MainActor.assumeIsolated {
                if let self, event.window === self.window, event.modifierFlags.contains(.command) {
                    self.forwardKeyUp(event)
                }
            }
            return event
        }
        // AppKit consumes ⌃Tab (and ⌃⇧Tab) for keyboard focus navigation before the view sees
        // it, so ⌃⌥Tab (DeX's desktop overview, D-020) never reached keyDown. Take those here,
        // while the view has the keyboard.
        keyDownMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            let taken = MainActor.assumeIsolated { () -> Bool in
                guard let self, self.capturing, event.window === self.window, self.window?.firstResponder === self,
                      event.keyCode == 0x30, event.modifierFlags.contains(.control),
                      !event.modifierFlags.contains(.command) else { return false }
                self.forwardKeyDown(event)
                return true
            }
            return taken ? nil : event
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    deinit {
        if let keyUpMonitor { NSEvent.removeMonitor(keyUpMonitor) }
        if let keyDownMonitor { NSEvent.removeMonitor(keyDownMonitor) }
    }

    override func makeBackingLayer() -> CALayer { displayLayer }
    override var wantsUpdateLayer: Bool { true }
    override var isOpaque: Bool { true }

    // MARK: - Focus

    override var acceptsFirstResponder: Bool { capturing }
    /// The click that activates the window also reaches the phone.
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    /// The window lost key status: tell the phone to let go of everything.
    func releaseAll() {
        heldButtons.removeAll()
        pressedKeys.removeAll()
        if capturing { input?.inputRelease() }
    }

    // MARK: - Keyboard

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard capturing, event.type == .keyDown, window?.firstResponder === self else {
            return super.performKeyEquivalent(with: event)
        }
        if ShortcutPolicy.keepsOnMac(event) { return false } // the menu's (or nobody's)
        forwardKeyDown(event)
        return true
    }

    override func keyDown(with event: NSEvent) {
        guard capturing else { return super.keyDown(with: event) }
        // A ⌃⌘ combination no menu item took: dropped (the phone's Ctrl is already held by the
        // modifier events; nothing else to send).
        if ShortcutPolicy.keepsOnMac(event) { return }
        forwardKeyDown(event)
    }

    override func keyUp(with event: NSEvent) {
        guard capturing else { return super.keyUp(with: event) }
        forwardKeyUp(event)
    }

    override func flagsChanged(with event: NSEvent) {
        guard capturing else { return super.flagsChanged(with: event) }
        let keyboardType = KeyboardShape.keyboardType(of: event)
        for key in KeyEventMapping.modifierEvents(from: event) {
            input?.inputKey(key, keyboardType: keyboardType)
        }
    }

    /// A key the system-shortcut capture took from macOS (⌘Tab, ⌘Space, ⌃ arrows; D-022).
    func handleCapturedKey(_ event: NSEvent) {
        guard capturing else { return }
        switch event.type {
        case .keyDown: forwardKeyDown(event)
        case .keyUp: forwardKeyUp(event)
        default: break
        }
    }

    private func forwardKeyDown(_ event: NSEvent) {
        guard let key = KeyEventMapping.keyEvent(from: event) else { return }
        pressedKeys.insert(key.code)
        input?.inputKey(key, keyboardType: KeyboardShape.keyboardType(of: event))
    }

    private func forwardKeyUp(_ event: NSEvent) {
        guard capturing, pressedKeys.remove(event.keyCode) != nil, let key = KeyEventMapping.keyEvent(from: event) else { return }
        input?.inputKey(key, keyboardType: KeyboardShape.keyboardType(of: event))
    }

    // MARK: - Drag and drop (files → the phone's Download folder)

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        draggingUpdated(sender)
    }

    override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation {
        guard capturing, onDropFiles != nil, !fileURLs(sender).isEmpty else { return [] }
        setDropHighlight(true)
        return .copy
    }

    override func draggingExited(_ sender: NSDraggingInfo?) {
        setDropHighlight(false)
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        setDropHighlight(false)
        let urls = fileURLs(sender)
        guard capturing, !urls.isEmpty, let onDropFiles else { return false }
        onDropFiles(urls)
        return true
    }

    private func fileURLs(_ info: NSDraggingInfo) -> [URL] {
        info.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
    }

    private func setDropHighlight(_ on: Bool) {
        layer?.borderColor = NSColor.controlAccentColor.cgColor
        layer?.borderWidth = on ? 4 : 0
    }

    // MARK: - Pointer

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea { removeTrackingArea(trackingArea) }
        // activeAlways: hovering an inactive window still moves the phone's pointer, so the
        // first click lands where the pointer is shown.
        let area = NSTrackingArea(rect: .zero, options: [.mouseMoved, .activeAlways, .inVisibleRect], owner: self, userInfo: nil)
        addTrackingArea(area)
        trackingArea = area
    }

    override func mouseMoved(with event: NSEvent) {
        guard capturing, let position = position(of: event, clamp: false) else { return }
        input?.inputMouseMove(position)
    }

    override func mouseDown(with event: NSEvent) { press(.left, event) }
    override func mouseDragged(with event: NSEvent) { drag(event) }
    override func mouseUp(with event: NSEvent) { release(.left, event) }
    override func rightMouseDown(with event: NSEvent) { press(.right, event) }
    override func rightMouseDragged(with event: NSEvent) { drag(event) }
    override func rightMouseUp(with event: NSEvent) { release(.right, event) }
    override func otherMouseDown(with event: NSEvent) { press(MouseButton(buttonNumber: event.buttonNumber), event) }
    override func otherMouseDragged(with event: NSEvent) { drag(event) }
    override func otherMouseUp(with event: NSEvent) { release(MouseButton(buttonNumber: event.buttonNumber), event) }

    override func scrollWheel(with event: NSEvent) {
        guard capturing else { return super.scrollWheel(with: event) }
        // Momentum events too: the phone coasts as the Mac would.
        let notches = ScrollMapping.notches(from: event, scale: Settings.scrollScale)
        scroll(locationInWindow: event.locationInWindow, dx: notches.dx, dy: notches.dy)
    }

    /// Also the dev actions' entry point (synthetic scroll events can't target a window).
    func scroll(locationInWindow: CGPoint, dx: Double, dy: Double) {
        guard capturing, dx != 0 || dy != 0,
              let position = position(ofWindowPoint: locationInWindow, clamp: false) else { return }
        input?.inputScroll(at: position, dx: dx, dy: dy)
    }

    private func press(_ button: MouseButton?, _ event: NSEvent) {
        guard capturing, let button, let position = position(of: event, clamp: false) else { return }
        if window?.firstResponder !== self { window?.makeFirstResponder(self) }
        heldButtons.insert(button)
        input?.inputMouseButton(button, down: true, at: position)
    }

    private func drag(_ event: NSEvent) {
        guard capturing, !heldButtons.isEmpty, let position = position(of: event, clamp: true) else { return }
        input?.inputMouseMove(position)
    }

    /// Released outside the window (AppKit still delivers it here): at the nearest edge.
    private func release(_ button: MouseButton?, _ event: NSEvent) {
        guard capturing, let button, heldButtons.remove(button) != nil,
              let position = position(of: event, clamp: true) else { return }
        input?.inputMouseButton(button, down: false, at: position)
    }

    private func position(of event: NSEvent, clamp: Bool) -> CGPoint? {
        position(ofWindowPoint: event.locationInWindow, clamp: clamp)
    }

    private func position(ofWindowPoint point: CGPoint, clamp: Bool) -> CGPoint? {
        let local = convert(point, from: nil)
        return PointerMapping.normalized(local, in: PointerMapping.videoRect(videoSize: videoSize, in: bounds), clamp: clamp)
    }
}
