import BoltyCore
import Foundation
import Observation

@MainActor
@Observable
final class FocusModel {
    let key: ThreadKey
    private(set) var detail: ThreadDetail?
    /// Message id → its prepared body, shared with the reader cache.
    private(set) var bodies: [String: EmailBody] = [:]
    let find = ThreadFind()
    private var sentAs: [String: String] = [:]
    /// Fixed when the thread opens, so marking it read doesn't collapse what you're reading
    /// (FocusView.svelte `openIds`); clicks flip a message.
    private var initialOpen: Set<String>?
    private var toggled: Set<String> = []
    /// Messages showing From/To/Cc/Date in full.
    private(set) var headersShown: Set<String> = []
    /// Reveals the collapsed runs `folds` hides.
    var showAll = false
    /// The address of the link under the pointer.
    var hoveredLink: String?
    private let reader: ReaderCache
    private var markedRead = false
    private let onUnread: (ThreadKey) -> Void
    private let onLoadFailed: (ThreadKey, Error) -> Void

    init(
        key: ThreadKey, reader: ReaderCache, onUnread: @escaping (ThreadKey) -> Void,
        onLoadFailed: @escaping (ThreadKey, Error) -> Void
    ) {
        self.key = key
        self.reader = reader
        self.onUnread = onUnread
        self.onLoadFailed = onLoadFailed
        find.model = self
        if let entry = reader.entry(key) { apply(entry) }
        if detail == nil || reader.isStale(key) { Task { await load() } }
    }

    private func load() async {
        do {
            guard let entry = try await reader.load(key) else { return }
            apply(entry)
        } catch {
            if detail == nil { onLoadFailed(key, error) }
        }
    }

    /// Messages shown expanded; the newest is always open, including one that arrives while reading.
    var openIds: Set<String> {
        guard let detail else { return [] }
        var open = (initialOpen ?? Set(detail.openMessageIds)).symmetricDifference(toggled).union(find.found)
        if let newest = detail.openMessageIds.last { open.insert(newest) }
        return open
    }

    /// What a message's row is known by: a sent reply keeps the one it had while going out.
    func rowId(_ id: String) -> String { sentAs[id] ?? id }

    var newestBody: EmailBody? { detail?.openMessageIds.last.flatMap { bodies[$0] } }

    /// Runs of two or more collapsed messages after the first fold behind one "Show N more messages"
    /// line (message-folds.svelte.ts `folds`): run start index → its length, and every index hidden.
    func folds(open: Set<String>) -> (starts: [Int: Int], hidden: Set<Int>) {
        guard let messages = detail?.messages, !showAll else { return ([:], []) }
        var starts: [Int: Int] = [:]
        var hidden: Set<Int> = []
        var start: Int?
        for i in 1...max(messages.count, 1) {
            if i < messages.count && !open.contains(messages[i].id) {
                if start == nil { start = i }
                continue
            }
            if let s = start, i - s >= 2 {
                starts[s] = i - s
                hidden.formUnion(s..<i)
            }
            start = nil
        }
        return (starts, hidden)
    }

    func toggle(_ id: String) {
        if find.found.contains(id) {
            find.drop(id)
            if isCollapsed(id) { return }
        }
        if toggled.contains(id) { toggled.remove(id) } else { toggled.insert(id) }
        loadBody(id)
    }

    /// Whether only the find bar holds it open.
    private func isCollapsed(_ id: String) -> Bool { initialOpen?.contains(id) == toggled.contains(id) }

    /// Emails the find bar opened stay open once it closes.
    func keepOpen(_ ids: Set<String>) {
        for id in ids where isCollapsed(id) {
            if toggled.contains(id) { toggled.remove(id) } else { toggled.insert(id) }
        }
    }

    func loadBody(_ id: String) {
        guard bodies[id] == nil, let message = detail?.messages.first(where: { $0.id == id }) else { return }
        Task {
            let body = await reader.body(for: message, key: key)
            bodies[id] = body
            find.refresh()
        }
    }

    /// Text to test a search against, by message id.
    func plainTexts(of messages: [Message]) async -> [String: EmailBody.PlainText] {
        guard let body = newestBody else { return [:] }
        let documents = await reader.documents(messages)
        return await body.plainTexts(documents)
    }

    func toggleHeader(_ id: String) {
        if headersShown.contains(id) { headersShown.remove(id) } else { headersShown.insert(id) }
    }

    private func apply(_ entry: ReaderCache.Entry) {
        if initialOpen == nil { initialOpen = Set(entry.detail.openMessageIds) }
        detail = entry.detail
        sentAs = entry.sentAs
        // Keeps bodies of messages expanded here that a reload didn't prepare.
        bodies = entry.bodies.merging(bodies) { new, _ in new }
        if entry.detail.thread.unread && !markedRead {
            markedRead = true
            onUnread(key)
        }
        find.refresh()
    }

    func refreshIfShowing(accountId: String, threadIds: [String]) {
        guard accountId == key.accountId, threadIds.contains(key.threadId) else { return }
        Task { await load() }
    }

    func attachmentData(_ attachment: Attachment) async throws -> Data {
        try await reader.attachmentData(attachment)
    }
}
