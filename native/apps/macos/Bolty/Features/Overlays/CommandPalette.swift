import AppKit
import BoltyCore
import Observation
import SwiftUI

struct PaletteAction: Identifiable, Equatable {
    let id: String
    let label: String
    let group: String
    var keywords = ""
    var detail: String?
    var shortcut: [String]?
    /// Shows a checkmark (labels already on the thread).
    var checked = false
    /// Shared command to run; entries without one (accounts, search, threads) are handled by id.
    var command: Command?
}

/// CommandPalette.svelte state; the keyboard controller drives ↑↓ ↵ Esc.
@MainActor
@Observable
final class PaletteModel {
    var query = "" {
        didSet { if oldValue != query { queryChanged() } }
    }
    private(set) var index = 0
    /// Bumped when the list should bring the highlighted row into view.
    private(set) var scrolls = 0
    /// The view's identity, so one reopened while it still fades out is new and takes the keyboard.
    private(set) var openings = 0
    @ObservationIgnored private var pointer = NSEvent.mouseLocation
    private(set) var remote: [PaletteAction] = []
    private(set) var searching = false
    @ObservationIgnored private var searchTask: Task<Void, Never>?
    @ObservationIgnored weak var app: AppModel?
    /// Off for pickers, which only filter their own rows.
    @ObservationIgnored private let searchesMail: Bool

    init(searchesMail: Bool = true) {
        self.searchesMail = searchesMail
    }

    /// The arrow keys: the list follows.
    func move(to index: Int) {
        self.index = index
        scrolls += 1
    }

    /// The pointer: only once it really moves, so a list opening or scrolling under a resting one keeps
    /// its highlight, and never scrolling the row it points at.
    func point(at index: Int) {
        let location = NSEvent.mouseLocation
        guard location != pointer else { return }
        pointer = location
        if self.index != index { self.index = index }
    }

    func reset() {
        openings += 1
        pointer = NSEvent.mouseLocation
        query = ""
        index = 0
        remote = []
        searching = false
    }

    func filtered(_ actions: [PaletteAction]) -> [PaletteAction] {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        guard !q.isEmpty else { return actions }
        let matches = actions.filter { "\($0.label) \($0.keywords) \($0.group)".lowercased().contains(q) }
        // Within each group, a row whose name matches comes before one that only matches by keyword.
        let groups = matches.reduce(into: [String]()) { if !$0.contains($1.group) { $0.append($1.group) } }
        return groups.flatMap { group in
            let rows = matches.filter { $0.group == group }
            return rows.filter { $0.label.lowercased().contains(q) } + rows.filter { !$0.label.lowercased().contains(q) }
        } + remote
    }

    private func queryChanged() {
        move(to: 0)
        remote = []
        searching = false
        searchTask?.cancel()
        let value = query.trimmingCharacters(in: .whitespaces)
        guard searchesMail, value.count >= 2, let core = app?.core, app?.hasAccounts == true else { return }
        searching = true
        searchTask = Task {
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled else { return }
            let page = try? await core.threads(query: ThreadQuery(
                accountIds: [], mailbox: "all", filter: ThreadFilter(unread: nil, starred: nil, hasAttachments: nil),
                query: value, limit: 8, cursor: nil
            ))
            guard !Task.isCancelled else { return }
            searching = false
            let encoded = value.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? value
            remote = [PaletteAction(id: "search:\(encoded)", label: "Search all mail for “\(value)”", group: "Search")]
                + (page?.threads ?? []).map {
                    PaletteAction(
                        id: "thread:\($0.accountId)\u{1F}\($0.id)",
                        label: $0.subject.isEmpty ? "(no subject)" : $0.subject,
                        group: "Mail",
                        keywords: $0.snippet,
                        detail: $0.snippet
                    )
                }
        }
    }
}

/// Dark palette panel, identical in both themes. The label picker reuses it.
struct CommandPalette: View {
    let model: PaletteModel
    let actions: [PaletteAction]
    var title: (icon: String, text: String)?
    var placeholder = "Type a command, jump to a thread, or search…"
    var hints = ["↑↓ choose", "↵ run", "commands, senders, subjects"]
    let onRun: (PaletteAction) -> Void
    let onClose: () -> Void
    @FocusState private var focused: Bool

    private static let bg = Color(hex: 0x2A2D32)
    private static let text = Color(hex: 0xF4F4F2)
    private static let dim = Color.white.opacity(0.45)
    /// How far down the window it sits.
    static let top: CGFloat = 0.14

