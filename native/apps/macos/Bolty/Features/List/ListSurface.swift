import BoltyCore
import SwiftUI

/// ListView.svelte: day-grouped rows and the empty state.
struct ListSurface: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @Environment(\.gutter) private var gutter
    @State private var reveal = ThreadTable.Reveal()

    var body: some View {
        let list = app.list
        Group {
            if list.threads.isEmpty && list.loadingInitial {
                // Searches answer fast, so they show nothing while running.
                if (app.search ?? "").isEmpty {
                    InboxLoading(label: "Loading \(app.activeView.label)", contained: true)
                } else {
                    Color.clear
                }
            } else if list.threads.isEmpty, let error = list.loadError {
                EmptyStateView(
                    title: "Couldn’t load mail", message: AppModel.userFacing(error),
                    action: ("Try again", { app.reloadList(reset: true) })
                )
            } else if list.threads.isEmpty {
                let copy = EmptyStateCopy.text(view: app.activeView, search: app.search)
                EmptyStateView(title: copy.title, message: copy.body)
            } else {
                rows(list)
            }
        }
        // Moves made while reading mustn't let the row under the pointer take the cursor off the thread just read.
        .onAppear { app.list.mouseMoved = false }
    }

    private func rows(_ list: ListModel) -> some View {
        ThreadTable(
            items: items(list),
            cursor: list.current?.key,
            pointerCursor: list.cursor == list.pointerCursor,
            reveal: reveal,
            threadCount: list.threads.count,
            rowHeightKey: [app.settings.senderAvatars, app.activeView],
            onNearEnd: { app.loadMore() },
            onClick: { config, inGutter in ThreadRow.click(app, thread: config.thread, index: config.index, inGutter: inGutter) }
        )
        // A view switch starts a fresh table, so the highlight doesn't slide across.
        .id(app.activeView)
        .onChange(of: list.cursor) { _, index in
            // Keyboard moves keep the cursor visible; pointer moves never scroll.
            if list.cursorFromMouse {
                list.cursorFromMouse = false
                return
            }
            guard list.threads.indices.contains(index) else { return }
            reveal = ThreadTable.Reveal(key: list.threads[index].key, id: reveal.id + 1)
        }
    }

    private func items(_ list: ListModel) -> [ThreadTable.Item] {
        var items: [ThreadTable.Item] = []
        items.reserveCapacity(list.threads.count + list.groups.count + 1)
        for group in list.groups {
            items.append(.header(id: group.id, label: group.label, count: group.rows.count))
            for (position, row) in group.rows.enumerated() {
                items.append(.row(ThreadRow.Config(
                    thread: row.thread,
                    index: row.index,
                    isCursor: row.index == list.cursor,
                    selected: list.selection.contains(row.thread.key),
                    selectedAbove: position > 0 && list.selection.contains(group.rows[position - 1].thread.key),
                    selectedBelow: position < group.rows.count - 1 && list.selection.contains(group.rows[position + 1].thread.key),
                    selecting: list.selecting
                )))
            }
        }
        if list.loadingMore { items.append(.loading) }
        return items
    }
}

struct DayGroupHeader: View {
    @Environment(\.palette) private var p
    @Environment(\.gutter) private var gutter
    let label: String
    let count: Int

    var body: some View {
        HStack(spacing: 16) {
            Text(label)
            Spacer()
            Text("\(count)").fontWeight(.regular).monospacedDigit()
        }
        .microLabel(10, tracking: 1.1, color: p.ink4)
        .frame(minHeight: 15)
        .padding(.horizontal, gutter)
        .padding(.top, 28)
        .padding(.bottom, 8)
        .pointerStyle(.default)
    }
}

/// Cursor and selection highlights wrap the row with equal room before the checkbox and after the date.
enum RowHighlight {
    static let radius: CGFloat = 10
    static let padding: CGFloat = 12
    static func checkInset(gutter: CGFloat) -> CGFloat { min(max(gutter * 3 / 7, 12), 72) }
    static func insets(gutter: CGFloat) -> (leading: CGFloat, trailing: CGFloat) {
        (checkInset(gutter: gutter) - padding, gutter - padding)
    }
}

