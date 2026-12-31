import BoltyCore
import Observation
import SwiftUI

/// SearchView.svelte state; the keyboard controller drives ↑↓ ↵ Esc while the field is focused.
@MainActor
@Observable
final class SearchModel {
    var query = "" {
        didSet { if oldValue != query { queryChanged() } }
    }
    /// -1: Return searches the typed text.
    var index = -1
    private(set) var contacts: [Contact] = []
    private(set) var recents: [String] = []
    @ObservationIgnored private var contactsTask: Task<Void, Never>?
    @ObservationIgnored weak var app: AppModel?
    var fieldFocused = false

    /// Suggestions cover the results until the typed query is the one that ran.
    var editing: Bool {
        guard let search = app?.search else { return true }
        return query.trimmingCharacters(in: .whitespaces) != search
    }

    var shownRecents: [String] {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        return Array(recents.filter { q.isEmpty || $0.lowercased().contains(q) }.prefix(6))
    }

    /// The query each row searches for, in display order.
    var rows: [String] { contacts.map { "from:\($0.email)" } + shownRecents }

    func open(query initial: String) {
        query = initial
        queryChanged()
        Task { recents = (try? await app?.core?.recentSearches()) ?? [] }
    }

    private func queryChanged() {
        index = -1
        contactsTask?.cancel()
        let value = query.trimmingCharacters(in: .whitespaces)
        guard !value.isEmpty, let core = app?.core else {
            contacts = []
            return
        }
        contactsTask = Task {
            try? await Task.sleep(for: .milliseconds(80))
            guard !Task.isCancelled, let list = try? await core.searchContacts(query: value, limit: 4),
                  !Task.isCancelled else { return }
            contacts = list
        }
    }
}

extension AppModel {
    /// Searches all mail and remembers the query for the search screen's recent list.
    func runSearch(_ query: String) {
        let value = query.trimmingCharacters(in: .whitespaces)
        guard !value.isEmpty else { return }
        searchModel.query = value
        Self.resignTextFocus()
        if let core { Task { try? await core.rememberSearch(query: value) } }
        selectView(.all, search: value)
    }

    /// ✕ and Esc: leave the results for the inbox, or just close an unused search.
    func closeSearch() {
        if search != nil { selectView(.inbox) } else { searchOpen = false }
    }
}

/// SearchView.svelte header: takes the top bar's place while search is open, results list below it.
struct SearchBar: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @FocusState private var focused: Bool

    var body: some View {
        @Bindable var model = app.searchModel
        // Icon and text line up with the suggestion rows' clock and text below.
        HStack(spacing: 10) {
            Icon("search", size: 18).foregroundStyle(p.ink4)
            TextField("", text: $model.query, prompt: Text("Search").foregroundStyle(p.ink4))
                .textFieldStyle(.plain)
                .font(BoltyFont.sans(20))
                .foregroundStyle(p.ink)
                .tint(p.ink)
                .focused($focused)
            Button { app.closeSearch() } label: {
                Icon("close", size: 16)
                    .frame(width: 32, height: 32)
                    .hoverBackground(p.bg3, radius: 8)
            }
            .buttonStyle(.pressable)
            .hoverTint(p.ink3, p.ink)
            .tooltip("Close  Esc")
        }
        .padding(.leading, 38)
        .padding(.trailing, 40)
        .frame(height: 52)
        .background {
            p.bg.gesture(WindowDragGesture()).allowsWindowActivationEvents(true)
        }
        .overlay(alignment: .bottom) { p.line.frame(height: 1) }
        .zIndex(10)
        .onChange(of: focused) { model.fieldFocused = focused }
        .onChange(of: app.searchFocus) { focused = true }
        // Returning to results from a thread leaves the cursor in the list.
        .task {
            guard app.search == nil else { return }
            try? await Task.sleep(for: .milliseconds(30))
            focused = true
        }
        .onDisappear { model.fieldFocused = false }
    }
}

/// Sender suggestions and recent searches, over the list while the query is being edited.
/// Confined to the content column so the account rail stays reachable (SearchView.svelte offsets by the rail width).
struct SearchSuggestions: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p

    var body: some View {
        let model = app.searchModel
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                let typed = model.query.trimmingCharacters(in: .whitespaces)
                if !typed.isEmpty {
                    row(-1, model: model) {
                        HStack(spacing: 12) {
                            Icon("search", size: 14).foregroundStyle(p.ink4)
                            Text("Search all mail for “\(typed)”").font(BoltyFont.sans(14)).foregroundStyle(p.ink2).lineLimit(1)
                        }
                    }
                }
                ForEach(Array(model.contacts.enumerated()), id: \.element.email) { i, contact in
                    row(i, model: model) {
                        HStack(alignment: .firstTextBaseline, spacing: 12) {
                            Text(contact.name).font(BoltyFont.sans(14, .medium)).foregroundStyle(p.ink)
                                .lineLimit(1).fixedSize()
                            Text(contact.email).font(BoltyFont.sans(13)).foregroundStyle(p.ink4).lineLimit(1)
                        }
                    }
                }
                let recents = model.shownRecents
                if !model.contacts.isEmpty && !recents.isEmpty {
                    Divider().overlay(p.line).padding(.horizontal, 40).padding(.vertical, 12)
                }
                ForEach(Array(recents.enumerated()), id: \.element) { j, recent in
                    row(model.contacts.count + j, model: model) {
                        HStack(spacing: 12) {
                            Icon("clock", size: 14).foregroundStyle(p.ink4)
                            Text(recent).font(BoltyFont.sans(14)).foregroundStyle(p.ink2).lineLimit(1)
                        }
                    }
                }
            }
            .padding(.vertical, 12)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(p.bg)
    }

    private func row(_ index: Int, model: SearchModel, @ViewBuilder content: () -> some View) -> some View {
        content()
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 40)
            .padding(.vertical, 10)
            .background(model.index == index ? p.bg2 : .clear)
            .contentShape(.rect)
            .onHover { if $0 { model.index = index } }
            .onTapGesture { app.runSearch(model.rows.indices.contains(index) ? model.rows[index] : model.query) }
            .pointerStyle(.link)
    }
}
