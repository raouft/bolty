import BoltyCore
import Observation
import SwiftUI

/// Contact suggestions for the recipient line being typed (RecipientInput.svelte). One per composer; `KeyboardController` drives it with ↑/↓, Return/Tab and Esc while it's open.
@MainActor
@Observable
final class RecipientSuggestions {
    enum Field { case to, cc, bcc }

    private(set) var field: Field?
    private(set) var contacts: [Contact] = []
    private(set) var query = ""
    var active = 0
    private var dismissed = false
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var accept: ((Contact) -> Void)?

    var isOpen: Bool { field != nil && !dismissed && !contacts.isEmpty }

    /// Looks up `query`, leaving out who `line` already has; `accept` writes a chosen contact back.
    func typed(_ query: String, line: String, in field: Field, core: BoltyCore?, accept: @escaping (Contact) -> Void) {
        self.field = field
        self.accept = accept
        dismissed = false
        task?.cancel()
        self.query = query.trimmingCharacters(in: .whitespaces)
        guard !self.query.isEmpty, let core else {
            contacts = []
            return
        }
        let query = self.query
        task = Task {
            try? await Task.sleep(for: .milliseconds(80))
            guard !Task.isCancelled, let list = try? await core.searchContacts(query: query, limit: 6),
                  !Task.isCancelled else { return }
            let taken = Set(splitRecipients(value: line).map { recipientParts(recipient: $0).email.lowercased() })
            contacts = list.filter { !taken.contains($0.email.lowercased()) }
            active = 0
        }
    }

    /// Shows a fixed list, such as the accounts From can switch to.
    func left(_ field: Field) {
        guard self.field == field else { return }
        task?.cancel()
        self.field = nil
        contacts = []
    }

    func move(_ step: Int) {
        guard !contacts.isEmpty else { return }
        active = (active + step + contacts.count) % contacts.count
    }

    func acceptActive() {
        if contacts.indices.contains(active) { choose(contacts[active]) }
    }

    func choose(_ contact: Contact) {
        accept?(contact)
        contacts = []
    }

    func dismiss() { dismissed = true }
}

/// A recipient line: chosen addresses as chips, then the one being typed, with contact suggestions.
/// The text stays "A <a@x>, b@y, typing".
struct RecipientField: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    let field: RecipientSuggestions.Field
    @Binding var text: String
    let suggestions: RecipientSuggestions
    var prompt = ""
    var focused = false
    var focusChanged: (Bool) -> Void = { _ in }
    var tab: (() -> Void)?
    var backtab: (() -> Void)?
    var register: (NSTextView) -> Void = { _ in }
    @State private var editing = false
    /// The address being typed; `text` ends with it.
    @State private var typing = ""
    @State private var textView: NSTextView?

    private var committed: String {
        guard !typing.isEmpty, text.hasSuffix(typing) else { return text }
        return String(text.dropLast(typing.count)).trimmingCharacters(in: CharacterSet(charactersIn: ", "))
    }

    var body: some View {
        let chips = splitRecipients(value: committed)
        ChipLine {
            ForEach(Array(chips.enumerated()), id: \.offset) { index, recipient in
                let parts = recipientParts(recipient: recipient)
                // A bare address shows as itself, not a name guessed from it.
                Chip(label: recipient.contains("<") && !parts.fullName.isEmpty ? parts.fullName : parts.email, remove: { remove(index) })
                    .tooltip(recipient)
                    .onTapGesture(count: 2) { edit(index) }
            }
            PlainTextField(
                text: Binding(get: { typing }, set: { type($0) }), placeholder: chips.isEmpty ? prompt : "",
                font: BoltyFont.nsSans(15), color: NSColor(p.ink), placeholderColor: NSColor(p.ink4), focused: focused,
                focusChanged: { isFocused in
                    editing = isFocused
                    if !isFocused {
                        suggestions.left(field)
                        commit()
                    }
                    focusChanged(isFocused)
                },
                tab: { commit(); tab?() },
                backtab: { commit(); backtab?() },
                submit: { commit() },
                deleteEmpty: { if !chips.isEmpty { remove(chips.count - 1) } },
                register: { view in
                    textView = view
                    register(view)
                }
            )
        }
        .anchorPreference(key: RecipientSuggestionsKey.self, value: .bounds) { anchor in
            suggestions.isOpen && suggestions.field == field ? anchor : nil
        }
        .contentShape(.rect)
        .onTapGesture { focusChanged(true) }
        // A value changed elsewhere (a reloaded draft) has nothing half-typed.
        .onChange(of: text) { if !typing.isEmpty, !text.hasSuffix(typing) { typing = "" } }
        .onChange(of: typing) {
            guard editing else { return }
            suggestions.typed(typing, line: text, in: field, core: app.core) { contact in
                let line = join(committed, contact.name.isEmpty ? contact.email : "\(contact.name) <\(contact.email)>")
                typing = ""
                text = line
            }
        }
    }

    private func join(_ parts: String...) -> String {
        parts.filter { !$0.isEmpty }.joined(separator: ", ")
    }

    /// `;` as `,`, and where the last separator is, both outside quoted names.
    private func separators(_ text: String) -> (text: String, last: String.Index?) {
        var quoted = false
        var out = ""
        var last: String.Index?
        for char in text {
            if char == "\"" { quoted.toggle() }
            let separator = !quoted && (char == "," || char == ";")
            if separator { last = out.endIndex }
            out.append(separator ? "," : char)
        }
        return (out, last)
    }

    private func type(_ typed: String) {
        var head = committed
        var (tail, last) = separators(typed)
        if let last {
            if tail[..<last].contains("@") {
                // A pasted "a@x, b@y" chips all but what follows the last separator.
                head = join(head, tail[..<last].trimmingCharacters(in: .whitespaces))
                tail = String(tail[tail.index(after: last)...].drop { $0 == " " })
            } else if tail.index(after: last) == tail.endIndex {
                // A separator typed after something that isn't an address yet.
                tail.removeLast()
            }
        }
        typing = tail
        text = join(head, tail)
    }

    /// Turns what's typed into a chip, when it's an address.
    private func commit() {
        guard typing.contains("@") else { return }
        let line = join(committed, typing.trimmingCharacters(in: .whitespaces))
        typing = ""
        text = line
        suggestions.left(field)
    }

    /// Double-clicked: the chip turns back into its text, selected, for fixing or retyping.
    private func edit(_ index: Int) {
        var rest = splitRecipients(value: committed)
        let recipient = rest.remove(at: index)
        text = (rest + [typing, recipient]).filter { !$0.isEmpty }.joined(separator: ", ")
        typing = recipient
        focusChanged(true)
        DispatchQueue.main.async { textView?.selectAll(nil) }
    }

    private func remove(_ index: Int) {
        var rest = splitRecipients(value: committed)
        rest.remove(at: index)
        text = (rest + [typing]).filter { !$0.isEmpty }.joined(separator: ", ")
        focusChanged(true)
    }
}