/// ThreadRow.svelte: gutter checkbox · status dots · sender · subject + chips + snippet · date, or actions on hover.
/// DraftRow.svelte: new mail being written, at the top of the inbox. Opens the draft.
/// A draft as a row in the Drafts folder, styled like the inbox's (DraftRow.svelte).
struct DraftRow: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @Environment(\.gutter) private var gutter
    let draft: Draft
    @State private var hovered = false

    private var to: String {
        guard let first = (draft.to + draft.cc + draft.bcc).first else { return "" }
        let parts = recipientParts(recipient: first)
        if app.accounts.contains(where: { $0.email.lowercased() == parts.email.lowercased() }) { return "Me" }
        return parts.fullName.isEmpty ? parts.email : parts.fullName
    }

    /// Queued to send: says so, with when it goes instead of when it was edited.
    private var scheduled: Bool { draft.status == .scheduled && draft.scheduledAt != nil }

    /// What the row starts with: a send can also be held back by a failed attempt that will be
    /// retried, or have been given up on.
    private var label: (text: String, color: Color) {
        if draft.status == .error { return ("Not sent", p.warn) }
        if scheduled { return (draft.lastError == nil ? "Scheduled" : "Waiting to send", p.accent) }
        return ("Draft", p.accent2)
    }

    /// The text up to a signature, on one line.
    private var text: String {
        let body = draft.bodyText.components(separatedBy: "\n--\n").first ?? ""
        return body.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 28) {
            Text("\(Text(label.text).foregroundStyle(label.color))\(to.isEmpty ? "" : " to \(to)")")
                .font(BoltyFont.sans(14, .medium))
                .foregroundStyle(p.ink2)
                .lineLimit(1)
                .frame(width: 190, alignment: .leading)
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Text(draft.subject.isEmpty ? "(no subject)" : draft.subject)
                    .font(BoltyFont.sans(14, .medium)).foregroundStyle(p.ink2).lineLimit(1)
                Text(text).font(BoltyFont.sans(14)).foregroundStyle(p.ink4).lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Text(DateText.list(Date(ms: scheduled ? draft.scheduledAt ?? draft.updatedAt : draft.updatedAt)))
                .microLabel(11, .medium, tracking: 0.45, color: p.ink4)
                .monospacedDigit()
                .lineLimit(1)
                .frame(width: 64, alignment: .trailing)
        }
        .frame(minHeight: 21)
        .padding(.horizontal, gutter)
        .padding(.vertical, 11)
        .background {
            if hovered {
                let inset = RowHighlight.insets(gutter: gutter)
                RoundedRectangle(cornerRadius: RowHighlight.radius).fill(p.bg2)
                    .padding(.leading, inset.leading).padding(.trailing, inset.trailing)
            }
        }
        .contentShape(.rect)
        .onHover { hovered = $0 }
    }
}

struct ThreadRow: View {
    struct Config: Equatable {
        let thread: ThreadSummary
        let index: Int
        let isCursor: Bool
        let selected: Bool
        /// The row above / below is selected too, so the selection block runs on without a corner.
        let selectedAbove: Bool
        let selectedBelow: Bool
        let selecting: Bool
    }

    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @Environment(\.gutter) private var gutter
    let config: Config
    /// Only the row under the pointer takes hover and clicks (ThreadTable): a SwiftUI gesture makes
    /// its host re-lay out on every scroll frame, which across all rows is what made scrolling stutter.
    var interactive = false
    private var thread: ThreadSummary { config.thread }
    private var index: Int { config.index }
    private var isCursor: Bool { config.isCursor }
    private var selected: Bool { config.selected }
    private var selectedAbove: Bool { config.selectedAbove }
    private var selectedBelow: Bool { config.selectedBelow }
    private var selecting: Bool { config.selecting }
    @State private var gutterHover = false
    @State private var hovered = false
    @State private var labelsHovered = false

    private static let actions: [(command: Command, icon: String, label: String)] = [
        (.star, "star", "Star  S"),
        (.snooze, "alarm", "Snooze  H"),
        (.archive, "check", "Archive  E"),
    ]

