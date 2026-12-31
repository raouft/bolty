import AppKit
import BoltyCore
import SwiftUI

/// The thread list as an AppKit table of SwiftUI rows. Rows are built once, reused, and scrolling only moves
/// their layers; a SwiftUI LazyVStack lays out every visible row again on each frame.
///
/// Rows in the table take no pointer input: any SwiftUI gesture makes its host track its place in the window
/// and lay out again on every scroll frame. One interactive copy of the row under the pointer sits on top
/// instead, and steps aside while the list scrolls, as browsers pause hover during a scroll.
struct ThreadTable: NSViewRepresentable {
    enum Item: Equatable {
        case header(id: String, label: String, count: Int)
        case row(ThreadRow.Config)
        case loading

        var id: AnyHashable {
            switch self {
            case .header(let id, _, _): id
            case .row(let config): config.thread.key
            case .loading: "loading"
            }
        }
    }

    /// A keyboard move to reveal; `id` changes for each request.
    struct Reveal: Equatable {
        var key: ThreadKey?
        var id = 0
    }

    let items: [Item]
    let cursor: ThreadKey?
    /// The pointer put the cursor there, so the highlight snaps instead of gliding.
    let pointerCursor: Bool
    let reveal: Reveal
    let threadCount: Int
    /// Settings that change a row's height (avatars, the view).
    let rowHeightKey: [AnyHashable]
    let onNearEnd: () -> Void
    /// A click that lands while the list scrolls, before the row under the pointer takes input again.
    let onClick: (ThreadRow.Config, _ inGutter: Bool) -> Void

    /// A new table only acts on reveals asked for after it exists, not one left from the previous view.
    func makeCoordinator() -> Coordinator { Coordinator(revealId: reveal.id) }

    func makeNSView(context: Context) -> NSView {
        let coordinator = context.coordinator
        let table = ListTableView()
        let column = NSTableColumn(identifier: Coordinator.column)
        column.resizingMask = .autoresizingMask
        table.addTableColumn(column)
        table.headerView = nil
        table.style = .plain
        table.backgroundColor = .clear
        table.intercellSpacing = .zero
        table.selectionHighlightStyle = .none
        table.gridStyleMask = []
        table.focusRingType = .none
        table.usesAutomaticRowHeights = false
        table.columnAutoresizingStyle = .uniformColumnAutoresizingStyle
        table.wantsLayer = true
        table.dataSource = coordinator
        table.delegate = coordinator
        table.onLayout = { [weak coordinator] in coordinator?.placeHighlight(animated: false) }
        table.onPointer = { [weak coordinator] point in coordinator?.pointer(at: point) }
        table.onClick = { [weak coordinator] point in coordinator?.click(at: point) }
        table.isThreadRow = { [weak coordinator] row in coordinator?.isThreadRow(row) ?? false }

        let scroll = NSScrollView()
        scroll.documentView = table
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.automaticallyAdjustsContentInsets = false
        scroll.contentInsets = NSEdgeInsets(top: 4, left: 0, bottom: 24, right: 0)
        scroll.contentView.postsBoundsChangedNotifications = true
        NotificationCenter.default.addObserver(
            coordinator, selector: #selector(Coordinator.scrolled), name: NSView.boundsDidChangeNotification, object: scroll.contentView
        )

        coordinator.table = table
        table.addSubview(coordinator.highlight)
        // The scroll view's size changes as rows come and go stop here instead of laying out the window's SwiftUI again.
        let container = NSView()
        scroll.frame = container.bounds
        scroll.autoresizingMask = [.width, .height]
        container.addSubview(scroll)
        return container
    }

    func updateNSView(_ container: NSView, context: Context) {
        context.coordinator.update(self, environment: context.environment, animated: context.transaction.animation != nil)
    }

    /// Always fills what it's offered, so SwiftUI never has to measure the table.
    func sizeThatFits(_ proposal: ProposedViewSize, nsView: NSView, context: Context) -> CGSize? {
        proposal.replacingUnspecifiedDimensions()
    }

    static func dismantleNSView(_ container: NSView, coordinator: Coordinator) {
        NotificationCenter.default.removeObserver(coordinator)
    }

