import AppKit

// No nib, no storyboard: the delegate builds the menu and the window.
MainActor.assumeIsolated {
    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    app.setActivationPolicy(.regular) // also when run as a bare executable during development
    app.run()
}