    @ViewBuilder var body: some View {
        if interactive {
            row
                .contentShape(.rect)
                .onTapGesture { click() }
                .pointerStyle(.link)
                .onContinuousHover { phase in
                    let point: CGPoint? = if case .active(let location) = phase { location } else { nil }
                    let inGutter = point.map { $0.x < gutter } ?? false
                    if gutterHover != inGutter { gutterHover = inGutter }
                    let entered = point != nil && !hovered
                    hovered = point != nil
                    // Any move over the row spends the flag, so a row rebuilt under a still pointer can't take the cursor.
                    let moved = app.list.mouseMoved
                    if point != nil { app.list.mouseMoved = false }
                    guard entered, moved else { return }
                    app.list.pointerCursor = index
                    // Only a real move: an unchanged cursor never clears the flag, and the next key press wouldn't scroll.
                    if app.list.cursor != index {
                        app.list.cursorFromMouse = true
                        app.list.cursor = index
                    }
                }
        } else {
            row
        }
    }

    private var row: some View {
        HStack(alignment: .firstTextBaseline, spacing: 28) {
            sender.frame(width: 190, alignment: .leading)
            subjectLine.frame(maxWidth: .infinity, alignment: .leading)
            Text(DateText.list(thread.date))
                .microLabel(11, .medium, tracking: 0.45, color: p.ink4)
                .monospacedDigit()
                .lineLimit(1)
                .frame(width: 64, alignment: .trailing)
                .opacity(showActions ? 0 : 1)
                .overlay(alignment: .trailing) { if showActions { actionBar } }
        }
        .frame(minHeight: 21)
        .padding(.horizontal, gutter)
        .padding(.vertical, 11)
        .background { if selected { selectionBlock } }
        .overlay(alignment: .leading) { if interactive || selected || selecting { checkGutter } }
    }

    private var sender: some View {
        let unread = thread.unread
        // An unsent reply takes the sender's place, like Superhuman.
        let to = thread.draftTo ?? thread.senderName
        let label = thread.draft
            ? Text("\(Text("Draft").foregroundStyle(p.accent2))\(to.isEmpty ? "" : " to \(to)")")
            : Text(thread.senderName)
        let name = label
            .font(BoltyFont.sans(14, unread ? .semibold : .medium))
            .foregroundStyle(unread ? p.ink : p.ink2)
            .lineLimit(1)
        // The avatar hangs in an overlay so the row's text baseline always comes from the name;
        // a logo image has no baseline and would otherwise lift the name off the subject's line.
        return Group {
            if app.settings.senderAvatars {
                name.frame(minHeight: 22).padding(.leading, 32).overlay(alignment: .leading) { avatars }
            } else {
                name
            }
        }
        .overlay(alignment: .leading) {
            // Status dots hang in the gutter so every name stays aligned.
            HStack(spacing: -3) {
                if thread.starred {
                    // The unread dot overlapping it cuts a 1px gap, whatever the row background.
                    BittenCircle(bite: unread ? CGRect(x: 3, y: -1, width: 9, height: 9) : nil)
                        .fill(p.star).frame(width: 7, height: 7)
                }
                if unread { Circle().fill(p.accent).frame(width: 7, height: 7) }
            }
            .frame(width: 20, alignment: .trailing)
            .offset(x: -32)
        }
    }

    /// Two senders share the one-avatar footprint, so names stay aligned.
    @ViewBuilder private var avatars: some View {
        let senders = thread.senders.prefix(2)
        if senders.count > 1, let back = senders.first, let front = senders.last {
            ZStack {
                SenderAvatar(name: back.fullName, email: back.email, logo: app.logos.image(for: back.email), size: 15)
                    // The front avatar cuts a gap out of the back one, whatever the row background.
                    .clipShape(BittenCircle(bite: CGRect(x: 5.5, y: 5.5, width: 18, height: 18)))
                    .frame(width: 22, height: 22, alignment: .topLeading)
                SenderAvatar(name: front.fullName, email: front.email, logo: app.logos.image(for: front.email), size: 15)
                    .frame(width: 22, height: 22, alignment: .bottomTrailing)
            }
        } else if thread.draftId == nil {
            SenderAvatar(name: thread.senderName, email: thread.sender.email, logo: app.logos.image(for: thread.sender.email))
        }
    }

