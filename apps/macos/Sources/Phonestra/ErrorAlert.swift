import AppKit
import PhonestraKit

/// Errors from the core as alerts: the core's message plus advice for its variant.
@MainActor
enum ErrorAlert {
    static let adbInstallCommand = "brew install --cask android-platform-tools"

    /// `retry`: offered as "Try Again" where trying again makes sense.
    static func present(_ error: Error, title: String?, window: NSWindow?, retry: (() -> Void)?) {
        let streamError = error as? StreamError ?? .failed(message: String(describing: error))
        let alert = NSAlert()
        alert.alertStyle = .warning
        var actions: [() -> Void] = []
        func button(_ title: String, _ action: @escaping () -> Void = {}) {
            alert.addButton(withTitle: title)
            actions.append(action)
        }

        switch streamError {
        case .adbNotFound(let message):
            alert.messageText = title ?? "adb is not installed"
            alert.informativeText = "\(message)\n\nPhonestra talks to the phone through Android's adb. The Phonestra window offers to download it from Google, or install it with Homebrew:\n\n\(adbInstallCommand)\n\nthen connect again."
            button("OK")
            button("Copy Command") {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(adbInstallCommand, forType: .string)
            }
        case .deviceUnauthorized(let message):
            alert.messageText = title ?? "Allow USB debugging on the phone"
            alert.informativeText = "\(message)\n\nUnlock the phone and tap Allow on the “Allow USB debugging?” prompt, then try again."
            if let retry { button("Try Again", retry) }
            button(retry == nil ? "OK" : "Cancel")
        case .deviceNotFound(let message):
            alert.messageText = title ?? "No phone found"
            alert.informativeText = "\(message)\n\nConnect your phone with a USB cable and make sure USB debugging is on (Settings › Developer options)."
            if let retry { button("Try Again", retry) }
            button(retry == nil ? "OK" : "Cancel")
        case .failed(let message):
            alert.messageText = title ?? "Phonestra couldn't connect"
            alert.informativeText = message
            button("OK")
            if let retry { button("Try Again", retry) }
        }

        let handle: (NSApplication.ModalResponse) -> Void = { response in
            let index = response.rawValue - NSApplication.ModalResponse.alertFirstButtonReturn.rawValue
            if actions.indices.contains(index) { actions[index]() }
        }
        if let window, window.isVisible, window.attachedSheet == nil {
            alert.beginSheetModal(for: window, completionHandler: handle)
        } else {
            handle(alert.runModal())
        }
    }
}
