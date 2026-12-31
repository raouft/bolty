import AppKit
import BoltyCore
import SwiftUI

/// rail.ts: what the rail lists, which tiles are active and what a click does to the account filter.
enum RailItem: Identifiable, Equatable {
    case all
    case account(AccountSummary)

    var id: String {
        switch self {
        case .all: "all"
        case .account(let account): account.id
        }
    }

    /// "All" only makes sense with 2+ accounts to choose between.
    static func items(for accounts: [AccountSummary]) -> [RailItem] {
        let rows = accounts.map(RailItem.account)
        return accounts.count > 1 ? [.all] + rows : rows
    }

    /// `filtered` is the query filter: empty means every account merged.
    func isActive(accounts: [AccountSummary], filtered: [String]) -> Bool {
        switch self {
        case .all: filtered.isEmpty
        case .account(let account): accounts.count == 1 || filtered.contains(account.id)
        }
    }

    /// The filter a click produces. `additive` (⌘) toggles an account in the selection; picking every account is All.
    func filter(afterClick accounts: [AccountSummary], filtered: [String], additive: Bool) -> [String] {
        guard case .account(let account) = self else { return [] }
        if !additive { return [account.id] }
        let next = filtered.contains(account.id) ? filtered.filter { $0 != account.id } : filtered + [account.id]
        return next.count == accounts.count ? [] : next
    }

    /// `g 1` is All and `g 2`..`g 9` the accounts in order; nil past the connected accounts.
    static func filter(forSlot slot: Int, accounts: [AccountSummary]) -> [String]? {
        if slot == 1 { return [] }
        let index = slot - 2
        return accounts.indices.contains(index) ? [accounts[index].id] : nil
    }

    /// Badge text for an unread count; nil hides it.
    static func badge(_ count: UInt32) -> String? {
        count == 0 ? nil : count > 99 ? "99+" : String(count)
    }
}

/// rail.ts: the drag-to-reorder data and math. The drag carries the ids it started with, so a stale index never
/// picks the wrong account. `from` and `over` index that list (the rail has All first).
enum RailDrag: Equatable {
    case idle
    case pressed(id: String, ids: [String], startY: Double)
    case dragging(id: String, ids: [String], startY: Double, dy: Double, over: Int)
    case committing(id: String, ids: [String], over: Int, order: [String])

    enum Event {
        case press(id: String, ids: [String], y: Double)
        case move(y: Double)
        case release
        case cancel
        case accountsChanged(ids: [String])
        case settle
    }

    /// A 32pt tile plus the rail's 4pt gap.
    static let pitch = 44.0
    /// Movement before a press becomes a drag; below it the gesture is still a click.
    static let threshold = 4.0
    static let slide = 0.15

    var isDragging: Bool { if case .dragging = self { true } else { false } }
    var isActive: Bool { if case .idle = self { false } else { true } }

    private var carried: (id: String, ids: [String])? {
        switch self {
        case .idle: nil
        case .pressed(let id, let ids, _), .dragging(let id, let ids, _, _, _), .committing(let id, let ids, _, _): (id, ids)
        }
    }

    private var from: Int { carried.flatMap { $0.ids.firstIndex(of: $0.id) } ?? 0 }

    /// Slot the tile lands in when dragged `dy` points from slot `from`, kept between the first and last account.
    static func dropIndex(from: Int, dy: Double, count: Int) -> Int {
        min(count - 1, max(0, from + Int((dy / pitch).rounded(.toNearestOrAwayFromZero))))
    }

    static func moved<T>(_ items: [T], from: Int, to: Int) -> [T] {
        var next = items
        guard from != to, next.indices.contains(from) else { return next }
        let item = next.remove(at: from)
        next.insert(item, at: min(max(to, 0), next.count))
        return next
    }