    @MainActor
    final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate {
        static let column = NSUserInterfaceItemIdentifier("thread")
        static let cell = NSUserInterfaceItemIdentifier("cell")
        /// How long the list must sit still before the row under the pointer takes hover again.
        private static let settle: TimeInterval = 0.1

        weak var table: ListTableView?
        let highlight = NSView()
        /// The interactive copy of the row under the pointer.
        let hover = HoverCell(rootView: AnyView(EmptyView()))
        private var hoverRow: Int?
        /// The table's own copy of that row, hidden under it; held directly since inserts shift row numbers.
        private weak var coveredCell: NSView?
        private var settling: DispatchWorkItem?
        private var items: [Item] = []
        private var environment = EnvironmentValues()
        /// The look the rows were drawn with. Kept as plain values: a stored `EnvironmentValues` already reads as
        /// the new one by the time `update` runs, so comparing against it never notices a theme change.
        private var style: Style?

        private struct Style: Equatable {
            let palette: Palette
            let gutter: CGFloat
            let colorScheme: ColorScheme
        }

        private var parent: ThreadTable?
        private var heights: [Int: CGFloat] = [:]
        private var heightKey: [AnyHashable] = []
        private var revealId: Int
        private var revealing = false
        private var cursorRow: Int?

        init(revealId: Int) {
            self.revealId = revealId
            super.init()
            highlight.wantsLayer = true
            highlight.layer?.cornerRadius = RowHighlight.radius
            highlight.layer?.zPosition = -1
            highlight.isHidden = true
            hover.wantsLayer = true
            hover.layer?.zPosition = 2
        }

        func update(_ parent: ThreadTable, environment: EnvironmentValues, animated: Bool) {
            guard let table else { return }
            let old = items
            self.parent = parent
            let style = Style(palette: environment.palette, gutter: environment.gutter, colorScheme: environment.colorScheme)
            let styleChanged = style != self.style
            self.style = style
            self.environment = environment
            items = parent.items
            highlight.layer?.backgroundColor = NSColor(environment.palette.bg2).cgColor

            // Row heights depend only on the settings and fonts, so each kind is measured once.
            let heightsChanged = parent.rowHeightKey != heightKey
            if heightsChanged { heights = [:]; heightKey = parent.rowHeightKey }

            let diff = items.map(\.id).difference(from: old.map(\.id))
            // Before rows shift: the cell hidden under the hover copy must show again, not stay hidden at its new row.
            if !diff.isEmpty || heightsChanged { setHover(nil) }
            if old.isEmpty || diff.count > 200 || heightsChanged {
                table.reloadData()
            } else if !diff.isEmpty {
                var removed = IndexSet(), inserted = IndexSet()
                for change in diff {
                    switch change {
                    case .remove(let offset, _, _): removed.insert(offset)
                    case .insert(let offset, _, _): inserted.insert(offset)
                    }
                }
                let fade = animated && !environment.accessibilityReduceMotion
                // Removed rows vanish at once so the next slides into the highlight cleanly.
                NSAnimationContext.runAnimationGroup { context in
                    context.duration = fade ? 0.2 : 0
                    table.beginUpdates()
                    table.removeRows(at: removed, withAnimation: [])
                    table.insertRows(at: inserted, withAnimation: fade ? .effectFade : [])
                    table.endUpdates()
                }
            }
            if !old.isEmpty, !heightsChanged { refreshRows(from: old, all: styleChanged) }
            if !diff.isEmpty || heightsChanged { table.window?.invalidateCursorRects(for: table) }

            cursorRow = parent.cursor.flatMap { key in items.firstIndex { $0.id == AnyHashable(key) } }
            if parent.reveal.id != revealId {
                revealId = parent.reveal.id
                if let key = parent.reveal.key, let row = items.firstIndex(where: { $0.id == AnyHashable(key) }) {
                    // A keyboard reveal keeps hover: the row under the pointer just takes over, without the settle gap.
                    revealing = true
                    table.scrollRowToVisible(row)
                    revealing = false
                    if hoverRow != nil { setHover(nil) }
                }
            }
            placeHighlight(animated: !parent.pointerCursor && !environment.accessibilityReduceMotion && !highlight.isHidden)
            if settling == nil { pointer(at: table.pointer) }
        }

        /// Rebuilds the rows on screen (and those the table keeps ready) whose content changed.
        private func refreshRows(from old: [Item], all: Bool) {
            guard let table else { return }
            let previous = Dictionary(old.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
            table.enumerateAvailableRowViews { rowView, row in
                guard items.indices.contains(row), let cell = rowView.view(atColumn: 0) as? Cell else { return }
                let item = items[row]
                if all || previous[item.id] != item { cell.rootView = content(item, interactive: false) }
            }
            if let row = hoverRow, items.indices.contains(row), all || previous[items[row].id] != items[row] { dressHover(row) }
        }

        func placeHighlight(animated: Bool) {
            guard let table else { return }
            if let row = hoverRow, items.indices.contains(row), hover.place(over: table.rect(ofRow: row), visible: table.visibleRect) {
                dressHover(row)
            }
            guard let row = cursorRow, items.indices.contains(row) else {
                highlight.isHidden = true
                return
            }
            let rect = table.rect(ofRow: row)
            let inset = RowHighlight.insets(gutter: environment.gutter)
            let frame = NSRect(x: rect.minX + inset.leading, y: rect.minY, width: rect.width - inset.leading - inset.trailing, height: rect.height)
            highlight.isHidden = false
            guard animated, highlight.frame != frame else {
                if highlight.frame != frame { highlight.frame = frame }
                return
            }
            NSAnimationContext.runAnimationGroup { context in
                context.duration = 0.18
                context.timingFunction = CAMediaTimingFunction(controlPoints: 0.23, 1, 0.32, 1)
                highlight.animator().frame = frame
            }
        }

        // MARK: Pointer

        /// The row under the pointer becomes the interactive copy; `nil` when the pointer leaves the list.
        func pointer(at point: NSPoint?) {
            guard settling == nil, let table else { return }
            let row = point.map { table.row(at: $0) } ?? -1
            guard items.indices.contains(row), case .row = items[row] else { return setHover(nil) }
            setHover(row)
        }

        private func setHover(_ row: Int?) {
            guard let table, row != hoverRow || (row != nil && hover.superview == nil) else { return }
            coveredCell?.isHidden = false
            coveredCell = nil
            hoverRow = row
            // Out of the table while unused: even hidden, a host there would re-lay out on every scroll frame.
            guard let row else {
                hover.removeFromSuperview()
                hover.rootView = AnyView(EmptyView())
                return
            }
            hover.place(over: table.rect(ofRow: row), visible: table.visibleRect)
            dressHover(row)
            if hover.superview == nil { table.addSubview(hover) }
            coveredCell = table.view(atColumn: 0, row: row, makeIfNecessary: false)
            coveredCell?.isHidden = true
        }

        private func dressHover(_ row: Int) {
            guard let table else { return }
            hover.rootView = content(items[row], interactive: true, height: table.rect(ofRow: row).height, roomAbove: hover.roomAbove)
        }

        /// Scrolling hands hover back to the table until the list settles.
        @objc func scrolled() {
            guard !revealing else { return }
            if hoverRow != nil { setHover(nil) }
            settling?.cancel()
            let work = DispatchWorkItem { [weak self] in
                guard let self else { return }
                settling = nil
                pointer(at: table?.pointer)
            }
            settling = work
            DispatchQueue.main.asyncAfter(deadline: .now() + Self.settle, execute: work)
        }

        func isThreadRow(_ row: Int) -> Bool {
            guard items.indices.contains(row), case .row = items[row] else { return false }
            return true
        }

        func click(at point: NSPoint) {
            guard let table, let parent else { return }
            let row = table.row(at: point)
            guard items.indices.contains(row), case .row(let config) = items[row] else { return }
            parent.onClick(config, point.x < environment.gutter)
        }

        /// `height` is the row's own, for the interactive copy whose host reaches below it to make room for tooltips.
        private func content(_ item: Item, interactive: Bool, height: CGFloat? = nil, roomAbove: Bool = false) -> AnyView {
            let view: AnyView = switch item {
            case .header(_, let label, let count): AnyView(DayGroupHeader(label: label, count: count))
            // A reused cell starts a fresh row, so hover state doesn't carry over to another thread.
            case .row(let config) where interactive:
                AnyView(
                    ThreadRow(config: config, interactive: true).id(config.thread.key)
                        .frame(height: height)
                        .frame(maxHeight: .infinity, alignment: roomAbove ? .bottom : .top)
                        .tooltipHost()
                )
            case .row(let config): AnyView(ThreadRow(config: config).id(config.thread.key))
            case .loading: AnyView(LoadingMoreRow())
            }
            return AnyView(view.environment(\.self, environment))
        }

        private func kind(_ item: Item) -> Int {
            switch item {
            case .header: 0
            case .row: 1
            case .loading: 2
            }
        }

        // MARK: NSTableViewDataSource / NSTableViewDelegate

        func numberOfRows(in tableView: NSTableView) -> Int { items.count }

        func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
            let item = items[row]
            if let height = heights[kind(item)] { return height }
            let height = max(1, NSHostingView(rootView: content(item, interactive: false)).fittingSize.height)
            heights[kind(item)] = height
            return height
        }

        func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
            let item = items[row]
            let cell = tableView.makeView(withIdentifier: Self.cell, owner: nil) as? Cell ?? Cell(rootView: AnyView(EmptyView()))
            cell.rootView = content(item, interactive: false)
            cell.isHidden = row == hoverRow
            if row == hoverRow { coveredCell = cell }
            if case .row(let config) = item, let parent, config.index >= parent.threadCount - 20 {
                DispatchQueue.main.async { parent.onNearEnd() }
            }
            return cell
        }

