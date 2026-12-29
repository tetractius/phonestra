import AppKit
import PhonestraKit

/// The phone's desktop in a window whose content keeps the video's aspect ratio.
@MainActor
final class MainWindowController: NSWindowController, NSWindowDelegate {
    static let frameAutosaveName = "PhonestraMainWindow"
    /// Share of the screen's visible frame the default size fills.
    static let defaultScreenFraction: CGFloat = 0.85

    var onClose: (() -> Void)?
    /// The placeholder button's usual action (Connect / Cancel); a message can bring its own.
    var onPlaceholderButton: (() -> Void)?
    private var placeholderAction: (() -> Void)?
    /// "Switch to USB" over the video (Phase 4b).
    private let banner = BannerView()

    private let videoView: VideoView
    private let placeholder = PlaceholderView()
    /// The visual ⌥Tab switcher, over the video (D-022).
    private let switcher = SwitcherView()
    /// Receives the video view's keyboard and pointer events.
    var videoInput: VideoInputHandler? {
        get { videoView.input }
        set { videoView.input = newValue }
    }
    /// Pixel size the aspect lock follows: the video's once a config arrived, else the preset's.
    private(set) var videoPixels: CGSize
    private var videoSizeKnown = false
    private var deviceName: String?

    init(renderer: VideoRenderer, initialPixels: CGSize) {
        videoPixels = initialPixels
        videoView = VideoView(displayLayer: renderer.layer)
        videoView.videoSize = initialPixels
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: CGSize(width: 960, height: 600)),
                              styleMask: [.titled, .closable, .miniaturizable, .resizable],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.backgroundColor = .black
        // Windowed only (plan, "Display model"): the green button zooms instead of entering full screen.
        window.collectionBehavior.insert(.fullScreenNone)
        window.title = WindowTitle.make(deviceName: nil, width: nil, height: nil)

        let content = NSView(frame: window.contentLayoutRect)
        content.wantsLayer = true
        content.layer?.backgroundColor = NSColor.black.cgColor
        for view in [videoView as NSView, switcher, placeholder, banner] {
            view.frame = content.bounds
            view.autoresizingMask = [.width, .height]
            content.addSubview(view)
        }
        window.contentView = content
        super.init(window: window)
        window.delegate = self
        placeholder.onButton = { [weak self] in
            guard let self else { return }
            (placeholderAction ?? onPlaceholderButton)?()
        }

        applyAspectLock()
        if !window.setFrameUsingName(Self.frameAutosaveName) {
            setContentSize(defaultContentSize(), centered: true)
        } else {
            // The saved frame may be from another aspect (a preset, or the phone's screen).
            adaptToAspect(from: window.contentRect(forFrameRect: window.frame).size)
        }
        window.setFrameAutosaveName(Self.frameAutosaveName)
        showMessage(Self.connectHint)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    static let connectHint = "Connect your phone with USB and allow USB debugging."

    /// Tiles of the switcher clicked.
    var onSwitcherChoice: ((Int) -> Void)? {
        get { switcher.onChoose }
        set { switcher.onChoose = newValue }
    }

    /// Files dropped on the video (Phase 4: copied to the phone's Download folder).
    var onDropFiles: (([URL]) -> Void)? {
        get { videoView.onDropFiles }
        set { videoView.onDropFiles = newValue }
    }

    /// For the system-shortcut capture: the view that has the phone's keyboard.
    var keyboardView: VideoView { videoView }

    /// The phone's keyboard is here: streaming, window key, the video first responder.
    var hasPhoneKeyboard: Bool {
        guard let window, videoView.capturing else { return false }
        return window.isKeyWindow && window.firstResponder === videoView
    }

    // MARK: - States

    /// `action`: what the button does instead of the usual (e.g. "Continue over Wi-Fi").
    func showMessage(_ text: String, button: String = "Connect", action: (() -> Void)? = nil) {
        placeholderAction = action
        hideBanner()
        placeholder.show(.message(text, button: button))
        placeholder.isHidden = false
        window?.subtitle = ""
    }