    /// On the cursor row only, so they sit on its highlight; hidden while multi-selecting (the bulk bar acts then).
    /// Draft rows have nothing to star, snooze or archive.
    private var showActions: Bool { hovered && isCursor && !selecting && thread.draftId == nil }

    private var actionBar: some View {
        HStack(spacing: 0) {
            ForEach(Self.actions, id: \.icon) { action in
                Button {
                    app.list.cursor = index
                    app.run(action.command)
                } label: {
                    Icon(action.command == .star && thread.starred ? "starfilled" : action.icon, size: 16)
                        .frame(width: 28, height: 28)
                        .hoverBackground(p.bg3, radius: 7)
                }
                .buttonStyle(.pressable)
                .hoverTint(action.command == .star && thread.starred ? p.star : p.ink3, action.command == .star && thread.starred ? p.star : p.ink)
                .tooltip(action.label)
            }
        }
        .background(p.bg2)
        .background(alignment: .leading) {
            LinearGradient(colors: [p.bg2.opacity(0), p.bg2], startPoint: .leading, endPoint: .trailing)
                .frame(width: 24)
                .offset(x: -24)
        }
    }

    private var subjectLine: some View {
        let unread = thread.unread
        return SubjectLineLayout(labelsExpanded: labelsHovered) {
            Text(thread.subject.isEmpty && thread.draftId != nil ? "(no subject)" : thread.subject)
                .font(BoltyFont.sans(14, unread ? .semibold : .medium))
                .tracking(-0.1)
                .foregroundStyle(unread ? p.ink : p.ink2)
                .lineLimit(1)
                .layoutValue(key: SubjectLineRole.self, value: .subject)
            Text(thread.snippet)
                .font(BoltyFont.sans(14))
                .foregroundStyle(p.ink4)
                .lineLimit(1)
                .padding(.leading, 12)
                .layoutValue(key: SubjectLineRole.self, value: .snippet)
            if thread.hasAttachments {
                Icon("paperclip", size: 12).foregroundStyle(p.ink4).padding(.leading, 8)
            }
            if !thread.labels.isEmpty {
                // Right-aligned chips, like Linear; hovering gives them the snippet's room.
                let chips = ChipStack {
                    ForEach(Array(thread.labels.enumerated()), id: \.offset) { _, label in LabelChip(label: label) }
                }
                .clipped()
                .compositingGroup()
                .padding(.leading, 12)
                Group {
                    if interactive {
                        chips.onHover { over in withAnimation(.easeOut(duration: 0.15)) { labelsHovered = over } }
                    } else {
                        chips
                    }
                }
                .layoutValue(key: SubjectLineRole.self, value: .labels)
            }
        }
    }


    /// Adjacent selected rows read as one rounded block (RowHighlight's shape).
    private var selectionBlock: some View {
        let inset = RowHighlight.insets(gutter: gutter)
        let r = RowHighlight.radius
        return UnevenRoundedRectangle(
            topLeadingRadius: selectedAbove ? 0 : r,
            bottomLeadingRadius: selectedBelow ? 0 : r,
            bottomTrailingRadius: selectedBelow ? 0 : r,
            topTrailingRadius: selectedAbove ? 0 : r
        )
        .fill(p.accentSoft)
        .padding(.leading, inset.leading)
        .padding(.trailing, inset.trailing)
    }

    private var checkGutter: some View {
        let inset = RowHighlight.checkInset(gutter: gutter)
        return ZStack(alignment: .leading) {
            Color.clear.contentShape(.rect)
            // Built only when shown: every row carrying a hidden one slows scrolling.
            if selected || selecting || gutterHover {
                RoundedRectangle(cornerRadius: 4)
                    .fill(selected ? p.accent : p.panel)
                    .overlay(RoundedRectangle(cornerRadius: 4).strokeBorder(selected ? p.accent : p.line2, lineWidth: 1.5))
                    .overlay { if selected { Icon("check", size: 11).foregroundStyle(.white) } }
                    .frame(width: 15, height: 15)
                    .padding(.leading, inset)
            }
        }
        .frame(width: gutter)
        .onTapGesture { Self.click(app, thread: thread, index: index, inGutter: true) }
        .allowsHitTesting(interactive)
    }