        func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool { false }
    }

    class Cell: NSHostingView<AnyView> {
        required init(rootView: AnyView) {
            super.init(rootView: rootView)
            identifier = Coordinator.cell
            // The table sets the size; measuring the content on every change is wasted work.
            sizingOptions = []
            // Rows never reach under the title bar; tracking the insets would re-lay them out as they scroll past it.
            safeAreaRegions = []
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError() }
    }

    /// The interactive row, reaching past its row so action-bar tooltips fit: below, or above on the last visible row,
    /// where the tooltip host picks the side. That extra room lets clicks and hover through to the rows around it.
    final class HoverCell: Cell {
        private static let tooltipRoom: CGFloat = 40
        private var row = NSRect.zero
        private(set) var roomAbove = false

        /// Returns whether the room changed side, so the content must be rebuilt to match.
        @discardableResult
        func place(over rect: NSRect, visible: NSRect) -> Bool {
            let above = rect.maxY + Self.tooltipRoom > visible.maxY
            let changed = above != roomAbove
            roomAbove = above
            row = rect
            frame = NSRect(
                x: rect.minX, y: above ? rect.minY - Self.tooltipRoom : rect.minY,
                width: rect.width, height: rect.height + Self.tooltipRoom
            )
            return changed
        }

        override func hitTest(_ point: NSPoint) -> NSView? {
            row.contains(point) ? super.hitTest(point) : nil
        }
    }
}

