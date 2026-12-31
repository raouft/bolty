import AppKit
import BoltyCore
import Observation

/// Finds text in every email of the open thread, opening the collapsed ones that have it (thread-find.svelte.ts).
@MainActor
@Observable
final class ThreadFind {
    struct Match: Equatable {
        let id: String
        /// Among that email's matches.
        let index: Int
        let search: EmailBody.Search
    }

    private(set) var isOpen = false
    /// Bumped to put the keyboard in the field.
    private(set) var focusRequests = 0
    var query = "" {
        didSet { if oldValue != query { queryChanged() } }
    }
    /// Collapsed or not, the emails with the text.
    private(set) var found: Set<String> = []
    private var search: EmailBody.Search?
    private var at = 0
    private var texts: [String: EmailBody.PlainText] = [:]
    /// Emails with the text that still need a web view.
    private var unopened: Set<String> = []
    @ObservationIgnored var fieldFocused = false
    /// The reply the keyboard came from, and goes back to.
    @ObservationIgnored weak var returnTo: NSView?
    @ObservationIgnored weak var model: FocusModel?
    @ObservationIgnored private var typing: Task<Void, Never>?
    @ObservationIgnored private var indexing: Task<Void, Never>?

    func open() {
        focusRequests += 1
        guard !isOpen else { return }
        isOpen = true
        index()
    }

    func close() {
        guard isOpen else { return }
        isOpen = false
        typing?.cancel()
        indexing?.cancel()
        model?.keepOpen(found)
        found = []
        unopened = []
        search = nil
        texts = [:]
        mark()
        query = ""
    }

    /// The thread's emails or their web views changed.
    func refresh() {
        guard isOpen else { return }
        index()
        mark()
    }

    /// Closed by hand, so left out until the next search.
    func drop(_ id: String) {
        found.remove(id)
        mark()
    }

    var total: Int { bodies.reduce(0) { $0 + ($1.body.matches?.count ?? 0) } }

    /// From 0; -1 when nothing matches.
    var position: Int { min(at, total - 1) }

    /// Every email with the text has been searched, so "No results" is final.
    var settled: Bool {
        search != nil && !texts.isEmpty && unopened.isEmpty && bodies.count == found.count && bodies.allSatisfy { $0.body.matches?.search == search }
    }

    var current: Match? {
        var left = position
        guard left >= 0 else { return nil }
        for (id, body) in bodies {
            guard let matches = body.matches else { continue }
            if left < matches.count { return Match(id: id, index: left, search: matches.search) }
            left -= matches.count
        }
        return nil
    }

    func step(_ direction: Int) {
        if total > 0 { at = (position + direction + total) % total }
    }

    /// The found emails with a web view, in the thread's order.
    private var bodies: [(id: String, body: EmailBody)] {
        guard let model, let detail = model.detail else { return [] }
        return detail.messages.compactMap { message in
            guard found.contains(message.id), let body = model.bodies[message.id] else { return nil }
            return (message.id, body)
        }
    }

    private func queryChanged() {
        guard isOpen else { return }
        at = 0
        run()
    }

    /// Reads the text of emails not read yet; deleted ones count only once opened.
    private func index() {
        guard let model, let detail = model.detail else { return }
        let missing = detail.messages.filter { !detail.trashedMessageIds.contains($0.id) && texts[$0.id] == nil }
        guard !missing.isEmpty else { return }
        indexing?.cancel()
        indexing = Task {
            let read = await model.plainTexts(of: missing)
            guard !Task.isCancelled else { return }
            texts.merge(read) { _, new in new }
            run()
        }
    }

    /// Marks emails that have a web view right away; making one for each of the rest waits for a pause in typing.
    private func run() {
        typing?.cancel()
        unopened = []
        let needle = Self.compact(query)
        guard !needle.isEmpty else {
            search = nil
            found = []
            return mark()
        }
        // Replies repeat what they answer, so folded quotes are searched only when nothing else has the text.
        let has = { (text: String) in text.range(of: needle, options: .literal) != nil }
        var ids = texts.filter { has($1.text) }.map(\.key)
        let quotes = ids.isEmpty && !texts.isEmpty
        if quotes { ids = texts.filter { has($1.all) }.map(\.key) }
        search = EmailBody.Search(query: query, quotes: quotes)
        found = Set(ids.filter { found.contains($0) || model?.bodies[$0] != nil })
        unopened = Set(ids).subtracting(found)
        mark()
        guard !unopened.isEmpty else { return }
        typing = Task {
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled else { return }
            found.formUnion(unopened)
            for message in model?.detail?.messages ?? [] where unopened.contains(message.id) { model?.loadBody(message.id) }
            unopened = []
        }
    }

    private func mark() {
        // The first email's first match is the current one, so it's painted as that from the start.
        let first = at == 0 ? bodies.first?.id : nil
        for (id, body) in model?.bodies ?? [:] { body.find(found.contains(id) ? search : nil, marking: id == first ? 0 : nil) }
    }

    /// find-in-email.ts `compact`: without accents, case, invisible characters or spaces.
    private static func compact(_ value: String) -> String {
        var scalars = String.UnicodeScalarView()
        for scalar in value.decomposedStringWithCanonicalMapping.unicodeScalars where !scalar.properties.isWhitespace {
            switch scalar.properties.generalCategory {
            case .nonspacingMark, .spacingMark, .enclosingMark, .format: continue
            default: scalars.append(scalar)
            }
        }
        return String(scalars).lowercased()
    }
}

extension AppModel {
    func openFind() {
        guard let find = focus?.find else { return }
        openMenu = nil
        if !find.isOpen { find.returnTo = NSApp.keyWindow?.firstResponder as? PlaceholderTextView }
        if !find.fieldFocused { awaitField() }
        find.open()
    }

    func closeFind() {
        guard let find = focus?.find else { return }
        let hadKeyboard = find.fieldFocused
        find.close()
        guard hadKeyboard else { return }
        if let reply = find.returnTo, let window = reply.window { window.makeFirstResponder(reply) } else { Self.resignTextFocus() }
    }
}