    private func click() { Self.click(app, thread: thread, index: index, inGutter: false) }

    /// Also run by the table for clicks that land while the list scrolls.
    static func click(_ app: AppModel, thread: ThreadSummary, index: Int, inGutter: Bool) {
        let flags = NSEvent.modifierFlags
        if inGutter {
            app.list.toggle(thread.key, index: index)
        } else if flags.contains(.shift) {
            app.list.selectRange(from: app.list.lastAnchor ?? app.list.cursor, to: index)
        } else if flags.contains(.command) || flags.contains(.control) {
            app.list.toggle(thread.key, index: index)
        } else {
            app.list.pointerCursor = index
            app.openThread(at: index)
        }
    }
}

/// A circle with an overlapping one cut out; a path, so no offscreen pass per row like a blend-mode mask.
private struct BittenCircle: Shape {
    var bite: CGRect?

    func path(in rect: CGRect) -> Path {
        let circle = Path(ellipseIn: rect)
        guard let bite else { return circle }
        return circle.subtracting(Path(ellipseIn: bite.offsetBy(dx: rect.minX, dy: rect.minY)))
    }
}

private enum SubjectLineRole: LayoutValueKey {
    enum Role { case fixed, subject, snippet, labels }
    static let defaultValue = Role.fixed
}

/// Subject capped at 46% of the column, label chips at up to 40% (all the room the snippet had while
/// hovered), snippet takes the rest; everything sits on one text baseline.
private struct SubjectLineLayout: Layout {
    var labelsExpanded = false

    /// The snippet's natural size is never needed, and measuring it lays out its whole text.
    private func naturalSizes(_ subviews: Subviews) -> [CGSize] {
        subviews.map { $0[SubjectLineRole.self] == .snippet ? .zero : $0.sizeThatFits(.unspecified) }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        CGSize(width: proposal.width ?? 400, height: naturalSizes(subviews).map(\.height).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var widths = naturalSizes(subviews).map(\.width)
        for (i, view) in subviews.enumerated() where view[SubjectLineRole.self] == .subject {
            widths[i] = min(widths[i], bounds.width * 0.46)
        }
        let fixed = zip(subviews, widths).filter { ![.snippet, .labels].contains($0.0[SubjectLineRole.self]) }.reduce(0) { $0 + $1.1 }
        for (i, view) in subviews.enumerated() where view[SubjectLineRole.self] == .labels {
            widths[i] = min(widths[i], max(0, labelsExpanded ? bounds.width - fixed : bounds.width * 0.4))
        }
        let used = zip(subviews, widths).filter { $0.0[SubjectLineRole.self] != .snippet }.reduce(0) { $0 + $1.1 }
        for (i, view) in subviews.enumerated() where view[SubjectLineRole.self] == .snippet {
            widths[i] = max(0, bounds.width - used)
        }
        let dims = zip(subviews, widths).map { $0.dimensions(in: ProposedViewSize(width: $1, height: nil)) }
        let baseline = dims.map { $0[.firstTextBaseline] }.max() ?? 0
        var x = bounds.minX
        for (i, view) in subviews.enumerated() {
            view.place(
                at: CGPoint(x: x, y: bounds.minY + baseline - dims[i][.firstTextBaseline]),
                proposal: ProposedViewSize(width: widths[i], height: dims[i].height)
            )
            x += widths[i]
        }
    }
}

/// Label chips side by side; short of room, the last keeps its width and the others share what's
/// left equally (none wider than itself), each sliding under the next. Same rule as the web row.
private struct ChipStack: Layout {
    static let gap: CGFloat = 4
    static let minSlot: CGFloat = 28
    static let maxChip: CGFloat = 180
    /// How far a chip reaches under the next; less than any chip's width, so none peeks out past it.
    static let tuck: CGFloat = 24