    /// Release commits at once (the slide that follows is presentation only). Any change to the account list
    /// while pressed or dragging cancels, so the drop can never apply to different accounts than were lifted.
    func reduced(_ event: Event) -> RailDrag {
        switch (self, event) {
        case (.idle, .press(let id, let ids, let y)):
            return ids.count > 1 && ids.contains(id) ? .pressed(id: id, ids: ids, startY: y) : self
        case (.pressed(let id, let ids, let startY), .move(let y)),
             (.dragging(let id, let ids, let startY, _, _), .move(let y)):
            let dy = y - startY
            if case .pressed = self, abs(dy) < Self.threshold { return self }
            let from = ids.firstIndex(of: id) ?? 0
            return .dragging(id: id, ids: ids, startY: startY, dy: dy,
                             over: Self.dropIndex(from: from, dy: dy, count: ids.count))
        case (.pressed, .release):
            return .idle
        case (.dragging(let id, let ids, _, _, let over), .release):
            let from = ids.firstIndex(of: id) ?? 0
            return .committing(id: id, ids: ids, over: over, order: Self.moved(ids, from: from, to: over))
        case (.committing, .cancel):
            return self
        case (_, .cancel):
            return .idle
        case (.pressed(_, let ids, _), .accountsChanged(let now)),
             (.dragging(_, let ids, _, _, _), .accountsChanged(let now)):
            return ids == now ? self : .idle
        case (.committing(_, let ids, _, let order), .accountsChanged(let now)):
            return ids == now || order == now ? self : .idle
        case (.committing, .settle):
            return .idle
        default:
            return self
        }
    }

    /// The accounts as the rail lays them out: a committing drag keeps the pre-drop order while its slide plays.
    func displayed(_ accounts: [AccountSummary]) -> [AccountSummary] {
        guard case .committing(_, let ids, _, _) = self else { return accounts }
        let byId = Dictionary(accounts.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return ids.compactMap { byId[$0] }
    }

    /// Where the tile at account `index` sits relative to its slot: the lifted tile follows the pointer, the rest open a gap at `over`.
    func offset(at index: Int) -> Double {
        let pitch = Self.pitch
        switch self {
        case .dragging(_, let ids, _, let dy, let over):
            let from = self.from
            if index == from { return min(Double(ids.count - 1 - from) * pitch, max(-Double(from) * pitch, dy)) }
            return Self.gap(index, from: from, over: over) * pitch
        case .committing(_, _, let over, _):
            let from = self.from
            if index == from { return Double(over - from) * pitch }
            return Self.gap(index, from: from, over: over) * pitch
        default:
            return 0
        }
    }

    private static func gap(_ index: Int, from: Int, over: Int) -> Double {
        if from < over, index > from, index <= over { return -1 }
        if from > over, index >= over, index < from { return 1 }
        return 0
    }

    func isLifted(_ index: Int) -> Bool {
        switch self {
        case .dragging, .committing: from == index
        default: false
        }
    }

    /// The account ids a finished drag produced; nil when nothing moved.
    var committedOrder: [String]? {
        guard case .committing(_, let ids, _, let order) = self, order != ids else { return nil }
        return order
    }
}

extension AppModel {
    /// Where new mail comes from: the one account on screen, else the default.
    var composeAccount: AccountSummary? {
        let filtered = filteredAccountIds
        if filtered.count == 1, let account = accounts.first(where: { $0.id == filtered[0] }) { return account }
        return activeAccount
    }

    func showRailSlot(_ slot: Int) {
        guard let ids = RailItem.filter(forSlot: slot, accounts: accounts) else { return }
        setAccountFilter(ids)
    }

    func dispatchRailDrag(_ event: RailDrag.Event) {
        let before = railDrag
        railDrag = before.reduced(event)
        if before.isDragging, case .committing = railDrag { commitRailDrag() }
    }

    /// Esc: returns true when it ended a drag.
    func cancelRailDrag() -> Bool {
        guard railDrag.isDragging else { return false }
        railDrag = railDrag.reduced(.cancel)
        return true
    }

    /// The rail left the screen mid-gesture: drop a drag that has not committed.
    func resetRailDrag() {
        railDrag = railDrag.reduced(.cancel)
    }

    private func commitRailDrag() {
        if let order = railDrag.committedOrder { reorderAccounts(order) }
        let delay = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion ? 0 : RailDrag.slide
        Task {
            try? await Task.sleep(for: .seconds(delay))
            dispatchRailDrag(.settle)
        }
    }

    fileprivate func selectRail(_ item: RailItem, additive: Bool) {
        guard Date() >= railSwallowClickUntil else { return }
        openMenu = nil
        if case .account(let account) = item, account.needsSignIn {
            Task { await connectAccount(loginHint: account.email) }
            return
        }
        let next = item.filter(afterClick: accounts, filtered: filteredAccountIds, additive: additive)
        setAccountFilter(next)
    }
}

/// AccountRail.svelte: one-click account switching and Settings. The top area holds the traffic lights.
struct AccountRail: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// The account whose tile owns the live gesture. Cleared if that account goes away, because its cancelled gesture never reaches onEnded.
    @State private var liveGesture: String?
    @State private var commandHeld = false
    private var showShortcuts: Bool { commandHeld && !app.railDrag.isActive }

