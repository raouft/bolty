import AppKit
import SwiftUI

/// Back and forward from a mouse's side buttons, system swipe events (which Logitech's software sends for
/// those buttons) and a two-finger trackpad swipe. In the extension the browser does all of this.
@MainActor
final class NavigationGestures {
    enum Direction { case back, forward }

    /// A two-finger swipe under way; at `progress` 1, letting go navigates.
    struct Swipe: Equatable {
        let direction: Direction
        var progress: CGFloat
        var armed: Bool { progress >= 1 }
    }

    private enum Phase {
        case idle
        /// The page scrolls as usual until the fingers are clearly moving across.
        case undecided(across: CGFloat, along: CGFloat)
        case swiping(travel: CGFloat)
        /// The rest of a finished swipe, momentum included.
        case draining
    }

    /// Points of finger travel that make a swipe count.
    private static let threshold: CGFloat = 100
    /// Points of finger travel that settle which way the fingers are moving.
    private static let slop: CGFloat = 6

    private weak var app: AppModel?
    private var monitors: [Any] = []
    private var phase = Phase.idle
    private var swipeBegan = false

    init(app: AppModel) {
        self.app = app
        let masks: [(NSEvent.EventTypeMask, (NavigationGestures, NSEvent) -> Bool)] = [
            ([.otherMouseDown, .otherMouseUp], { $0.button($1) }),
            (.swipe, { $0.systemSwipe($1) }),
            (.scrollWheel, { $0.scroll($1) }),
        ]
        for (mask, handler) in masks {
            monitors.append(NSEvent.addLocalMonitorForEvents(matching: mask) { [weak self] event in
                nonisolated(unsafe) let unsafeEvent = event
                let consumed = MainActor.assumeIsolated {
                    guard let self, unsafeEvent.window?.identifier?.rawValue.hasPrefix(AppDelegate.window) == true else { return false }
                    return handler(self, unsafeEvent)
                }
                return consumed ? nil : event
            } as Any)
        }
    }

    private func button(_ event: NSEvent) -> Bool {
        guard event.buttonNumber == 3 || event.buttonNumber == 4 else { return false }
        if event.type == .otherMouseDown { go(event.buttonNumber == 3 ? .back : .forward) }
        return true
    }

    private func systemSwipe(_ event: NSEvent) -> Bool {
        guard event.deltaX != 0 else { return false }
        // One press arrives as a beginning and an end, both with the direction.
        let ends = event.phase == .ended && swipeBegan
        swipeBegan = event.phase == .began
        if ends { return true }
        go(event.deltaX > 0 ? .back : .forward)
        return true
    }

    private func go(_ direction: Direction) {
        switch direction {
        case .back: app?.goBack()
        case .forward: app?.goForward()
        }
    }

    private func allows(_ direction: Direction) -> Bool {
        guard let app else { return false }
        return direction == .back ? app.canGoBack : app.canGoForward
    }

    private func scroll(_ event: NSEvent) -> Bool {
        if event.phase == .began {
            app?.swipe = nil
            guard event.hasPreciseScrollingDeltas, allows(.back) || allows(.forward), !Self.scrollsSideways(at: event) else {
                phase = .idle
                return false
            }
            phase = .undecided(across: 0, along: 0)
        }
        switch phase {
        case .idle:
            return false
        case .undecided(let across, let along):
            return decide(event, across: across + Self.fingers(event), along: along + event.scrollingDeltaY)
        case .swiping(let travel):
            track(event, travel: travel + Self.fingers(event))
            // The scroll view under the pointer may have seen the gesture begin, so it sees the end too.
            return !Self.ends(event)
        case .draining:
            // A mouse wheel turned meanwhile has no phase.
            return !event.phase.isEmpty || !event.momentumPhase.isEmpty
        }
    }

    private func decide(_ event: NSEvent, across: CGFloat, along: CGFloat) -> Bool {
        if Self.ends(event) {
            phase = .idle
        } else if max(abs(across), abs(along)) < Self.slop {
            phase = .undecided(across: across, along: along)
        } else if abs(across) > abs(along) * 1.5, allows(across > 0 ? .back : .forward) {
            track(event, travel: across)
            return true
        } else {
            phase = .idle
        }
        return false
    }

    private func track(_ event: NSEvent, travel: CGFloat) {
        guard let app else { return }
        if Self.ends(event) {
            let finished = app.swipe
            phase = .draining
            app.swipe = nil
            if event.phase == .ended, let finished, finished.armed { go(finished.direction) }
            return
        }
        // Capped, so pulling back a little after a long swipe still calls it off.
        let travel = min(max(travel, -Self.threshold * 1.3), Self.threshold * 1.3)
        phase = .swiping(travel: travel)
        let direction: Direction = travel > 0 ? .back : .forward
        guard travel != 0, allows(direction) else { return app.swipe = nil }
        let swipe = Swipe(direction: direction, progress: min(1, abs(travel) / Self.threshold))
        if swipe.armed != (app.swipe?.armed ?? false) {
            NSHapticFeedbackManager.defaultPerformer.perform(.levelChange, performanceTime: .now)
        }
        app.swipe = swipe
    }

    private static func ends(_ event: NSEvent) -> Bool { event.phase == .ended || event.phase == .cancelled }

    /// How far the fingers moved right, whichever way the user has scrolling set.
    private static func fingers(_ event: NSEvent) -> CGFloat {
        event.isDirectionInvertedFromDevice ? event.scrollingDeltaX : -event.scrollingDeltaX
    }

    private static func scrollsSideways(at event: NSEvent) -> Bool {
        guard let frame = event.window?.contentView?.superview else { return false }
        var current = frame.hitTest(frame.convert(event.locationInWindow, from: nil))
        while let view = current {
            if let scroll = view as? NSScrollView, let document = scroll.documentView,
               document.frame.width > scroll.contentView.bounds.width + 1 { return true }
            current = view.superview
        }
        return false
    }
}

/// The arrow that follows a two-finger swipe in from the window's edge, filled once letting go navigates.
struct SwipeIndicator: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    private static let size: CGFloat = 44

    var body: some View {
        ZStack {
            if let swipe = app.swipe {
                let back = swipe.direction == .back
                let hidden = (1 - swipe.progress) * (Self.size + 20)
                Icon("arrowright", size: 20)
                    .scaleEffect(x: back ? -1 : 1)
                    .foregroundStyle(swipe.armed ? p.bg : p.ink2)
                    .frame(width: Self.size, height: Self.size)
                    .background(swipe.armed ? p.ink : p.bg3, in: .circle)
                    .overlay { Circle().strokeBorder(p.line2) }
                    .shadow(color: .black.opacity(0.18), radius: 8, y: 2)
                    .animation(.easeOut(duration: 0.12), value: swipe.armed)
                    .offset(x: back ? -hidden : hidden)
                    .padding(.horizontal, 20)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: back ? .leading : .trailing)
                    .transition(.asymmetric(insertion: .identity, removal: .opacity.animation(.easeOut(duration: 0.15))))
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}
