import AppKit
import SwiftUI

/// Hidden title bar; Bolty's own window buttons sit inside its 52pt top bar, vertically centred
/// on the tabs. They stay grey outlines until hovered, like Superhuman; the system's always-coloured
/// buttons are hidden, which drops the green button's hover menu (tiling, move to display).
struct WindowChrome: NSViewRepresentable {
    func makeNSView(context: Context) -> ChromeView { ChromeView() }
    func updateNSView(_ view: ChromeView, context: Context) {
        DispatchQueue.main.async { view.reposition() }
    }

    final class ChromeView: NSView {
        private static let barHeight: CGFloat = 52
        private static let leading: CGFloat = 20
        private var observers: [NSObjectProtocol] = []
        private let lights = TrafficLights()

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            observers.forEach(NotificationCenter.default.removeObserver)
            observers = []
            guard let window else { return }
            window.titlebarAppearsTransparent = true
            window.titleVisibility = .hidden
            window.styleMask.insert(.fullSizeContentView)
            window.isMovableByWindowBackground = false
            window.acceptsMouseMovedEvents = true
            window.backgroundColor = .windowBackgroundColor
            let names: [Notification.Name] = [
                NSWindow.didResizeNotification, NSWindow.didEndLiveResizeNotification,
                NSWindow.didExitFullScreenNotification, NSWindow.didBecomeKeyNotification,
            ]
            observers = names.map { name in
                NotificationCenter.default.addObserver(forName: name, object: window, queue: .main) { [weak self] _ in
                    MainActor.assumeIsolated { self?.reposition() }
                }
            }
            // Full screen shows the system's own buttons in its reveal bar.
            observers.append(NotificationCenter.default.addObserver(
                forName: NSWindow.willEnterFullScreenNotification, object: window, queue: .main
            ) { [weak self, weak window] _ in
                MainActor.assumeIsolated {
                    self?.lights.isHidden = true
                    for kind in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
                        window?.standardWindowButton(kind)?.isHidden = false
                    }
                }
            })
            DispatchQueue.main.async { self.reposition() }
        }

        override func viewDidChangeEffectiveAppearance() {
            super.viewDidChangeEffectiveAppearance()
            DispatchQueue.main.async { self.reposition() }
        }

        func reposition() {
            guard let window, !window.styleMask.contains(.fullScreen),
                  let close = window.standardWindowButton(.closeButton),
                  let mini = window.standardWindowButton(.miniaturizeButton),
                  let zoom = window.standardWindowButton(.zoomButton),
                  let container = close.superview?.superview
            else { return }
            let height = Self.barHeight
            var frame = container.frame
            frame.size.height = height
            frame.origin.y = window.frame.height - height
            container.frame = frame
            for button in [close, mini, zoom] { button.isHidden = true }
            lights.isHidden = false
            // On the window frame, pinned to its top edge: AppKit re-lays out the title bar container and would move them.
            guard let frameView = window.contentView?.superview else { return }
            if lights.superview !== frameView { frameView.addSubview(lights, positioned: .above, relativeTo: nil) }
            let size = lights.intrinsicContentSize
            lights.autoresizingMask = [.minYMargin, .maxXMargin]
            let inset = ((height - size.height) / 2).rounded()
            lights.frame = NSRect(x: Self.leading, y: frameView.bounds.height - inset - size.height, width: size.width, height: size.height)
        }
    }
}

/// Close, minimise and full screen as grey outlines that take their colours while the pointer is over any of them.
final class TrafficLights: NSView {
    private enum Light: CaseIterable {
        case close, minimize, zoom

        var fill: NSColor {
            switch self {
            case .close: NSColor(srgbRed: 1, green: 0.373, blue: 0.341, alpha: 1)
            case .minimize: NSColor(srgbRed: 0.996, green: 0.737, blue: 0.180, alpha: 1)
            case .zoom: NSColor(srgbRed: 0.157, green: 0.784, blue: 0.251, alpha: 1)
            }
        }

        var label: String {
            switch self {
            case .close: "Close"
            case .minimize: "Minimize"
            case .zoom: "Full Screen"
            }
        }
    }