    /// A DragGesture rather than onDrag/onDrop, which would show a system drag image. The first change arrives past the 4pt threshold.
    private func reorderGesture(id: String, index: Int) -> some Gesture {
        DragGesture(minimumDistance: RailDrag.threshold, coordinateSpace: .global)
            .onChanged { value in
                begin(value, id: id, index: index)
                // Esc ended the drag: ignore the rest of this gesture.
                guard app.railDrag.isActive else { return }
                app.dispatchRailDrag(.move(y: value.location.y))
            }
            .onEnded { value in
                // A jump straight to the end (no intermediate drag events) still counts.
                if liveGesture == nil {
                    begin(value, id: id, index: index)
                    app.dispatchRailDrag(.move(y: value.location.y))
                }
                liveGesture = nil
                app.dispatchRailDrag(.release)
                // A drag, committed or cancelled, ends in a click on the tile under the pointer; that click is not a selection.
                app.railSwallowClickUntil = Date().addingTimeInterval(0.3)
            }
    }

    private func begin(_ value: DragGesture.Value, id: String, index: Int) {
        guard liveGesture == nil else { return }
        liveGesture = id
        app.openMenu = nil
        app.dispatchRailDrag(.press(id: id, ids: app.accounts.map(\.id), y: value.startLocation.y))
    }

    private func tileMotion(_ index: Int) -> Animation? {
        switch app.railDrag {
        case .dragging where app.railDrag.isLifted(index), .idle, .pressed: nil
        default: reduceMotion ? nil : .easeOut(duration: RailDrag.slide)
        }
    }