    func showConnecting(_ text: String = "Connecting to the phone…", action: (() -> Void)? = nil) {
        placeholderAction = action
        placeholder.show(.progress(text, button: "Cancel"))
        placeholder.isHidden = false
    }

    func showDisconnecting(_ text: String = "Disconnecting…") {
        placeholderAction = nil
        hideBanner()
        placeholder.show(.progress(text, button: nil))
        placeholder.isHidden = false
    }

    func showVideo() {
        placeholder.isHidden = true
    }

    /// While streaming the video view takes the keyboard (first responder) and the pointer.
    func setCapturing(_ on: Bool) {
        videoView.capturing = on
        guard let window else { return }
        if on {
            window.makeFirstResponder(videoView)
        } else if window.firstResponder === videoView {
            window.makeFirstResponder(nil)
        }
    }

    /// Back to "no session": forget the device and the video size, lock to `idlePixels`.
    func reset(idlePixels: CGSize) {
        deviceName = nil
        videoSizeKnown = false
        setVideoPixels(idlePixels)
        updateTitle()
        window?.subtitle = ""
    }

    // MARK: - Session info

    func setDeviceName(_ name: String?) {
        deviceName = name
        updateTitle()
    }

    /// A config arrived. Aspect changes keep the content width and adjust the height.
    func setVideoSize(width: Int, height: Int) {
        videoSizeKnown = true
        setVideoPixels(CGSize(width: width, height: height))
        updateTitle()
    }

    /// While idle, the window follows the selected preset.
    func setIdlePixels(_ pixels: CGSize) {
        guard !videoSizeKnown else { return }
        setVideoPixels(pixels)
    }

    func setSubtitle(_ text: String) {
        if let notice, ProcessInfo.processInfo.systemUptime < notice.until { return }
        notice = nil
        window?.subtitle = text
    }

    /// A message in the subtitle for `seconds`, over the frame rate ("Copied 2 files…").
    func showNotice(_ text: String, seconds: TimeInterval = 4) {
        notice = (text, ProcessInfo.processInfo.systemUptime + seconds)
        window?.subtitle = text
    }

    private var notice: (text: String, until: TimeInterval)?

    private func setVideoPixels(_ pixels: CGSize) {
        let aspectChanged = !WindowGeometry.sameAspect(pixels, videoPixels)
        let old = videoPixels
        videoPixels = pixels
        videoView.videoSize = pixels
        applyAspectLock()
        if aspectChanged { adaptToAspect(from: old) }
    }

    private func updateTitle() {
        window?.title = WindowTitle.make(deviceName: deviceName,
                                         width: videoSizeKnown ? Int(videoPixels.width) : nil,
                                         height: videoSizeKnown ? Int(videoPixels.height) : nil)
    }

    // MARK: - Sizing

    @objc func fitToScreen(_ sender: Any?) {
        guard let window, !window.styleMask.contains(.fullScreen) else { return }
        let size = maxContentSize(fraction: 1)
        setContentSize(size, centered: true)
        Log.shared.info("fit to screen → content \(Int(size.width))×\(Int(size.height)) pt", tag: "ui")
    }

    /// 1:1 pixels: content = video pixels ÷ backing scale (1920×1200 → 960×600 pt on Retina).
    @objc func actualSize(_ sender: Any?) {
        guard let window, !window.styleMask.contains(.fullScreen) else { return }
        let scale = window.backingScaleFactor
        var size = WindowGeometry.actualSize(pixels: videoPixels, backingScale: scale)
        let limit = maxContentSize(fraction: 1)
        if size.width > limit.width || size.height > limit.height {
            Log.shared.info("actual size \(Int(size.width))×\(Int(size.height)) pt doesn't fit the screen; fitting instead", tag: "ui")
            size = limit
        }
        setContentSize(size, centered: false)
        let actual = window.contentRect(forFrameRect: window.frame).size
        Log.shared.info("actual size → content \(Int(actual.width))×\(Int(actual.height)) pt (video \(Int(videoPixels.width))×\(Int(videoPixels.height)) px, scale \(scale))", tag: "ui")
    }