    var body: some View {
        @Bindable var model = model
        let actions = model.filtered(actions)
        GeometryReader { geo in
            ZStack(alignment: .top) {
                Color(hex: 0x0E1014, opacity: 0.45)
                    // Past the window's edges, so they never show while the whole view scales in.
                    .padding(-100)
                    .contentShape(.rect)
                    .onTapGesture { onClose() }
                VStack(spacing: 0) {
                    if let title {
                        HStack(spacing: 10) {
                            Icon(title.icon, size: 16)
                            Text(title.text).font(BoltyFont.sans(14))
                        }
                        .foregroundStyle(Color.white.opacity(0.55))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 22)
                        .padding(.top, 18)
                    }
                    TextField("", text: $model.query, prompt: Text(placeholder).foregroundStyle(Color.white.opacity(0.4)))
                        .textFieldStyle(.plain)
                        .font(BoltyFont.sans(18))
                        .foregroundStyle(Self.text)
                        .tint(Self.text)
                        .focused($focused)
                        .padding(.horizontal, 22)
                        .padding(.vertical, 18)
                    Self.rule
                    results(actions, model: model, maxHeight: min(440, geo.size.height * 0.58))
                    Self.rule
                    HStack(spacing: 18) {
                        ForEach(hints, id: \.self) { Text($0) }
                    }
                    .font(BoltyFont.sans(13))
                    .foregroundStyle(Self.dim)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 22)
                    .padding(.vertical, 12)
                }
                .frame(width: min(680, geo.size.width - 32))
                .background(Self.bg, in: .rect(cornerRadius: 16))
                .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(Color.white.opacity(0.1)))
                .compositingGroup()
                .shadow(color: Color(hex: 0x080A0E, opacity: 0.55), radius: 35, y: 24)
                .padding(.top, geo.size.height * Self.top)
            }
        }
        .environment(\.colorScheme, .dark)
        // Focusing on the next runloop turn sticks, and is soon enough to catch keys typed right after the shortcut.
        .onAppear { DispatchQueue.main.async { focused = true } }
    }

    /// Not a Divider, whose own line showed through brighter than this.
    private static var rule: some View { Rectangle().fill(Color.white.opacity(0.08)).frame(height: 1) }

    private func results(_ actions: [PaletteAction], model: PaletteModel, maxHeight: CGFloat) -> some View {
        let groups = actions.reduce(into: [(String, [(Int, PaletteAction)])]()) { acc, action in
            let index = acc.reduce(0) { $0 + $1.1.count }
            if let i = acc.firstIndex(where: { $0.0 == action.group }) {
                acc[i].1.append((index, action))
            } else {
                acc.append((action.group, [(index, action)]))
            }
        }
        return ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(groups, id: \.0) { group, items in
                        if !group.isEmpty {
                            Text(group).font(BoltyFont.sans(13, .medium)).foregroundStyle(Self.dim).lineLimit(1)
                                .padding(.horizontal, 14).padding(.top, group == groups.first?.0 ? 8 : 16).padding(.bottom, 6)
                        }
                        ForEach(items, id: \.1.id) { flatIndex, action in
                            row(action, active: flatIndex == model.index)
                                .id(flatIndex)
                                .onContinuousHover { if case .active = $0 { model.point(at: flatIndex) } }
                                .onTapGesture { onRun(action) }
                                .pointerStyle(.link)
                        }
                    }
                    if actions.isEmpty {
                        Text(model.searching ? "Searching…" : "No matches")
                            .font(BoltyFont.sans(14)).foregroundStyle(Self.dim)
                            .frame(maxWidth: .infinity).padding(24)
                    }
                }
                .padding(.horizontal, 8)
            }
            // Margins, not padding, so a row the arrows scroll to keeps clear of the edge.
            .contentMargins(.vertical, 8, for: .scrollContent)
            .scrollIndicators(.never)
            .frame(maxHeight: maxHeight)
            .fixedSize(horizontal: false, vertical: true)
            .onChange(of: model.scrolls) {
                // The first row brings its heading along.
                proxy.scrollTo(model.index, anchor: model.index == 0 ? .bottom : nil)
            }
        }
    }

    private func row(_ action: PaletteAction, active: Bool) -> some View {
        HStack(spacing: 12) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Text(action.label).font(BoltyFont.sans(16, .medium)).foregroundStyle(Self.text).lineLimit(1)
                    .layoutPriority(1)
                if let detail = action.detail {
                    Text(detail).font(BoltyFont.sans(14)).foregroundStyle(Self.dim).lineLimit(1)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if action.checked {
                Icon("check", size: 16).foregroundStyle(Self.text)
            }
            if let shortcut = action.shortcut {
                HStack(spacing: 4) {
                    ForEach(Array(shortcut.enumerated()), id: \.offset) { _, key in
                        Text(key).font(BoltyFont.sans(13, .medium)).textCase(.uppercase).foregroundStyle(Color.white.opacity(0.6))
                            .padding(.horizontal, 6)
                            .frame(minWidth: 22, minHeight: 22)
                            .background(Color.white.opacity(0.07), in: .rect(cornerRadius: 6))
                    }
                }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .frame(minHeight: 40)
        .background(active ? Color.white.opacity(0.09) : .clear, in: .rect(cornerRadius: 10))
        .contentShape(.rect)
    }
}