    var body: some View {
        let accounts = app.railDrag.displayed(app.accounts)
        let filtered = app.filteredAccountIds
        VStack(spacing: 0) {
            // The divider starts below this cell so it never runs beside the traffic lights.
            Color.clear.frame(height: 52).contentShape(.rect).gesture(WindowDragGesture())
                .overlay(alignment: .bottom) { p.line.frame(height: 1) }
            VStack(spacing: 0) {
                VStack(spacing: 12) {
                    ForEach(RailItem.items(for: accounts)) { item in
                        switch item {
                        case .all:
                            let active = item.isActive(accounts: accounts, filtered: filtered)
                            RailTile(
                                active: active, hint: "All accounts  ⌘1",
                                badge: RailItem.badge(accounts.reduce(0) { $0 + $1.unreadCount }),
                                avatar: true,
                                shortcut: showShortcuts ? "⌘1" : nil,
                                action: { app.selectRail(item, additive: false) }
                            ) {
                                Icon("allaccounts", size: 16).foregroundStyle(p.ink2)
                                    .frame(width: 32, height: 32)
                                    .background(p.bg3, in: .rect(cornerRadius: 8))
                            }
                        case .account(let account):
                            let index = accounts.firstIndex(of: account) ?? 0
                            RailTile(
                                active: item.isActive(accounts: accounts, filtered: filtered),
                                hint: account.needsSignIn
                                    ? "\(account.email) was signed out. Click to sign in again."
                                    : "\(account.email)  ⌘\(index + 2)",
                                badge: RailItem.badge(account.unreadCount),
                                warning: account.needsSignIn,
                                avatar: true,
                                lifted: app.railDrag.isLifted(index),
                                shortcut: showShortcuts && index < 8 ? "⌘\(index + 2)" : nil,
                                action: { app.selectRail(item, additive: NSEvent.modifierFlags.contains(.command)) },
                                onRightClick: { app.openMenu = .rail(account.id) }
                            ) {
                                AccountAvatar(
                                    label: account.displayName.isEmpty ? account.email : account.displayName,
                                    url: account.avatarUrl, size: 32, square: true)
                            }
                            .dropdown(.rail(account.id), edge: .leading, width: 200) { RailAccountMenu(account: account) }
                            .scaleEffect(app.railDrag.isLifted(index) ? 1.04 : 1)
                            .shadow(color: .black.opacity(app.railDrag.isLifted(index) ? 0.35 : 0), radius: 8, y: 4)
                            .offset(y: app.railDrag.offset(at: index))
                            .animation(tileMotion(index), value: app.railDrag.offset(at: index))
                            .zIndex(app.railDrag.isLifted(index) ? 1 : 0)
                            .simultaneousGesture(accounts.count > 1 ? reorderGesture(id: account.id, index: index) : nil)
                        }
                    }
                    RailTile(active: false, hint: "Connect another account", badge: nil, action: {
                        app.openMenu = nil
                        Task { await app.connectAccount() }
                    }) {
                        Icon("plus", size: 14).foregroundStyle(p.ink3)
                    }
                }
                .padding(.top, 12)
                Spacer(minLength: 0)
                RailTile(active: false, hint: "Settings  ⌘,", badge: nil, action: { app.openSettings() }) {
                    Icon("settings", size: 16)
                }
                .padding(.bottom, 12)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .overlay(alignment: .trailing) { Rectangle().fill(p.line).frame(width: 1) }
        }
        .frame(width: 56)
        .frame(maxHeight: .infinity)
        .background(p.bg)
        .zIndex(10)
        .onDisappear { app.resetRailDrag() }
        .onCommandHold { commandHeld = $0 }
        .onChange(of: app.accounts.map(\.id)) { _, ids in
            if let live = liveGesture, !ids.contains(live) { liveGesture = nil }
        }
    }
}

/// RailTile.svelte: a 40pt tile; filled `bg-3` when active, `bg-2` on hover.
private struct RailTile<Content: View>: View {
    @Environment(\.palette) private var p
    let active: Bool
    let hint: String
    let badge: String?
    /// Signed out: a warning triangle takes the badge's corner.
    var warning = false
    /// Avatar tile: no background, Slack's ring for hover/active. Icon tiles keep the filled hover.
    var avatar = false
    /// Being dragged: just the avatar, no ring.
    var lifted = false
    /// Shown while ⌘ is held, e.g. "⌘2".
    var shortcut: String?
    let action: () -> Void
    var onRightClick: (() -> Void)?
    @ViewBuilder let content: () -> Content
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            content()
                .frame(width: 32, height: 32)
                .foregroundStyle(active ? p.ink : p.ink3)
                .background(avatar ? .clear : active ? p.bg3 : hovering ? p.bg2 : .clear, in: .rect(cornerRadius: 8))
                .contentShape(.rect(cornerRadius: 8))
                .overlay(alignment: .bottomTrailing) {
                    if let shortcut {
                        Text(shortcut)
                            .font(BoltyFont.sans(9, .semibold)).monospacedDigit().foregroundStyle(p.ink2)
                            .padding(.horizontal, 3)
                            .padding(.vertical, 1)
                            .background(p.panel, in: .rect(cornerRadius: 4))
                            .overlay(RoundedRectangle(cornerRadius: 4).strokeBorder(p.line2))
                            .shadow(color: .black.opacity(0.25), radius: 3, y: 2)
                            .offset(x: 6, y: 6)
                            .transition(.opacity.animation(.easeOut(duration: 0.1)))
                            .allowsHitTesting(false)
                    }
                }
                .overlay {
                    if avatar && !lifted && (active || hovering) {
                        RoundedRectangle(cornerRadius: 11).strokeBorder(active ? p.ink : p.ink4, lineWidth: 2).padding(-5)
                    }
                }
                .overlay(alignment: .topTrailing) {
                    if warning {
                        SignedOutBadge().offset(x: 9, y: -9)
                    } else if let badge {
                        Text(badge)
                            .font(BoltyFont.sans(9, .bold)).monospacedDigit().foregroundStyle(.white)
                            .padding(.horizontal, 3)
                            .frame(minWidth: 14, minHeight: 14)
                            .background(p.accent, in: .capsule)
                            // A bg-coloured ring cuts the badge out of the avatar, like the warning triangle.
                            .padding(2.5)
                            .background(p.bg, in: .capsule)
                            .offset(x: 6.5, y: -6.5)
                    }
                }
        }
        .buttonStyle(.clickable)
        .onHover { hovering = $0 }
        .overlay { if let onRightClick { RightClickCatcher(action: onRightClick) } }
        .tooltip(hint, side: .right)
        .accessibilityLabel(hint.components(separatedBy: "  ")[0])
    }
}