    private func applyAspectLock() {
        guard let window else { return }
        window.contentAspectRatio = videoPixels
        let minWidth: CGFloat = 320
        window.contentMinSize = CGSize(width: minWidth, height: (minWidth * videoPixels.height / videoPixels.width).rounded())
    }

    /// Keep the width (the long side when the phone's screen rotates), fit the other side to the
    /// new aspect, or fit the screen if that's too large.
    private func adaptToAspect(from old: CGSize) {
        guard let window, !window.styleMask.contains(.fullScreen) else { return }
        let current = window.contentRect(forFrameRect: window.frame).size
        var size = WindowGeometry.adapting(current, from: old, to: videoPixels)
        let limit = maxContentSize(fraction: 1)
        if size.width > limit.width || size.height > limit.height {
            size = limit
        }
        setContentSize(size, centered: false)
    }

    private func defaultContentSize() -> CGSize {
        maxContentSize(fraction: Self.defaultScreenFraction)
    }

    /// Largest content size with the video's aspect that fits `fraction` of the visible frame.
    private func maxContentSize(fraction: CGFloat) -> CGSize {
        guard let window, let screen = window.screen ?? NSScreen.main else { return CGSize(width: 960, height: 600) }
        return WindowGeometry.fitContent(aspect: videoPixels, visibleFrame: screen.visibleFrame.size,
                                         chrome: chromeSize(window), fraction: fraction)
    }

    /// Frame size minus content size: the title bar.
    private func chromeSize(_ window: NSWindow) -> CGSize {
        let probe = NSRect(x: 0, y: 0, width: 1000, height: 1000)
        let frame = window.frameRect(forContentRect: probe)
        return CGSize(width: frame.width - probe.width, height: frame.height - probe.height)
    }

    private func setContentSize(_ size: CGSize, centered: Bool) {
        guard let window else { return }
        let frameSize = window.frameRect(forContentRect: NSRect(origin: .zero, size: size)).size
        var frame: NSRect
        if centered, let screen = window.screen ?? NSScreen.main {
            frame = WindowGeometry.centered(frameSize, in: screen.visibleFrame)
        } else {
            frame = WindowGeometry.anchoredTopLeft(window.frame, size: frameSize)
            if let screen = window.screen ?? NSScreen.main {
                frame = window.constrainFrameRect(frame, to: screen)
            }
        }
        window.setFrame(frame, display: true, animate: false)
    }

    // MARK: - NSWindowDelegate

    func windowWillClose(_ notification: Notification) {
        onClose?()
    }

    /// ⌘Tab away, a sheet, another window: the phone must not keep keys or buttons held.
    func windowDidResignKey(_ notification: Notification) {
        videoView.releaseAll()
    }
}

extension MainWindowController: SwitcherPresenting {
    func showSwitcher(_ windows: [PhoneWindow], selected: Int) {
        Log.shared.info("switcher: showing \(windows.count) windows (\(windows.filter { !$0.icon.isEmpty }.count) with icons), selected \(selected)", tag: "ui")
        switcher.show(windows, selected: selected)
    }

    func selectInSwitcher(_ index: Int) {
        Log.shared.info("switcher: selected \(index)", tag: "ui")
        switcher.select(index)
    }

    func hideSwitcher() {
        switcher.hide()
    }

    /// A one-line offer over the top of the video ("The phone is plugged in. [Switch to USB]").
    func showBanner(_ text: String, button: String, action: @escaping () -> Void) {
        banner.show(text, button: button, action: action)
    }

    func hideBanner() {
        banner.hide()
    }

    /// Dev: over the placeholder (normally the switcher sits under it, only shown while streaming).
    func showSwitcherDemo(_ windows: [PhoneWindow], selected: Int) {
        switcher.removeFromSuperview()
        window?.contentView?.addSubview(switcher)
        switcher.frame = window?.contentView?.bounds ?? .zero
        switcher.show(windows, selected: selected)
    }

    func hideSwitcherDemo() {
        switcher.hide()
    }
}
