import AppKit
import PhonestraKit

/// The pinned Android SDK Platform-Tools download (D-024, manifest.toml `[platform_tools]`).
struct AdbOffer: Sendable {
    let version: String
    let url: URL
    let sizeBytes: Int64
    /// Google's Android SDK License Agreement.
    let termsURL: URL

    /// "16.6 MB"
    var sizeText: String { ByteCountFormatter.string(fromByteCount: sizeBytes, countStyle: .file) }
}

/// No adb on this Mac (D-024): download Google's platform-tools once, straight from Google, and
/// let the core check it and keep only adb in Application Support. Phonestra never redistributes
/// adb; the person accepts Google's terms here.
final class AdbDownloader: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
    private let offer: AdbOffer
    private let progress: @MainActor (Double) -> Void
    private let completion: @MainActor (Result<String, Error>) -> Void
    private let lock = NSLock()
    private var session: URLSession?
    private var done = false

    private init(offer: AdbOffer, progress: @escaping @MainActor (Double) -> Void, completion: @escaping @MainActor (Result<String, Error>) -> Void) {
        self.offer = offer
        self.progress = progress
        self.completion = completion
    }

    /// Asks first (what is downloaded, from where, under which terms), then downloads and
    /// installs. Nil when the person declines or nothing is pinned for this system.
    @MainActor
    static func confirmAndStart(confirmed: Bool = false, progress: @escaping @MainActor (Double) -> Void,
                                completion: @escaping @MainActor (Result<String, Error>) -> Void) -> AdbDownloader? {
        guard let offer = SourceFactory.adbOffer else {
            completion(.failure(StreamError.adbNotFound(message: "No adb download is available for this system: install Android's platform-tools.")))
            return nil
        }
        if confirmed {
            let downloader = AdbDownloader(offer: offer, progress: progress, completion: completion)
            downloader.start()
            return downloader
        }
        let alert = NSAlert()
        alert.messageText = "Download adb from Google?"
        alert.informativeText = """
            Phonestra talks to the phone through adb, Android's debugging tool, which isn't on this Mac.

            Phonestra downloads Android SDK Platform-Tools \(offer.version) (\(offer.sizeText)) from dl.google.com, checks it against a fixed checksum, and keeps only adb, in ~/Library/Application Support/Phonestra.

            Google's Android SDK License Agreement applies to it.
            """
        alert.addButton(withTitle: "Download")
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Read Google's Terms")
        while true {
            switch alert.runModal() {
            case .alertFirstButtonReturn:
                let downloader = AdbDownloader(offer: offer, progress: progress, completion: completion)
                downloader.start()
                return downloader
            case .alertThirdButtonReturn:
                NSWorkspace.shared.open(offer.termsURL)
            default:
                return nil
            }
        }
    }

    /// Stops the download; the completion then reports `CancellationError`.
    func cancel() {
        lock.withLock { session }?.invalidateAndCancel()
    }

    private func start() {
        Log.shared.info("downloading platform-tools \(offer.version) from \(offer.url.absoluteString)", tag: "adb")
        let session = URLSession(configuration: .ephemeral, delegate: self, delegateQueue: nil)
        lock.withLock { self.session = session }
        session.downloadTask(with: offer.url).resume()
    }

    func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didWriteData bytesWritten: Int64,
                    totalBytesWritten: Int64, totalBytesExpectedToWrite: Int64) {
        let total = totalBytesExpectedToWrite > 0 ? totalBytesExpectedToWrite : offer.sizeBytes
        let fraction = min(1, Double(totalBytesWritten) / Double(max(1, total)))
        let progress = progress
        onMainRunLoop { progress(fraction) }
    }

    /// The file is deleted when this returns: install from it here (background queue).
    func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {
        let result = Result { () -> String in
            if let http = downloadTask.response as? HTTPURLResponse, http.statusCode != 200 {
                throw StreamError.failed(message: "Google's server answered HTTP \(http.statusCode).")
            }
            let dir = FileManager.default.temporaryDirectory.appendingPathComponent("phonestra-adb-\(UUID().uuidString)", isDirectory: true)
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            defer { try? FileManager.default.removeItem(at: dir) }
            let zip = dir.appendingPathComponent("platform-tools.zip")
            try FileManager.default.moveItem(at: location, to: zip)
            return try SourceFactory.installAdb(zip: zip)
        }
        finish(result)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        guard let error else { return }
        finish(.failure((error as? URLError)?.code == .cancelled ? CancellationError() : error))
    }

    private func finish(_ result: Result<String, Error>) {
        let session = lock.withLock { () -> URLSession? in
            guard !done else { return nil }
            done = true
            return self.session
        }
        guard let session else { return }
        session.finishTasksAndInvalidate()
        switch result {
        case .success(let path): Log.shared.info("adb installed at \(path)", tag: "adb")
        case .failure(let error): Log.shared.error("adb download failed: \(error)", tag: "adb")
        }
        let completion = completion
        onMainRunLoop { completion(result) }
    }
}