/// The rail account's right-click menu (AccountRail.svelte): items only; `.dropdown` supplies the panel.
private struct RailAccountMenu: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    let account: AccountSummary

    var body: some View {
        if account.needsSignIn {
            item("Sign in again") { Task { await app.connectAccount(loginHint: account.email) } }
        }
        item(account.needsSignIn ? "Remove" : "Sign out") { Task { await app.disconnect(account.id) } }
    }

    private func item(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(BoltyFont.sans(13, .medium))
                .foregroundStyle(p.ink2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .contentShape(.rect)
                .hoverBackground(p.bg3)
        }
        .buttonStyle(.clickable)
    }
}

/// RailTile.svelte's warning triangle; the bg-coloured stroke cuts it out of the avatar, like Slack's status dot, and the caution stroke rounds its corners.
private struct SignedOutBadge: View {
    @Environment(\.palette) private var p
    private static let mark = Color(red: 0.2, green: 0.17, blue: 0.1)

    var body: some View {
        Canvas { context, size in
            // A 16-unit glyph padded by 3 on each side so the cut-out isn't clipped.
            let s = size.width / 22
            context.translateBy(x: 3 * s, y: 3 * s)
            var triangle = Path()
            triangle.addLines([CGPoint(x: 8 * s, y: 4.4 * s), CGPoint(x: 12.9 * s, y: 12.4 * s), CGPoint(x: 3.1 * s, y: 12.4 * s)])
            triangle.closeSubpath()
            context.stroke(triangle, with: .color(p.bg), style: StrokeStyle(lineWidth: 8.5 * s, lineJoin: .round))
            context.stroke(triangle, with: .color(p.caution), style: StrokeStyle(lineWidth: 3.5 * s, lineJoin: .round))
            context.fill(triangle, with: .color(p.caution))
            context.fill(Path(roundedRect: CGRect(x: 7.1 * s, y: 5.6 * s, width: 1.8 * s, height: 4.6 * s), cornerRadius: 0.9 * s), with: .color(Self.mark))
            context.fill(Path(ellipseIn: CGRect(x: 7 * s, y: 11 * s, width: 2 * s, height: 2 * s)), with: .color(Self.mark))
        }
        .frame(width: 22, height: 22)
        .allowsHitTesting(false)
    }
}

/// Catches only right clicks (and ⌃-clicks); every other event passes through to the tile.
private struct RightClickCatcher: NSViewRepresentable {
    let action: () -> Void

    func makeNSView(context: Context) -> CatcherView { CatcherView() }
    func updateNSView(_ view: CatcherView, context: Context) { view.action = action }

    final class CatcherView: NSView {
        var action: (() -> Void)?

        override func hitTest(_ point: NSPoint) -> NSView? {
            guard let event = NSApp.currentEvent else { return nil }
            let secondary = event.type == .rightMouseDown
                || (event.type == .leftMouseDown && event.modifierFlags.contains(.control))
            return secondary ? super.hitTest(point) : nil
        }

        override func rightMouseDown(with event: NSEvent) { action?() }
        override func mouseDown(with event: NSEvent) { action?() }
    }
}

/// Holding ⌘ alone for a moment reports true, like Slack's workspace shortcut hints; release, a chord, or leaving the app reports false.
private struct CommandHold: ViewModifier {
    static let delay = Duration.milliseconds(400)
    let changed: (Bool) -> Void
    @State private var monitors: [Any] = []
    @State private var pending: Task<Void, Never>?

    func body(content: Content) -> some View {
        content
            .onAppear {
                monitors.append(NSEvent.addLocalMonitorForEvents(matching: .flagsChanged) { event in
                    let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
                    flags == .command ? start() : hide()
                    return event
                } as Any)
                monitors.append(NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
                    hide()
                    return event
                } as Any)
            }
            .onDisappear {
                hide()
                monitors.forEach(NSEvent.removeMonitor)
                monitors = []
            }
            .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification)) { _ in hide() }
    }

    private func start() {
        guard pending == nil else { return }
        pending = Task {
            try? await Task.sleep(for: Self.delay)
            if !Task.isCancelled { changed(true) }
        }
    }

    private func hide() {
        pending?.cancel()
        pending = nil
        changed(false)
    }
}

private extension View {
    func onCommandHold(_ changed: @escaping (Bool) -> Void) -> some View {
        modifier(CommandHold(changed: changed))
    }
}
