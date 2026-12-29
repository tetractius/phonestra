import AppKit
import PhonestraKit

/// Between the video view and the stream source while a session streams (D-020): keyboard,
/// pointer and scroll events, the keyboard configuration, and the text clipboard in both
/// directions. Main thread. Sources never block on these calls (the core source queues them).
@MainActor
final class InputForwarder: VideoInputHandler {
    /// Set while streaming; input arriving at other times is dropped.
    private var source: StreamSource?
    private var clipboardSyncOn = false
    private var imagesOn = false
    private let clipboard = ClipboardSync(pasteboard: NSPasteboard.general)
    private var clipboardTimer: Timer?
    static let clipboardPollInterval: TimeInterval = 0.25

    /// Carbon keyboard type the shape was derived from; re-derived when key events come from
    /// another keyboard (e.g. an external ANSI keyboard next to the built-in ISO one).
    private var keyboardType: Int
    private(set) var keyboardConfig: KeyboardConfig

    /// The visual ⌥Tab switcher (D-022) and where it is drawn.
    private let switcher = AppSwitcher()
    /// Off on the phone's own screen (D-027): ⌥Tab then reaches the phone as Alt+Tab.
    var switcherEnabled = true
    weak var switcherUI: SwitcherPresenting?

    /// Events handed to the source since the last activity log.
    private var counts: [String: Int] = [:]

    init() {
        keyboardType = KeyboardShape.lastUsedKeyboardType
        keyboardConfig = KeyboardConfig(shape: KeyboardShape(keyboardType: keyboardType), phoneLayout: Settings.phoneLayout)
    }

    // MARK: - Session

    /// Options for a new session, with the keyboard shape re-read.
    func sessionOptions() -> InputOptions {
        updateKeyboardType(KeyboardShape.lastUsedKeyboardType, apply: false)
        keyboardConfig.phoneLayout = Settings.phoneLayout
        return InputOptions(keyboard: keyboardConfig, clipboardSync: true, imageClipboard: Settings.imageClipboard,
                            screenOff: Settings.turnScreenOff)
    }

    /// The session streams: start forwarding (and polling the pasteboard).
    func attach(_ source: StreamSource, options: InputOptions) {
        detach()
        self.source = source
        counts = [:]
        Log.shared.info("\(keyboardConfig)\(options.clipboardSync ? ", clipboard sync on" : "")", tag: "input")
        // The layout was changed in the menu while connecting.
        if options.keyboard != keyboardConfig { applyKeyboardConfig() }
        clipboardSyncOn = options.clipboardSync
        imagesOn = options.imageClipboard
        guard clipboardSyncOn else { return }
        clipboard.begin()
        clipboardTimer = scheduleOnMain(after: Self.clipboardPollInterval, repeats: true) { [weak self] _ in
            self?.pollClipboard()
        }
    }

    func detach() {
        perform(switcher.cancel())
        clipboardTimer?.invalidate()
        clipboardTimer = nil
        clipboardSyncOn = false
        source = nil
    }

    /// Keyboard ▸ Phone Layout: applies to a running session at once.
    func setPhoneLayout(_ layout: PhoneLayout) {
        guard keyboardConfig.phoneLayout != layout else { return }
        keyboardConfig.phoneLayout = layout
        applyKeyboardConfig()
    }

    /// The phone's clipboard now holds an image.
    func receivedClipboardImage(_ image: ClipImage) {
        guard source != nil, clipboardSyncOn, imagesOn else { return }
        clipboard.received(image: image, stripLocation: Settings.stripImageLocation)
        Log.shared.info("clipboard ← phone (\(image.mime), \(image.data.count) bytes\(Settings.stripImageLocation ? ", location removed if present" : ""))", tag: "input")
    }

    /// Clipboard ▸ Share Images changed while connected.
    func setImagesEnabled(_ on: Bool) {
        imagesOn = on && clipboardSyncOn
    }

    /// The phone's clipboard changed.
    func receivedClipboard(_ text: String) {
        guard source != nil, clipboardSyncOn else { return }
        clipboard.received(text)
        Log.shared.info("clipboard ← phone (\(text.count) characters)", tag: "input")
    }

    /// One "input: N events/s" line per stats interval while events flow (`seconds`: interval).
    func logActivity(seconds: Double) {
        let total = counts.values.reduce(0, +)
        guard total > 0, seconds > 0 else { return }
        let detail = counts.sorted { $0.key < $1.key }.map { "\($0.key) \($0.value)" }.joined(separator: ", ")
        Log.shared.info(String(format: "%.1f events/s (%@)", Double(total) / seconds, detail), tag: "input")
        counts = [:]
    }

