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

    /// May block (the core locates adb): call off the main thread.
    static func make() throws -> StreamSource {
        if usesDevFiles {
            return FileStreamSource(files: devFiles)
        }
        #if PHONESTRA_CORE
        return try CoreStreamSource(stateDir: Log.defaultDirectory, bundleResourcesDir: bundleResourcesDir)
        #else
        throw StreamError.failed(message: "This build has no phone core (built with build-app.sh --dev). Set PHONESTRA_DEV_FILE=/path/to/recording.mp4 to play a recording instead.")
        #endif
    }
}
