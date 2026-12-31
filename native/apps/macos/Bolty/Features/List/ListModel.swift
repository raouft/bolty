import BoltyCore
import Foundation
import Observation
import SwiftUI

/// Thread list for the active view: day-grouped rows, keyboard cursor and multi-select
/// (workspace/selection.svelte.ts semantics).
@MainActor
@Observable
final class ListModel {
    private(set) var threads: [ThreadSummary] = [] {
        didSet {
            groups = DayGrouping.group(threads)
            indexByKey = Dictionary(threads.enumerated().map { ($1.key, $0) }, uniquingKeysWith: { a, _ in a })
            clampCursor()
            if oldValue.isEmpty, !threads.isEmpty { onCursorMove?() }
        }
    }
    private(set) var groups: [ThreadGroup] = []
    private(set) var loadingInitial = true
    private(set) var loadingMore = false
    private(set) var hasMore = false
    private(set) var loadError: String?
    @ObservationIgnored var onLoadError: ((String) -> Void)?

    var cursor = 0 {
        didSet { if cursor != oldValue { onCursorMove?() } }
    }
    @ObservationIgnored var onCursorMove: (() -> Void)?
    private(set) var selection: Set<ThreadKey> = []
    private(set) var lastAnchor: Int?
    /// The row ⇧J/⇧K started from, by thread: a sync can move or drop rows under an index.
    private var shiftAnchor: ThreadKey?
    private var baseSelection: Set<ThreadKey>?

    /// Set when the cursor moved under the pointer, so the list doesn't scroll to it.
    var cursorFromMouse = false
    /// Hover only moves the cursor after a real pointer move, not when rows scroll under it.
    var mouseMoved = false
    /// The row the pointer last put the cursor on. The highlight snaps there and only glides
    /// for keyboard moves, so hovering doesn't trail behind the mouse (ListView.svelte `glide`).
    var pointerCursor = -1

    @ObservationIgnored private var indexByKey: [ThreadKey: Int] = [:]
    @ObservationIgnored private var nextCursor: ThreadCursor?
    @ObservationIgnored private var generation = 0
    @ObservationIgnored private var reloadTask: Task<Void, Never>?
    /// Until then, a reload that brings rows back (undo) animates them in.
    @ObservationIgnored private var restoreUntil = Date.distantPast
    private static let rowAnimation = Animation.timingCurve(0.23, 1, 0.32, 1, duration: 0.2)
    private static let pageSize: UInt32 = 100

    var current: ThreadSummary? { threads.indices.contains(cursor) ? threads[cursor] : nil }
    var selecting: Bool { !selection.isEmpty }

    // MARK: Loading

    func reset(core: BoltyCore?, view: ViewId, search: String?, accountIds: [String]) {
        threads = []
        cursor = 0
        clearSelection()
        loadingInitial = true
        load(core: core, view: view, search: search, accountIds: accountIds, limit: Self.pageSize, replace: true)
    }

    /// Re-reads everything loaded after a store change; keys are stable so the cursor holds.
    /// A list that had reached its end also takes in older mail the engine fetched from Gmail.
    func scheduleReload(core: BoltyCore?, view: ViewId, search: String?, accountIds: [String]) {
        reloadTask?.cancel()
        reloadTask = Task {
            try? await Task.sleep(for: .milliseconds(60))
            guard !Task.isCancelled else { return }
            let loaded = UInt32(threads.count) + (hasMore ? 0 : Self.pageSize)
            load(
                core: core, view: view, search: search, accountIds: accountIds,
                limit: max(loaded, Self.pageSize), replace: true
            )
        }
    }

    func loadMore(core: BoltyCore?, view: ViewId, search: String?, accountIds: [String]) {
        guard hasMore, !loadingMore else { return }
        loadingMore = true
        load(core: core, view: view, search: search, accountIds: accountIds, limit: Self.pageSize, replace: false)
    }