    private static let diameter: CGFloat = 12
    private static let gap: CGFloat = 8
    private var hovering = false { didSet { needsDisplay = true } }
    private var pressed: Light? { didSet { needsDisplay = true } }

    override var intrinsicContentSize: NSSize {
        let count = CGFloat(Light.allCases.count)
        return NSSize(width: count * Self.diameter + (count - 1) * Self.gap, height: Self.diameter)
    }

    override var isFlipped: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self))
    }

    override func mouseEntered(with event: NSEvent) { hovering = true }
    override func mouseExited(with event: NSEvent) { hovering = false }

    private func rect(_ light: Light) -> NSRect {
        let index = CGFloat(Light.allCases.firstIndex(of: light)!)
        return NSRect(x: index * (Self.diameter + Self.gap), y: 0, width: Self.diameter, height: Self.diameter)
    }

    private func light(at point: NSPoint) -> Light? {
        Light.allCases.first { rect($0).insetBy(dx: -Self.gap / 2, dy: -4).contains(point) }
    }

    override func mouseDown(with event: NSEvent) {
        pressed = light(at: convert(event.locationInWindow, from: nil))
    }

    override func mouseUp(with event: NSEvent) {
        defer { pressed = nil }
        guard let pressed, light(at: convert(event.locationInWindow, from: nil)) == pressed, let window else { return }
        switch pressed {
        case .close: window.performClose(nil)
        case .minimize: window.miniaturize(nil)
        // ⌥-click zooms, as with the system button.
        case .zoom: event.modifierFlags.contains(.option) ? window.zoom(nil) : window.toggleFullScreen(nil)
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        for light in Light.allCases {
            let frame = rect(light)
            if hovering {
                let circle = NSBezierPath(ovalIn: frame)
                (pressed == light ? light.fill.blended(withFraction: 0.25, of: .black) ?? light.fill : light.fill).setFill()
                circle.fill()
                NSColor.black.withAlphaComponent(0.12).setStroke()
                circle.lineWidth = 0.5
                circle.stroke()
                drawGlyph(light, in: frame)
            } else {
                let circle = NSBezierPath(ovalIn: frame.insetBy(dx: 0.5, dy: 0.5))
                circle.lineWidth = 1
                NSColor.tertiaryLabelColor.setStroke()
                circle.stroke()
            }
        }
    }

    private func drawGlyph(_ light: Light, in frame: NSRect) {
        let path = NSBezierPath()
        let c = NSPoint(x: frame.midX, y: frame.midY)
        let r: CGFloat = 2.6
        switch light {
        case .close:
            path.move(to: NSPoint(x: c.x - r, y: c.y - r)); path.line(to: NSPoint(x: c.x + r, y: c.y + r))
            path.move(to: NSPoint(x: c.x + r, y: c.y - r)); path.line(to: NSPoint(x: c.x - r, y: c.y + r))
        case .minimize:
            path.move(to: NSPoint(x: c.x - r - 0.6, y: c.y)); path.line(to: NSPoint(x: c.x + r + 0.6, y: c.y))
        case .zoom:
            path.move(to: NSPoint(x: c.x - r - 0.6, y: c.y)); path.line(to: NSPoint(x: c.x + r + 0.6, y: c.y))
            path.move(to: NSPoint(x: c.x, y: c.y - r - 0.6)); path.line(to: NSPoint(x: c.x, y: c.y + r + 0.6))
        }
        path.lineWidth = 1.2
        path.lineCapStyle = .round
        NSColor.black.withAlphaComponent(0.55).setStroke()
        path.stroke()
    }

    override func isAccessibilityElement() -> Bool { false }

    override func accessibilityChildren() -> [Any]? {
        Light.allCases.map { light in
            let element = NSAccessibilityElement()
            element.setAccessibilityRole(.button)
            element.setAccessibilityLabel(light.label)
            element.setAccessibilityParent(self)
            element.setAccessibilityFrameInParentSpace(rect(light))
            return element
        }
    }
}

