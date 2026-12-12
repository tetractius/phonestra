import AppKit

/// What ClipboardSync needs of a pasteboard (NSPasteboard.general in the app, a fake in tests).
public protocol PasteboardAccess: AnyObject {
    var changeCount: Int { get }
    var text: String? { get }
    /// Replaces the contents with `text`; returns the resulting change count.
    func write(_ text: String) -> Int
}

extension NSPasteboard: PasteboardAccess {
    public var text: String? { string(forType: .string) }

    public func write(_ text: String) -> Int {
        clearContents()
        setString(text, forType: .string)
        return changeCount
    }
}

/// The Mac side of the text clipboard sync (D-020). Main thread; the caller owns the 250 ms poll
/// timer and sends what `poll()` returns with `setClipboard`.
///
/// - Mac → phone: a new `changeCount` with text the phone doesn't already have.
/// - Phone → Mac: `received(_:)` writes the pasteboard and remembers the change count it made,
///   so the next poll doesn't echo the phone's own text back.
/// - Before a ⌘V, `pollBeforePaste()`: also sends the pasteboard once per session if nothing has
///   been exchanged yet, so text copied on the Mac *before* connecting pastes on the phone.
public final class ClipboardSync {
    private let pasteboard: PasteboardAccess
    private var lastSeenChangeCount: Int
    /// What the phone's clipboard is known to hold (sent to it or received from it).
    private var phoneText: String?
    /// Nothing exchanged yet this session.
    private var untouched = true

    public init(pasteboard: PasteboardAccess) {
        self.pasteboard = pasteboard
        lastSeenChangeCount = pasteboard.changeCount
    }

    /// A session started: what's on the pasteboard now counts as seen.
    public func begin() {
        lastSeenChangeCount = pasteboard.changeCount
        phoneText = nil
        untouched = true
    }

    /// Text to send to the phone, if the pasteboard changed since the last look.
    public func poll() -> String? {
        let count = pasteboard.changeCount
        guard count != lastSeenChangeCount else { return nil }
        lastSeenChangeCount = count
        untouched = false
        return take(pasteboard.text)
    }

    /// `poll()`, plus the first ⌘V of a session sends whatever the Mac has.
    public func pollBeforePaste() -> String? {
        if let text = poll() { return text }
        guard untouched else { return nil }
        untouched = false
        return take(pasteboard.text)
    }

    /// The phone's clipboard changed: put it on the Mac pasteboard (no echo).
    public func received(_ text: String) {
        untouched = false
        phoneText = text
        guard pasteboard.text != text else { return } // don't bump changeCount for nothing
        lastSeenChangeCount = pasteboard.write(text)
    }

    private func take(_ text: String?) -> String? {
        guard let text, !text.isEmpty, text != phoneText else { return nil }
        phoneText = text
        return text
    }
}