    private func chipWidths(_ subviews: Subviews) -> [CGFloat] {
        subviews.map { min($0.sizeThatFits(.unspecified).width, Self.maxChip) }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let widths = chipWidths(subviews)
        let natural = widths.reduce(0, +) + Self.gap * CGFloat(max(0, widths.count - 1))
        let height = subviews.map { $0.sizeThatFits(.unspecified).height }.max() ?? 0
        return CGSize(width: min(natural, proposal.width ?? natural), height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let widths = chipWidths(subviews)
        guard let last = widths.last else { return }
        let wanted = widths.dropLast().map { $0 + Self.gap }
        let lastWidth = min(last, max(0, bounds.width - Self.minSlot * CGFloat(wanted.count)))
        var slots = wanted
        var room = bounds.width - lastWidth
        var open = Array(wanted.indices).sorted { wanted[$0] < wanted[$1] }
        while !open.isEmpty {
            let share = room / CGFloat(open.count)
            guard wanted[open[0]] <= share else {
                for i in open { slots[i] = max(share, Self.minSlot) }
                break
            }
            slots[open[0]] = wanted[open[0]]
            room -= wanted[open[0]]
            open.removeFirst()
        }
        var x = bounds.minX
        for (i, view) in subviews.enumerated() {
            let width = i < slots.count ? min(widths[i], slots[i] + Self.tuck) : lastWidth
            view.place(at: CGPoint(x: x, y: bounds.minY), proposal: ProposedViewSize(width: width, height: nil))
            x += i < slots.count ? slots[i] : 0
        }
    }

    func explicitAlignment(of guide: VerticalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGFloat? {
        guard guide == .firstTextBaseline, let first = subviews.first else { return nil }
        return bounds.minY + first.dimensions(in: .unspecified)[.firstTextBaseline]
    }
}

private struct LabelChip: View {
    @Environment(\.palette) private var p
    let label: ThreadLabel

    // Tinted with the label's own colour, opaque so a chip sliding under the next stays hidden;
    // each cuts a gap out of the one it covers, whatever the row background.
    var body: some View {
        let tint = label.color.flatMap(Color.init(hexString:)) ?? p.ink4
        Text(label.name)
            .font(BoltyFont.sans(12, .medium))
            .foregroundStyle(p.ink.mix(with: tint, by: 0.7, in: .perceptual))
            .lineLimit(1)
            .padding(.horizontal, 8)
            .padding(.vertical, 2)
            .background(p.bg.mix(with: tint, by: 0.16, in: .perceptual), in: .capsule)
            .background { Capsule().inset(by: -2).blendMode(.destinationOut) }
    }
}

/// Monogram for the sender, tinted by a stable hash so the same sender always looks the same.
struct SenderAvatar: View {
    @Environment(\.palette) private var p
    let name: String
    /// Picks the tint.
    let email: String
    var logo: CGImage?
    var size: CGFloat = 22

    private static let tints: [UInt32] = [0x6E8BD6, 0x5FA37A, 0xC98A4B, 0xB76E9E, 0x5E9FB0, 0x9C7FD1, 0xC0705F, 0x7F9A4E]

    var body: some View {
        let initial = name.first { $0.isLetter || $0.isNumber }.map { String($0).uppercased() } ?? "?"
        let hash = email.trimmingCharacters(in: .whitespaces).lowercased().unicodeScalars.reduce(UInt32(5381)) { ($0 &* 33) &+ $1.value }
        if let logo {
            Image(decorative: logo, scale: 1)
                .resizable()
                .interpolation(.high)
                .scaledToFill()
                .frame(width: size, height: size)
                .clipShape(.circle)
                .transition(.opacity)
        } else {
            Text(initial)
            .font(BoltyFont.sans(size * 0.48, .semibold))
            .foregroundStyle(.white)
            .frame(width: size, height: size)
            .background(Color(hex: Self.tints[Int(hash % UInt32(Self.tints.count))]).opacity(p.dark ? 0.85 : 1), in: .circle)
        }
    }
}
