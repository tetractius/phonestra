import Foundation

/// The app's log: `~/Library/Application Support/Phonestra/phonestra.log` (also the core's
/// state folder), appended, rotated to `phonestra.log.1` at ~5 MB. Lines are also echoed to
/// stderr for terminal runs. Thread-safe; writes happen on a private serial queue.
public final class Log: @unchecked Sendable {
    public enum Level: String, Sendable {
        case debug, info, warn, error

        /// Maps the core's level words ("debug", "info", "warn", "error"); unknown words → info.
        public init(word: String) { self = Level(rawValue: word.lowercased()) ?? (word.lowercased() == "warning" ? .warn : .info) }
    }

    public static let shared = Log()

    public static var defaultDirectory: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Phonestra", isDirectory: true)
    }

    private let queue = DispatchQueue(label: "io.filtri.phonestra.log")
    private var handle: FileHandle?
    private var fileURL: URL?
    private var size: UInt64 = 0
    private var maxBytes: UInt64 = 5_000_000
    private var echo = true
    private let timestamp: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        f.timeZone = .current
        return f
    }()

    public init() {}

    /// Opens (creating the folder) the log file. Before this, lines only go to stderr.
    public func open(directory: URL = Log.defaultDirectory, fileName: String = "phonestra.log", maxBytes: UInt64 = 5_000_000, echoToStderr: Bool = true) {
        queue.sync {
            closeLocked()
            self.maxBytes = maxBytes
            self.echo = echoToStderr
            let url = directory.appendingPathComponent(fileName)
            do {
                try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
                if !FileManager.default.fileExists(atPath: url.path) {
                    FileManager.default.createFile(atPath: url.path, contents: nil)
                }
                let handle = try FileHandle(forWritingTo: url)
                Self.closeOnExec(handle)
                size = try handle.seekToEnd()
                self.handle = handle
                fileURL = url
            } catch {
                FileHandle.standardError.write(Data("phonestra: can't open log \(url.path): \(error)\n".utf8))
            }
        }
    }

    public func log(_ level: Level, _ tag: String, _ message: String) {
        let date = Date()
        queue.async { [self] in
            let line = "\(timestamp.string(from: date)) [\(level.rawValue)] \(tag): \(message)\n"
            let data = Data(line.utf8)
            if echo { FileHandle.standardError.write(data) }
            write(data)
        }
    }

    public func debug(_ message: String, tag: String = "app") { log(.debug, tag, message) }
    public func info(_ message: String, tag: String = "app") { log(.info, tag, message) }
    public func warn(_ message: String, tag: String = "app") { log(.warn, tag, message) }
    public func error(_ message: String, tag: String = "app") { log(.error, tag, message) }

    /// Waits until every line logged so far is written (call before exiting).
    public func flush() {
        queue.sync { try? handle?.synchronize() }
    }

    public var path: String? { queue.sync { fileURL?.path } }

    private func write(_ data: Data) {
        guard handle != nil, let fileURL else { return }
        if size > 0, size + UInt64(data.count) > maxBytes {
            rotate(fileURL)
        }
        do {
            try handle?.write(contentsOf: data)
            size += UInt64(data.count)
        } catch {
            FileHandle.standardError.write(Data("phonestra: log write failed: \(error)\n".utf8))
        }
    }

    /// phonestra.log → phonestra.log.1 (replacing it), then a fresh phonestra.log.
    private func rotate(_ url: URL) {
        closeLocked()
        let old = url.appendingPathExtension("1")
        let fm = FileManager.default
        try? fm.removeItem(at: old)
        try? fm.moveItem(at: url, to: old)
        fm.createFile(atPath: url.path, contents: nil)
        handle = try? FileHandle(forWritingTo: url)
        if let handle { Self.closeOnExec(handle) }
        fileURL = url
        size = 0
    }

    /// Programs the app starts (adb, through the core) don't get the log file: FileHandle opens
    /// it inheritable, and 0.7.0's leftover adb processes each held it open (FINDINGS §18).
    private static func closeOnExec(_ handle: FileHandle) {
        let fd = handle.fileDescriptor
        _ = fcntl(fd, F_SETFD, fcntl(fd, F_GETFD) | FD_CLOEXEC)
    }

    private func closeLocked() {
        try? handle?.close()
        handle = nil
    }
}