    private func load(core: BoltyCore?, view: ViewId, search: String?, accountIds: [String], limit: UInt32, replace: Bool) {
        guard let core else { return }
        generation += 1
        let gen = generation
        let query = ThreadQuery(
            accountIds: accountIds,
            mailbox: view.mailbox,
            filter: view.filter,
            query: search,
            limit: limit,
            cursor: replace ? nil : nextCursor
        )
        Task {
            let page: ThreadPage
            do {
                page = try await core.threads(query: query)
            } catch {
                guard gen == generation else { return }
                loadingInitial = false
                loadingMore = false
                loadError = error.localizedDescription
                onLoadError?(error.localizedDescription)
                return
            }
            guard gen == generation else { return }
            loadingInitial = false
            loadingMore = false
            loadError = nil
            let currentKey = current?.key
            if replace, Date() < restoreUntil, page.threads.contains(where: { indexByKey[$0.key] == nil }) {
                restoreUntil = .distantPast
                animateRows { threads = page.threads }
            } else {
                threads = replace ? page.threads : threads + page.threads
            }
            nextCursor = page.nextCursor
            hasMore = page.nextCursor != nil
            // Keep the cursor on the same thread when it survived; otherwise the row that slid up.
            if replace, let currentKey, let index = indexByKey[currentKey] { cursor = index }
            let valid = Set(threads.map(\.key))
            if !selection.isSubset(of: valid) { selection.formIntersection(valid) }
        }
    }

    /// Removed rows vanish while the rest slide up (ListView.svelte `.rows-animating`); reloads stay instant.
    func remove(_ keys: Set<ThreadKey>) {
        animateRows { threads.removeAll { keys.contains($0.key) } }
    }

    /// Undo restores rows through the store-change reload, which lands shortly after.
    func expectRestoredRows() {
        restoreUntil = Date().addingTimeInterval(2)
    }

    private func animateRows(_ change: () -> Void) {
        let reduceMotion = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        withAnimation(reduceMotion ? nil : Self.rowAnimation, change)
    }

    /// Rows leaving the view vanish before the core round-trip; flags flip in place.
    func applyOptimistic(_ keys: Set<ThreadKey>, action: ThreadAction, view: ViewId) {
        if leavesView(action: action, view: view) { remove(keys) }
        switch action {
        case .star, .unstar, .markRead, .markUnread:
            threads = threads.map { thread in
                guard keys.contains(thread.key) else { return thread }
                var t = thread
                switch action {
                case .star: t.starred = true
                case .unstar: t.starred = false
                case .markRead: t.unread = false
                default: t.unread = true
                }
                return t
            }
        default:
            break
        }
    }

    private func clampCursor() {
        cursor = threads.isEmpty ? 0 : min(max(cursor, 0), threads.count - 1)
    }

    // MARK: Selection

    func toggle(_ key: ThreadKey, index: Int?) {
        resetShift()
        if selection.contains(key) { selection.remove(key) } else { selection.insert(key) }
        if let index { lastAnchor = index }
    }

    func selectRange(from: Int, to: Int) {
        resetShift()
        let (lo, hi) = from <= to ? (from, to) : (to, from)
        for i in lo...hi where threads.indices.contains(i) { selection.insert(threads[i].key) }
    }

    /// ⇧J/⇧K: recomputed from the first extend's snapshot so stepping back shrinks.
    func extend(_ direction: Int) {
        guard !threads.isEmpty else { return }
        let next = min(max(cursor + direction, 0), threads.count - 1)
        // A new run, or one whose first row has left the list, starts here.
        let start = min(max(cursor, 0), threads.count - 1)
        let anchored = shiftAnchor.flatMap { key in threads.firstIndex { $0.key == key } }
        if anchored == nil || baseSelection == nil {
            shiftAnchor = threads[start].key
            baseSelection = selection
        }
        var result = baseSelection ?? []
        let anchor = anchored ?? start
        let (lo, hi) = anchor <= next ? (anchor, next) : (next, anchor)
        for i in lo...hi { result.insert(threads[i].key) }
        selection = result
        cursor = next
    }

    func selectAll() {
        resetShift()
        selection = Set(threads.map(\.key))
    }

    func invertSelection() {
        resetShift()
        selection = Set(threads.map(\.key).filter { !selection.contains($0) })
    }

    func selectSameSender(as thread: ThreadSummary) {
        resetShift()
        for t in threads where t.senderKey == thread.senderKey { selection.insert(t.key) }
    }

    func clearSelection() {
        resetShift()
        lastAnchor = nil
        selection = []
    }

    private func resetShift() {
        shiftAnchor = nil
        baseSelection = nil
    }
}