/// A chosen recipient or account, like RecipientInput.svelte's chips.
struct Chip<Leading: View>: View {
    @Environment(\.palette) private var p
    let label: String
    var leading: Leading
    var remove: (() -> Void)?

    init(label: String, @ViewBuilder leading: () -> Leading = { EmptyView() }, remove: (() -> Void)? = nil) {
        self.label = label
        self.leading = leading()
        self.remove = remove
    }

    var body: some View {
        HStack(spacing: 4) {
            leading.padding(.trailing, 4)
            Text(label).font(BoltyFont.sans(14)).foregroundStyle(p.ink).lineLimit(1).truncationMode(.tail)
            if let remove {
                Button(action: remove) {
                    Icon("close", size: 10).frame(width: 20, height: 20).contentShape(.rect)
                }
                .buttonStyle(.clickable)
                .hoverTint(p.ink4, p.ink)
                .hoverBackground(p.line, radius: 4)
            }
        }
        .padding(.leading, Leading.self == EmptyView.self ? 10 : 8)
        .padding(.trailing, remove == nil ? 8 : 4)
        .frame(height: 28)
        .frame(maxWidth: 260, alignment: .leading)
        .fixedSize()
        .background(p.bg3, in: .rect(cornerRadius: 7))
    }
}

/// Chips in rows, with the last view (the text field) filling what's left of its row.
struct ChipLine: Layout {
    var spacing: CGFloat = 6
    var fieldWidth: CGFloat = 120
    var rowHeight: CGFloat = 28

    private struct Row {
        var items: [(index: Int, x: CGFloat, width: CGFloat)] = []
        var y: CGFloat = 0
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 400
        let rows = arrange(width, subviews)
        return CGSize(width: width, height: (rows.last?.y ?? 0) + rowHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for row in arrange(bounds.width, subviews) {
            for item in row.items {
                subviews[item.index].place(
                    at: CGPoint(x: bounds.minX + item.x, y: bounds.minY + row.y + rowHeight / 2), anchor: .leading,
                    proposal: ProposedViewSize(width: item.width, height: nil)
                )
            }
        }
    }

    private func arrange(_ width: CGFloat, _ subviews: Subviews) -> [Row] {
        var rows: [Row] = []
        var row = Row()
        var x: CGFloat = 0
        for index in subviews.indices {
            let isField = index == subviews.count - 1
            var size = isField ? fieldWidth : min(subviews[index].sizeThatFits(.unspecified).width, width)
            if !row.items.isEmpty, x + size > width {
                rows.append(row)
                row = Row(y: row.y + rowHeight + spacing)
                x = 0
            }
            if isField { size = max(fieldWidth, width - x) }
            row.items.append((index, x, size))
            x += size + spacing
        }
        rows.append(row)
        return rows
    }
}

struct RecipientSuggestionsKey: PreferenceKey {
    static var defaultValue: Anchor<CGRect>? { nil }
    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) {
        value = value ?? nextValue()
    }
}

extension View {
    /// Draws the open suggestion list under its field, above the rest of the composer.
    func recipientSuggestionsHost(_ suggestions: RecipientSuggestions) -> some View {
        overlayPreferenceValue(RecipientSuggestionsKey.self) { anchor in
            if let anchor {
                GeometryReader { proxy in
                    let rect = proxy[anchor]
                    SuggestionList(suggestions: suggestions)
                        .padding(.top, rect.maxY + 8)
                        .padding(.leading, rect.minX)
                }
            }
        }
    }
}

private struct SuggestionList: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    let suggestions: RecipientSuggestions

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            ForEach(Array(suggestions.contacts.enumerated()), id: \.element.email) { index, contact in
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    if !contact.name.isEmpty {
                        Text(contact.name).font(BoltyFont.sans(13, .medium)).foregroundStyle(p.ink).lineLimit(1).layoutPriority(1)
                    }
                    Text(contact.email).font(BoltyFont.sans(13)).foregroundStyle(p.ink4).lineLimit(1)
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(index == suggestions.active ? p.bg3 : .clear, in: .rect(cornerRadius: 7))
                .contentShape(.rect)
                .onHover { if $0 { suggestions.active = index } }
                .onTapGesture { suggestions.choose(contact) }
                .pointerStyle(.link)
            }
        }
        .padding(6)
        .frame(width: 340)
        .fixedSize(horizontal: false, vertical: true)
        .background(p.bg2, in: .rect(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(p.line2))
        .compositingGroup()
        .shadow(color: Palette.shadow.opacity(0.16), radius: 20, y: 16)
    }
}
