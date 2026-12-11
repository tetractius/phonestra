import AppKit
import PhonestraKit

/// Scripted menu actions for headless testing, e.g.
/// `PHONESTRA_DEV_ACTIONS="4:actualSize,7:sizeChange,10:preset3,14:fitToScreen,18:quit"`
/// (seconds after launch : action). Runs the same methods the menu items call.
@MainActor
enum DevActions {
    static func scheduleIfRequested(for app: AppDelegate) {
        guard let spec = ProcessInfo.processInfo.environment["PHONESTRA_DEV_ACTIONS"], !spec.isEmpty else { return }
        for entry in spec.split(separator: ",") {
            let parts = entry.split(separator: ":", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
            guard parts.count == 2, let delay = Double(parts[0]) else {
                Log.shared.warn("dev action \"\(entry)\" isn't seconds:action", tag: "dev")
                continue
            }
            let action = parts[1]
            scheduleOnMain(after: delay) { _ in
                Log.shared.info("action: \(action)", tag: "dev")
                perform(action, app: app)
            }
        }
    }

    private static func perform(_ action: String, app: AppDelegate) {
        switch action {
        case "actualSize": app.actualSize(nil)
        case "fitToScreen": app.fitToScreen(nil)
        case "sizeChange": app.simulateSizeChange(nil)
        case "corrupt": app.corruptFrames(nil)
        case "connect": app.connect(nil)
        case "disconnect": app.disconnect(nil)
        case "close": NSApp.windows.first { $0.isVisible }?.performClose(nil)
        case "quit": NSApp.terminate(nil)
        case let preset where preset.hasPrefix("preset"):
            if let n = Int(preset.dropFirst("preset".count)) { app.selectPreset(index: n - 1) }
        default:
            Log.shared.warn("unknown dev action \(action)", tag: "dev")
        }
    }
}
