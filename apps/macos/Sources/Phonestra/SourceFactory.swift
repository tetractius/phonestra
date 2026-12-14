import Foundation
import PhonestraKit

/// Picks the stream source: development files if given, else the phone through the core.
enum SourceFactory {
    /// `PHONESTRA_DEV_FILE=/a.mp4[:/b.mp4…]` and/or `-devFile /a.mp4` (repeatable).
    static let devFiles: [URL] = {
        var paths: [String] = []
        if let value = ProcessInfo.processInfo.environment["PHONESTRA_DEV_FILE"], !value.isEmpty {
            paths += value.split(separator: ":").map(String.init)
        }
        let args = CommandLine.arguments
        for (i, arg) in args.enumerated() where arg == "-devFile" && i + 1 < args.count {
            paths.append(args[i + 1])
        }
        return paths.map { URL(fileURLWithPath: ($0 as NSString).expandingTildeInPath) }
    }()

    static var usesDevFiles: Bool { !devFiles.isEmpty }

    #if PHONESTRA_CORE
    private static let coreLock = NSLock()
    nonisolated(unsafe) private static var coreSource: CoreStreamSource?
    #endif

    static var hasCore: Bool {
        #if PHONESTRA_CORE
        true
        #else
        false
        #endif
    }

    /// `Bundle.main.resourcePath` inside Phonestra.app; nil when run from `swift build` output
    /// (the core then finds its development resources itself).
    static var bundleResourcesDir: String? {
        Bundle.main.bundleURL.pathExtension == "app" ? Bundle.main.resourcePath : nil
    }

    static var description: String {
        usesDevFiles ? "file (\(devFiles.map(\.lastPathComponent).joined(separator: ", ")))" : (hasCore ? "core" : "none (built without the core)")
    }

    /// The core's device watcher (`adb track-devices`, D-022), calling `onChange` on its own thread
    /// with every phone list. Nil without the core, with recordings, or if adb can't be found.
    static func makeDeviceWatcher(onChange: @escaping @Sendable ([PhoneDevice]) -> Void,
                                  onFailure: @escaping @MainActor (Error) -> Void) -> AnyObject? {
        guard !usesDevFiles else { return nil }
        #if PHONESTRA_CORE
        return CoreDeviceWatcher.start(onChange: onChange, onFailure: onFailure)
        #else
        return nil
        #endif
    }

    /// Wi-Fi pairing through the core (Phase 4b); nil without it.
    static func makePairing() -> WirelessPairing? {
        guard !usesDevFiles else { return nil }
        #if PHONESTRA_CORE
        return (try? make()) as? WirelessPairing
        #else
        return nil
        #endif
    }

    /// Reaching a phone without its announcements (D-026), through the core; nil without it.
    static func makeReacher() -> WifiReaching? {
        guard !usesDevFiles else { return nil }
        #if PHONESTRA_CORE
        return (try? make()) as? WifiReaching
        #else
        return nil
        #endif
    }

    /// Stop a watcher from `makeDeviceWatcher` (its `adb track-devices` ends with it).
    static func stopDeviceWatcher(_ watcher: AnyObject?) {
        #if PHONESTRA_CORE
        (watcher as? CoreDeviceWatcher)?.stop()
        #endif
    }

    /// The phone scanner through the core (D-024); nil without it.
    static func makeScanner() -> WifiScanning? {
        guard !usesDevFiles else { return nil }
        #if PHONESTRA_CORE
        return (try? make()) as? WifiScanning
        #else
        return nil
        #endif
    }

    /// The pinned adb download (D-024); nil without the core or on systems with none pinned.
    static var adbOffer: AdbOffer? {
        #if PHONESTRA_CORE
        CoreAdbDownload.offer()
        #else
        nil
        #endif
    }

    /// Installs adb from a downloaded platform-tools zip into the app's state folder, where the
    /// next `make()` finds it. Blocks ~1 s.
    static func installAdb(zip: URL) throws -> String {
        #if PHONESTRA_CORE
        try CoreAdbDownload.install(zip: zip, stateDir: Log.defaultDirectory)
        #else
        throw StreamError.failed(message: "This build has no phone core.")
        #endif
    }

    /// May block (the core locates adb): call off the main thread.
    static func make() throws -> StreamSource {
        if usesDevFiles {
            return FileStreamSource(files: devFiles)
        }
        #if PHONESTRA_CORE
        // One core per app: the device watcher and the sessions share it.
        return try coreLock.withLock {
            if let coreSource { return coreSource }
            let made = try CoreStreamSource(stateDir: Log.defaultDirectory, bundleResourcesDir: bundleResourcesDir)
            coreSource = made
            return made
        }
        #else
        throw StreamError.failed(message: "This build has no phone core (built with build-app.sh --dev). Set PHONESTRA_DEV_FILE=/path/to/recording.mp4 to play a recording instead.")
        #endif
    }
}
