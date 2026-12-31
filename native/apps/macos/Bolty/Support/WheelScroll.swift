import AppKit

/// Eases each mouse-wheel notch over a few frames, the way browsers do, instead of jumping a line
/// at a time. Trackpads and Magic Mice already send smooth deltas and pass straight through.
@MainActor
final class WheelScroll: NSObject {
    private static let shared = WheelScroll()
    /// Seconds for the glide to close about two-thirds of the remaining distance.
    private static let smoothing: CFTimeInterval = 0.06
    /// Points per wheel line, as in Chromium; macOS already accelerates `scrollingDeltaY` on fast spins.
    private static let lineHeight: CGFloat = 40

    private var monitor: Any?
    private weak var scrollView: NSScrollView?
    private var link: CADisplayLink?
    private var position: CGFloat = 0
    private var target: CGFloat = 0
    private var lastFrame: CFTimeInterval = 0

    static func install() {
        guard shared.monitor == nil else { return }
        shared.monitor = NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { event in
            nonisolated(unsafe) let unsafeEvent = event
            let handled = MainActor.assumeIsolated { shared.handle(unsafeEvent) }
            return handled ? nil : event
        }
    }

    /// SwiftUI's scroll view applies wheel events on a later frame, so the glide is computed here rather than measured.
    private func handle(_ event: NSEvent) -> Bool {
        if event.hasPreciseScrollingDeltas { stop() }
        guard !event.hasPreciseScrollingDeltas, event.phase.isEmpty, event.momentumPhase.isEmpty,
              abs(event.scrollingDeltaY) > abs(event.scrollingDeltaX),
              !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion,
              let frame = event.window?.contentView?.superview,
              let hit = frame.hitTest(frame.convert(event.locationInWindow, from: nil)),
              let scroll = Self.verticalScroller(containing: hit),
              let document = scroll.documentView
        else { return false }

        feed(event.scrollingDeltaY, scroll: scroll, document: document)
        return true
    }

    private func feed(_ lines: CGFloat, scroll: NSScrollView, document: NSView) {
        let delta = lines * Self.lineHeight * (document.isFlipped ? -1 : 1)
        if scroll !== scrollView || link == nil { begin(scroll) }
        // Turning the wheel back mid-glide heads off from where the view is, not from the old target.
        if (target - position) * delta < 0 { target = position }
        target = Self.clamped(target + delta, in: scroll.contentView)
    }

    /// The nearest enclosing scroll view with content taller than itself; text views that size to fit are skipped.
    private static func verticalScroller(containing view: NSView) -> NSScrollView? {
        var current: NSView? = view
        while let candidate = current {
            if let scroll = candidate as? NSScrollView, let document = scroll.documentView,
               document.frame.height > scroll.contentView.bounds.height + 1 {
                return scroll
            }
            current = candidate.superview
        }
        return nil
    }

    private static func clamped(_ y: CGFloat, in clip: NSClipView) -> CGFloat {
        clip.constrainBoundsRect(NSRect(origin: NSPoint(x: clip.bounds.minX, y: y), size: clip.bounds.size)).minY
    }

    private func begin(_ view: NSScrollView) {
        stop()
        scrollView = view
        position = view.contentView.bounds.minY
        target = position
        lastFrame = CACurrentMediaTime()
        link = view.displayLink(target: self, selector: #selector(step))
        link?.add(to: .main, forMode: .common)
    }

    /// Chases the target with exponential smoothing, so notches arriving mid-glide keep its speed instead of restarting a curve.
    @objc private func step(_ link: CADisplayLink) {
        guard let scrollView, scrollView.window != nil else { return stop() }
        let clip = scrollView.contentView
        // Anything else moving the view (keyboard, scroll bar) ends the glide.
        guard abs(clip.bounds.minY - position) < 1 else { return stop() }
        let now = link.targetTimestamp
        let dt = max(0, now - lastFrame)
        lastFrame = now
        position += (target - position) * (1 - exp(-dt / Self.smoothing))
        if abs(target - position) < 0.5 { position = target }
        clip.scroll(to: NSPoint(x: clip.bounds.minX, y: position))
        scrollView.reflectScrolledClipView(clip)
        if position == target { stop() }
    }

    private func stop() {
        link?.invalidate()
        link = nil
        scrollView = nil
    }
}