/// Never takes focus: the app's keyboard controller owns arrows, Enter and the rest.
final class ListTableView: NSTableView {
    var onLayout: (() -> Void)?
    var onPointer: ((NSPoint?) -> Void)?
    var onClick: ((NSPoint) -> Void)?
    var isThreadRow: ((Int) -> Bool)?
    private var tracking: NSTrackingArea?

    override var acceptsFirstResponder: Bool { false }

    /// The pointer in table coordinates, when it is over the visible list in the key window.
    var pointer: NSPoint? {
        guard let window, window.isKeyWindow else { return nil }
        return uncovered(window.mouseLocationOutsideOfEventStream)
    }

    /// Tracking areas fire under menus and other overlays too, so the list only takes the pointer where nothing covers it.
    private func uncovered(_ windowPoint: NSPoint) -> NSPoint? {
        let point = convert(windowPoint, from: nil)
        guard visibleRect.contains(point), let frame = window?.contentView?.superview,
              let hit = frame.hitTest(frame.convert(windowPoint, from: nil)), hit.isDescendant(of: self)
        else { return nil }
        return point
    }

    override func layout() {
        super.layout()
        onLayout?()
    }

    /// The pointing hand over rows even while the interactive row is stood aside for a scroll.
    override func resetCursorRects() {
        let rows = rows(in: visibleRect)
        for row in rows.lowerBound..<rows.upperBound where isThreadRow?(row) == true {
            addCursorRect(rect(ofRow: row), cursor: .pointingHand)
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self)
        addTrackingArea(area)
        tracking = area
    }

    override func mouseMoved(with event: NSEvent) { onPointer?(uncovered(event.locationInWindow)) }
    override func mouseEntered(with event: NSEvent) { onPointer?(uncovered(event.locationInWindow)) }
    override func mouseExited(with event: NSEvent) { onPointer?(nil) }

    /// Only reached while the interactive row is stood aside for a scroll; it takes clicks otherwise.
    override func mouseDown(with event: NSEvent) {
        onClick?(convert(event.locationInWindow, from: nil))
    }
}

private struct LoadingMoreRow: View {
    @Environment(\.palette) private var p

    var body: some View {
        Text("Loading more…")
            .font(BoltyFont.mono(11))
            .foregroundStyle(p.ink4)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 22)
            .padding(.vertical, 16)
    }
}
