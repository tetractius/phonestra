import AppKit
import AVFoundation

/// Hosts the renderer's `AVSampleBufferDisplayLayer` as the view's own backing layer, so AppKit
/// sizes it with the view (no sublayer frame bookkeeping, no implicit resize animations).
final class VideoView: NSView {
    private let displayLayer: AVSampleBufferDisplayLayer

    init(displayLayer: AVSampleBufferDisplayLayer) {
        self.displayLayer = displayLayer
        super.init(frame: NSRect(x: 0, y: 0, width: 960, height: 600))
        wantsLayer = true
        layerContentsRedrawPolicy = .never
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    override func makeBackingLayer() -> CALayer { displayLayer }
    override var wantsUpdateLayer: Bool { true }
    override var isOpaque: Bool { true }
}