    // MARK: - VideoInputHandler

    func inputKey(_ event: KeyEvent, keyboardType: Int) {
        guard let source else { return }
        updateKeyboardType(keyboardType, apply: true)
        let (verdict, effects) = switcherEnabled ? switcher.handle(event) : (.forward, [])
        perform(effects)
        guard verdict == .forward else { return }
        if clipboardSyncOn, KeyEventMapping.isPaste(event) {
            // Before the key, on the same ordered queue: text goes in order with the key on the
            // control socket; an image blocks the queue until the phone has it (D-021).
            if let change = clipboard.pollBeforePaste(images: imagesOn) {
                send(change, to: source, reason: "before paste")
            }
        }
        count("key")
        source.key(event)
    }

    func inputMouseMove(_ position: CGPoint) {
        guard let source else { return }
        count("move")
        source.mouseMove(x: Float(position.x), y: Float(position.y))
    }

    func inputMouseButton(_ button: MouseButton, down: Bool, at position: CGPoint) {
        guard let source else { return }
        count("button")
        source.mouseButton(button, down: down, x: Float(position.x), y: Float(position.y))
    }

    func inputScroll(at position: CGPoint, dx: Double, dy: Double) {
        guard let source else { return }
        count("scroll")
        source.scroll(x: Float(position.x), y: Float(position.y), dx: Float(dx), dy: Float(dy))
    }

    func inputRelease() {
        perform(switcher.cancel())
        guard let source else { return }
        count("release")
        source.releaseInput()
    }

    // MARK: - Switcher

    /// A tile of the switcher was clicked.
    func chooseWindow(at index: Int) {
        perform(switcher.choose(index))
    }

    private func perform(_ effects: [AppSwitcher.Effect]) {
        for effect in effects {
            switch effect {
            case .fetchWindows(let generation):
                guard let source else { continue }
                let started = ProcessInfo.processInfo.systemUptime
                DispatchQueue.global(qos: .userInteractive).async { [weak self] in
                    let result = Result { try source.windows() }
                    onMainRunLoop {
                        guard let self, self.source === source else { return }
                        let ms = Int((ProcessInfo.processInfo.systemUptime - started) * 1000)
                        switch result {
                        case .success(let list):
                            Log.shared.debug("switcher: \(list.count) windows in \(ms) ms", tag: "input")
                            self.perform(self.switcher.loaded(list, generation: generation))
                        case .failure(let error):
                            Log.shared.warn("switcher: listing windows failed after \(ms) ms: \(error)", tag: "input")
                            self.perform(self.switcher.loaded([], generation: generation))
                        }
                    }
                }
            case .show(let windows, let selected):
                switcherUI?.showSwitcher(windows, selected: selected)
            case .select(let index):
                switcherUI?.selectInSwitcher(index)
            case .hide:
                switcherUI?.hideSwitcher()
            case .activate(let window):
                Log.shared.info("switcher: \(window.label) to the front", tag: "input")
                source?.activateWindow(window)
            case .cancelCommandTap:
                source?.cancelCommandTap()
            }
        }
    }

    // MARK: - Private

    private func count(_ kind: String) {
        counts[kind, default: 0] += 1
    }

    private func pollClipboard() {
        guard let source, clipboardSyncOn, let change = clipboard.pollChange(images: imagesOn) else { return }
        send(change, to: source, reason: "pasteboard changed")
    }

    private func send(_ change: ClipContent, to source: StreamSource, reason: String) {
        switch change {
        case .text(let text):
            sendClipboard(text, to: source, reason: reason)
        case .image(let image):
            count("clipboard")
            Log.shared.info("clipboard → phone (\(image.mime), \(image.data.count) bytes, \(reason))", tag: "input")
            source.setClipboardImage(image)
        }
    }

    private func sendClipboard(_ text: String, to source: StreamSource, reason: String) {
        count("clipboard")
        Log.shared.info("clipboard → phone (\(text.count) characters, \(reason))", tag: "input")
        source.setClipboard(text)
    }

    private func updateKeyboardType(_ type: Int, apply: Bool) {
        guard type != 0, type != keyboardType else { return }
        keyboardType = type
        let shape = KeyboardShape(keyboardType: type)
        guard shape != keyboardConfig.shape else { return }
        Log.shared.info("keyboard type \(type): \(shape.rawValue.uppercased())", tag: "input")
        keyboardConfig.shape = shape
        if apply { applyKeyboardConfig() }
    }

    private func applyKeyboardConfig() {
        Log.shared.info("keyboard: \(keyboardConfig)", tag: "input")
        source?.setKeyboardConfig(keyboardConfig)
    }
}
