import AppKit
import CryptoKit
import ImageIO
import UniformTypeIdentifiers

/// An image on a clipboard: its MIME type and encoded bytes.
public struct ClipImage: Equatable, Sendable {
    public var mime: String
    public var data: Data

    public init(mime: String, data: Data) {
        self.mime = mime
        self.data = data
    }

    /// SHA-256 of the bytes (echo detection).
    public var digest: Data { Data(SHA256.hash(data: data)) }

    /// The same image without GPS metadata, losslessly (ImageIO copies the image data and drops
    /// `{GPS}`); unchanged if it has none or can't be parsed. Phone photos carry the location
    /// they were taken at (FINDINGS §6, D-021).
    public func strippingLocation() -> ClipImage {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let type = CGImageSourceGetType(source),
              let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              props[kCGImagePropertyGPSDictionary] != nil else { return self }
        let out = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(out, type, 1, nil) else { return self }
        let options = [kCGImageMetadataShouldExcludeGPS: true] as CFDictionary
        guard CGImageDestinationCopyImageSource(dest, source, options, nil) else { return self }
        return ClipImage(mime: mime, data: out as Data)
    }
}

/// What ClipboardSync needs of a pasteboard (NSPasteboard.general in the app, a fake in tests).
public protocol PasteboardAccess: AnyObject {
    var changeCount: Int { get }
    var text: String? { get }
    /// Replaces the contents with `text`; returns the resulting change count.
    func write(_ text: String) -> Int
    /// The pasteboard's image when it is the main content: an image type comes first, or there
    /// is no text. PNG preferred; TIFF is converted to PNG.
    var image: ClipImage? { get }
    /// Replaces the contents with `image`; returns the resulting change count.
    func write(image: ClipImage) -> Int
}

extension PasteboardAccess {
    public var image: ClipImage? { nil }
    public func write(image: ClipImage) -> Int { changeCount }
}

extension NSPasteboard: PasteboardAccess {
    public var text: String? { string(forType: .string) }

    public func write(_ text: String) -> Int {
        clearContents()
        setString(text, forType: .string)
        return changeCount
    }

    private static let jpeg = NSPasteboard.PasteboardType(UTType.jpeg.identifier)

    public var image: ClipImage? {
        guard let types, !types.isEmpty else { return nil }
        let firstIsImage = UTType(types[0].rawValue)?.conforms(to: .image) ?? false
        guard firstIsImage || string(forType: .string) == nil else { return nil }
        if let png = data(forType: .png) { return ClipImage(mime: "image/png", data: png) }
        if let jpeg = data(forType: Self.jpeg) { return ClipImage(mime: "image/jpeg", data: jpeg) }
        if let tiff = data(forType: .tiff), let rep = NSBitmapImageRep(data: tiff),
           let png = rep.representation(using: .png, properties: [:]) {
            return ClipImage(mime: "image/png", data: png)
        }
        return nil
    }

    public func write(image: ClipImage) -> Int {
        clearContents()
        let item = NSPasteboardItem()
        let type = UTType(mimeType: image.mime) ?? .png
        item.setData(image.data, forType: NSPasteboard.PasteboardType(type.identifier))
        // TIFF (and PNG, if the original isn't) on demand: big for photos, and most apps take
        // the original type anyway (Preview, Pages, Mail…).
        let lazy: [NSPasteboard.PasteboardType] = type == .png ? [.tiff] : [.png, .tiff]
        let provider = ImageDataProvider(original: image.data)
        ImageDataProvider.current = provider // the item doesn't keep its provider alive
        item.setDataProvider(provider, forTypes: lazy)
        writeObjects([item])
        return changeCount
    }
}

/// Converts the original image to PNG or TIFF when an app asks for those types.
final class ImageDataProvider: NSObject, NSPasteboardItemDataProvider {
    nonisolated(unsafe) static var current: ImageDataProvider?
    private let original: Data

    init(original: Data) {
        self.original = original
    }

    func pasteboard(_ pasteboard: NSPasteboard?, item: NSPasteboardItem, provideDataForType type: NSPasteboard.PasteboardType) {
        guard let rep = NSBitmapImageRep(data: original) else { return }
        let data = type == .tiff ? rep.tiffRepresentation : rep.representation(using: .png, properties: [:])
        if let data { item.setData(data, forType: type) }
    }
}

/// What changed on the pasteboard.
public enum ClipContent: Equatable {
    case text(String)
    case image(ClipImage)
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
    /// The image the phone's clipboard is known to hold (sent or received), by digest.
    private var phoneImage: Data?

    public init(pasteboard: PasteboardAccess) {
        self.pasteboard = pasteboard
        lastSeenChangeCount = pasteboard.changeCount
    }

    /// A session started: what's on the pasteboard now counts as seen.
    public func begin() {
        lastSeenChangeCount = pasteboard.changeCount
        phoneText = nil
        phoneImage = nil
        untouched = true
    }

    /// Text or image to send to the phone, if the pasteboard changed since the last look.
    /// An image only with `images` (D-021); otherwise image changes are skipped like before.
    public func pollChange(images: Bool) -> ClipContent? {
        let count = pasteboard.changeCount
        guard count != lastSeenChangeCount else { return nil }
        lastSeenChangeCount = count
        untouched = false
        if images, let image = pasteboard.image {
            let digest = image.digest
            guard digest != phoneImage else { return nil }
            phoneImage = digest
            phoneText = nil
            return .image(image)
        }
        return take(pasteboard.text).map(ClipContent.text)
    }

    /// Before a ⌘V: a change since the last look, or, the first time in a session, whatever the
    /// Mac already has (image first when `images`, else text). So something copied *before*
    /// connecting pastes on the phone too.
    public func pollBeforePaste(images: Bool) -> ClipContent? {
        if let change = pollChange(images: images) { return change }
        guard untouched else { return nil }
        untouched = false
        if images, let image = pasteboard.image {
            let digest = image.digest
            guard digest != phoneImage else { return nil }
            phoneImage = digest
            phoneText = nil
            return .image(image)
        }
        return take(pasteboard.text).map(ClipContent.text)
    }

    /// The phone's clipboard now holds an image: put it on the pasteboard (no echo).
    /// `stripLocation`: remove GPS metadata first (default on, D-021).
    public func received(image: ClipImage, stripLocation: Bool) {
        untouched = false
        phoneImage = image.digest
        phoneText = nil
        let toWrite = stripLocation ? image.strippingLocation() : image
        lastSeenChangeCount = pasteboard.write(image: toWrite)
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
        phoneImage = nil
        guard pasteboard.text != text else { return } // don't bump changeCount for nothing
        lastSeenChangeCount = pasteboard.write(text)
    }

    private func take(_ text: String?) -> String? {
        guard let text, !text.isEmpty, text != phoneText else { return nil }
        phoneText = text
        return text
    }
}
