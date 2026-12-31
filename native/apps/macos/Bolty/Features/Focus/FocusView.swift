import AppKit
import BoltyCore
import QuickLook
import SwiftUI

/// FocusView.svelte: the thread read as a page, sticky subject, inline reply, hint bar.
struct FocusView: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    let model: FocusModel
    @State private var metrics = PageScrollMetrics()
    /// Gives up waiting for layout so a slow body never blanks the reader.
    @State private var waitedOut = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack(alignment: .topLeading) {
            if let detail = model.detail {
                VStack(spacing: 0) {
                    PageTitle(title: detail.thread.subject.isEmpty ? "(no subject)" : detail.thread.subject, metrics: metrics)
                    ScrollViewReader { proxy in
                        ScrollView {
                            let open = model.openIds
                            let trashed = Set(detail.trashedMessageIds)
                            let folds = model.folds(open: open)
                            VStack(spacing: 0) {
                                LazyVStack(spacing: 0) {
                                    ForEach(detail.messages.enumerated().map { (index: $0, message: $1, id: model.rowId($1.id)) }, id: \.id) { index, message, _ in
                                        let isOpen = open.contains(message.id)
                                        let prevOpen = index > 0 && open.contains(detail.messages[index - 1].id)
                                        if folds.hidden.contains(index) {
                                            if let count = folds.starts[index] {
                                                FoldDivider(count: count) { model.showAll = true }
                                                    .padding(.top, 2)
                                            }
                                        } else {
                                        Group {
                                            if !isOpen && trashed.contains(message.id) {
                                                TrashNotice { model.toggle(message.id) }
                                            } else if !isOpen {
                                                CollapsedMessage(message: message) { model.toggle(message.id) }
                                            } else {
                                                MessageArticle(
                                                    model: model, message: message, emailBody: model.bodies[message.id],
                                                    headerLine: index < detail.headerLines.count ? detail.headerLines[index] : "",
                                                    // The newest message always stays open; only earlier ones collapse.
                                                    onToggle: message.id != detail.openMessageIds.last ? { model.toggle(message.id) } : nil
                                                )
                                                // On a light email page the card's header reads in the light palette.
                                                .environment(\.palette, model.bodies[message.id]?.lightCanvas == true ? .light : p)
                                            }
                                        }
                                        .padding(.top, index == 0 ? 0 : isOpen || prevOpen ? 12 : 2)
                                        }
                                    }
                                }
                                if let composer = replyComposer {
                                    ComposerCard(model: composer, inline: true).padding(.top, 12).id(Self.composerId)
                                }
                            }
                            .frame(maxWidth: 680)
                            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { app.reader?.width = $0 - 56 }
                            // Reveal once bodies are laid out, so the page appears at its final height.
                            .opacity(laidOut(detail) || waitedOut ? 1 : 0)
                            .padding(.top, 12)
                            .padding(.horizontal, 32)
                            .padding(.bottom, 96)
                            .frame(maxWidth: .infinity)
                            .tracksPageContent($metrics)
                        }
                        .tracksPageScroll($metrics)
                        .scrollIndicators(.automatic)
                        // A thread opens on its newest message once the bodies above it are laid out.
                        .onChange(of: laidOut(detail) || waitedOut ? model.key : nil, initial: true) { _, key in
                            guard key != nil, replyComposer == nil, detail.messages.count > 1,
                                  let newest = detail.openMessageIds.last else { return }
                            proxy.scrollTo(model.rowId(newest), anchor: .top)
                        }
                        .task(id: model.find.current) { await showMatch(model.find.current, proxy) }
                        // A reply takes its composer's place as it's sent.
                        .onChange(of: laidOut(detail) ? detail.messages.last(where: \.isSending)?.id : nil) { _, id in
                            if let id { proxy.scrollTo(id, anchor: .top) }
                        }
                        // Waits for the same layout, or a reply opened from the list scrolls an unsized page.
                        .onChange(of: laidOut(detail) || waitedOut ? replyComposer?.threadKey : nil, initial: true) { _, key in
                            guard key != nil else { return }
                            withAnimation(reduceMotion ? nil : .easeOut(duration: 0.25)) {
                                proxy.scrollTo(Self.composerId, anchor: .bottom)
                            }
                        }
                    }
                    // Each thread gets its own scroll view, so it never opens at the last thread's offset.
                    .id(model.key)
                }
            }

            PageBackButton(label: "Back to list", hint: "Back to list  Esc", action: app.backToList)

            if let thread = model.detail?.thread {
                toolbar(thread)
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .padding(.trailing, 40)
                    .padding(.top, 10)
            }

            if app.composer == nil {
                hintBar
            }

            if model.find.isOpen {
                FindBar(find: model.find)
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .padding(.trailing, 40)
                    .padding(.top, 56)
            }

            HoveredLink(model: model)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(p.bg)
        .task(id: model.key) {
            waitedOut = false
            try? await Task.sleep(for: .milliseconds(400))
            waitedOut = true
        }
    }

    private static let composerId = "composer"

    /// Grouped like the keyboard: done · triage · destroy (FocusView.svelte `toolbar`).
    private static let toolbarGroups: [[(command: Command, icon: String, label: String)]] = [
        [(.archive, "archive", "Archive  E")],
        [(.markUnread, "mailunread", "Mark unread  U"), (.star, "star", "Star  S"), (.snooze, "alarm", "Snooze  H")],
        [(.trash, "trash", "Trash  #")],
    ]

    private func toolbar(_ thread: ThreadSummary) -> some View {
        HStack(spacing: 4) {
            ForEach(Array(Self.toolbarGroups.enumerated()), id: \.offset) { index, group in
                if index > 0 { Rectangle().fill(p.line2).frame(width: 1, height: 16).padding(.horizontal, 6) }
                ForEach(group, id: \.icon) { action in
                    let starred = action.command == .star && thread.starred
                    Button { app.run(action.command) } label: {
                        Icon(starred ? "starfilled" : action.icon, size: 17)
                            .frame(width: 32, height: 32)
                            .hoverBackground(p.bg3, radius: 8)
                    }
                    .buttonStyle(.pressable)
                    .hoverTint(starred ? p.star : p.ink3, starred ? p.star : p.ink)
                    .tooltip(action.label)
                }
            }
        }
    }

    /// A reply or forward to this thread, shown under its last message.
    private var replyComposer: ComposerModel? {
        guard let composer = app.composer, composer.threadKey == model.key else { return nil }
        return composer
    }

    private func laidOut(_ detail: ThreadDetail) -> Bool {
        let open = model.openIds
        return detail.messages.allSatisfy { !open.contains($0.id) || (model.bodies[$0.id]?.height ?? 0) > 0 }
    }

    /// Scrolls to the find bar's current match, again while emails above it are still sizing.
    private func showMatch(_ match: ThreadFind.Match?, _ proxy: ScrollViewProxy) async {
        for (id, body) in model.bodies where body.search != nil { await body.markMatch(id == match?.id ? match?.index : nil) }
        guard let match, let body = model.bodies[match.id] else { return }
        var steady = 0
        for _ in 0..<50 where steady < 4 {
            guard !Task.isCancelled, let detail = model.detail else { return }
            if body.webView.enclosingScrollView == nil {
                proxy.scrollTo(model.rowId(match.id), anchor: .top)
                steady = 0
            } else {
                let inPlace = await body.revealMatch(match.index)
                steady = inPlace && laidOut(detail) ? steady + 1 : 0
            }
            try? await Task.sleep(for: .milliseconds(40))
        }
    }

    private var hintBar: some View {
        VStack {
            Spacer()
            HStack(spacing: 24) {
                ForEach(Self.hints, id: \.1) { keys, label in
                    HStack(spacing: 8) {
                        HStack(spacing: 3) { ForEach(keys, id: \.self) { KeyCap(char: $0) } }
                        Text(label)
                    }
                }
            }
            .font(BoltyFont.sans(12.5))
            .foregroundStyle(p.ink4)
            .frame(maxWidth: .infinity)
            .padding(.bottom, 10)
            .frame(height: 52, alignment: .bottom)
            .background {
                // Eased fade and a blur that ramps in with it, so text doesn't band behind the hints.
                ZStack {
                    Rectangle().fill(.ultraThinMaterial).mask(Self.easedFade(.white))
                    Self.easedFade(p.bg)
                }
            }
            .allowsHitTesting(false)
        }
    }

    private static func easedFade(_ color: Color) -> LinearGradient {
        let alphas: [Double] = [0, 0.013, 0.049, 0.104, 0.175, 0.259, 0.352, 0.45, 0.55, 0.648, 0.741, 0.825, 0.896, 0.951, 0.987, 1]
        let stops = alphas.enumerated().map { i, a in
            Gradient.Stop(color: color.opacity(a), location: Double(i) / 15 * 0.46)
        }
        return LinearGradient(stops: stops, startPoint: .top, endPoint: .bottom)
    }

    private static let hints = [
        (["r"], "reply"), (["e"], "archive"), (["#"], "trash"), (["h"], "snooze"), (["j", "k"], "next / prev"), (["esc"], "back"),
    ]
}

/// Its own view, so moving over links doesn't redraw the thread.
private struct HoveredLink: View {
    let model: FocusModel

    var body: some View { LinkStatus(url: model.hoveredLink) }
}

/// A read, older message folded to one line; clicking expands it.
private struct CollapsedMessage: View {
    @Environment(\.palette) private var p
    let message: Message
    let action: () -> Void

    var body: some View {
        let parts = message.fromParts
        Button(action: action) {
            HStack(alignment: .firstTextBaseline, spacing: 16) {
                Text(parts.fullName.isEmpty ? parts.email : parts.fullName)
                    .font(BoltyFont.sans(15, .semibold))
                    .foregroundStyle(p.ink2)
                    .lineLimit(1)
                    .frame(width: 128, alignment: .leading)
                Text(message.snippet)
                    .font(BoltyFont.sans(15))
                    .foregroundStyle(p.ink3)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(DateText.message(message))
                    .microLabel(12, .medium, tracking: 0.6, color: p.ink4)
                    .fixedSize()
            }
            .padding(.horizontal, 28)
            .padding(.vertical, 10)
            .hoverBackground(p.bg2, radius: 8)
            .contentShape(.rect)
        }
        .buttonStyle(.clickable)
        .tooltip("Show message")
    }
}

/// Stands in for a run of collapsed messages; clicking shows them all.
private struct FoldDivider: View {
    @Environment(\.palette) private var p
    let count: Int
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 16) {
                Rectangle().fill(hovering ? p.line2 : p.line).frame(height: 1)
                Text("Show \(count) more messages")
                    .font(BoltyFont.sans(13, .medium))
                    .foregroundStyle(hovering ? p.ink2 : p.ink4)
                    .fixedSize()
                Rectangle().fill(hovering ? p.line2 : p.line).frame(height: 1)
            }
            .padding(.horizontal, 28)
            .padding(.vertical, 10)
            .contentShape(.rect)
            .onHover { hovering = $0 }
            .animation(reduceMotion ? nil : .easeOut(duration: 0.1), value: hovering)
        }
        .buttonStyle(.pressable)
    }

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
}

/// A trashed message in an otherwise live thread.
private struct TrashNotice: View {
    @Environment(\.palette) private var p
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text("This message was moved to Trash. \(Text("Show message.").foregroundStyle(p.accent))")
                .font(BoltyFont.sans(15))
                .foregroundStyle(p.ink4)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 28)
                .padding(.vertical, 10)
                .contentShape(.rect)
        }
        .buttonStyle(.clickable)
    }
}

private struct MessageArticle: View {
    @Environment(\.palette) private var p
    let model: FocusModel
    let message: Message
    let emailBody: EmailBody?
    /// "Me to Alex & Eric" from the core.
    let headerLine: String
    /// Collapses the message from its header; nil for the newest message, which stays open.
    let onToggle: (() -> Void)?
    @Environment(AppModel.self) private var app

    var body: some View {
        let parts = message.fromParts
        let shown = model.headersShown.contains(message.id)
        let views = model.detail?.views.first { $0.messageId == message.id }
        let blocked = emailBody?.trackers.joined(separator: ", ") ?? ""
        VStack(alignment: .leading, spacing: 0) {
            // The whole header row collapses the message; the chevron only shows its details.
            HStack(alignment: .center, spacing: 8) {
                Text(headerLine.isEmpty ? (parts.fullName.isEmpty ? parts.email : parts.fullName) : headerLine)
                    .font(BoltyFont.sans(15, .semibold))
                    .foregroundStyle(p.ink)
                    .lineLimit(1)
                    .textSelection(.enabled)
                    // Selectable text keeps clicks from the row's own tap.
                    .simultaneousGesture(TapGesture().onEnded { onToggle?() })
                Button { model.toggleHeader(message.id) } label: {
                    Icon("chevron", size: 13)
                        .rotationEffect(.degrees(shown ? -90 : 90))
                        .frame(width: 24, height: 24)
                        .hoverBackground(p.bg3, radius: 4)
                }
                .buttonStyle(.pressable)
                .hoverTint(p.ink4, p.ink)
                .tooltip(shown ? "Hide details" : "Show details")
                Spacer(minLength: 12)
                if let views {
                    HStack(spacing: 6) {
                        Icon("view", size: 14)
                        Text(views.count > 0 ? "Viewed" : "Not viewed").font(BoltyFont.sans(12, .medium))
                    }
                    .foregroundStyle(views.count > 0 ? p.ink2 : p.ink4)
                    .fixedSize()
                    .tooltip(DateText.views(views, limit: 20))
                }
                if !blocked.isEmpty {
                    Icon("shield", size: 14).foregroundStyle(p.ink4)
                        .tooltip("Blocked tracking by \(blocked)")
                        .accessibilityLabel("Blocked tracking by \(blocked)")
                }
                Text(DateText.message(message))
                    .microLabel(12, .medium, tracking: 0.6, color: p.ink4)
                    .fixedSize()
                    .textSelection(.enabled)
                    // The system's selection colour hides text this dim.
                    .tint(p.accentSoft.mix(with: p.accent, by: 0.35))
                    .simultaneousGesture(TapGesture().onEnded { onToggle?() })
                // Replies answer the thread's newest message, so only it gets the arrows.
                if onToggle == nil {
                    HStack(spacing: 0) {
                        replyButton(.reply, icon: "reply", label: "Reply  R")
                        replyButton(.forward, icon: "forward", label: "Forward  F")
                    }
                    .padding(.trailing, -6)
                }
            }
            .padding(.horizontal, 28)
            .padding(.top, 14)
            .contentShape(.rect)
            .onTapGesture { onToggle?() }
            .pointerStyle(onToggle == nil ? nil : .link)

            if shown {
                Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 4) {
                    detailRow("From", message.from)
                    if !message.to.isEmpty { detailRow("To", message.to.joined(separator: ", ")) }
                    if !message.cc.isEmpty { detailRow("Cc", message.cc.joined(separator: ", ")) }
                    if !message.bcc.isEmpty { detailRow("Bcc", message.bcc.joined(separator: ", ")) }
                    if !message.replyTo.isEmpty, message.replyTo != [message.from] {
                        detailRow("Reply to", message.replyTo.joined(separator: ", "))
                    }
                    detailRow("Date", DateText.full(Date(ms: message.receivedAt)))
                    if let views { detailRow("Views", DateText.views(views)) }
                    if !blocked.isEmpty { detailRow("Blocked", blocked) }
                }
                .font(BoltyFont.sans(14))
                .lineSpacing(4)
                .padding(.horizontal, 28)
                .padding(.top, 8)
                .padding(.bottom, 4)
            }

            Group {
                if let emailBody {
                    EmailBodyView(
                        body: emailBody,
                        onDownloadError: { app.showToast(AppModel.Toast(message: $0)) },
                        onMailto: { app.compose(mailto: $0, from: message.accountId) },
                        onHoverLink: { [weak model] in model?.hoveredLink = $0 }
                    ).frame(height: emailBody.height > 0 ? emailBody.height : 80)
                } else {
                    Color.clear.frame(height: 80)
                }
            }
            // Inset outside the web view: an email's own body background would paint over in-document padding.
            .padding(.horizontal, 28)
            .padding(.top, 12)
            .padding(.bottom, 20)

            let files = message.attachments.filter { !$0.inline }
            if !files.isEmpty {
                AttachmentRow(model: model, files: files)
                    .padding(.horizontal, 28)
                    .padding(.top, 4)
                    .padding(.bottom, 20)
            }
        }
        .background(emailBody?.lightCanvas == true ? Color.white : p.bg2)
        .clipShape(.rect(cornerRadius: 12))
    }

    private func replyButton(_ command: Command, icon: String, label: String) -> some View {
        Button { app.run(command) } label: {
            Icon(icon, size: 15)
                .frame(width: 28, height: 28)
                .hoverBackground(p.bg3, radius: 7)
        }
        .buttonStyle(.pressable)
        .hoverTint(p.ink4, p.ink)
        .tooltip(label)
    }

    private func detailRow(_ label: String, _ value: String) -> some View {
        GridRow(alignment: .firstTextBaseline) {
            Text(label).foregroundStyle(p.ink4).frame(width: 56, alignment: .leading)
            Text(value).foregroundStyle(p.ink2).textSelection(.enabled)
        }
    }
}

/// A message's files: a click previews one in Quick Look, whose arrows move through the rest, and the
/// button next to it downloads (AttachmentPreview.svelte).
private struct AttachmentRow: View {
    @Environment(AppModel.self) private var app
    let model: FocusModel
    let files: [Attachment]
    @State private var shown: URL?
    /// Files ready to show, by attachment id.
    @State private var ready: [String: URL] = [:]
    @State private var opening: String?

    var body: some View {
        FlowLayout(spacing: 10) {
            ForEach(files, id: \.id) { file in
                AttachmentChip(model: model, attachment: file, opening: opening == file.id) {
                    Task { await preview(file) }
                }
            }
        }
        .quickLookPreview($shown, in: files.compactMap { ready[$0.id] })
    }

    private func preview(_ file: Attachment) async {
        opening = file.id
        do {
            let url = try await load(file)
            // Another file was clicked while this one loaded.
            guard opening == file.id else { return }
            opening = nil
            shown = url
        } catch {
            guard opening == file.id else { return }
            opening = nil
            app.showToast(AppModel.Toast(message: "Couldn’t open attachment: \(AppModel.userFacing(error.localizedDescription))"))
            return
        }
        for other in files where other.attachmentId != nil { _ = try? await load(other) }
    }

    private func load(_ file: Attachment) async throws -> URL {
        if let url = ready[file.id], FileManager.default.fileExists(atPath: url.path) { return url }
        let data = try await model.attachmentData(file)
        let url = try await Task.detached { try Downloads.writePreview(data, named: file.filename) }.value
        ready[file.id] = url
        return url
    }
}

private struct AttachmentChip: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    let model: FocusModel
    let attachment: Attachment
    let opening: Bool
    let preview: () -> Void

    var body: some View {
        HStack(spacing: 0) {
            Button(action: preview) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(attachment.filename).font(BoltyFont.sans(13)).foregroundStyle(p.ink2).lineLimit(1).truncationMode(.middle)
                    Text("\(DateText.size(attachment.size)) · \(ext)").font(BoltyFont.sans(11.5)).foregroundStyle(p.ink4).fixedSize()
                }
                .opacity(opening ? 0.5 : 1)
                .padding(.leading, 14)
                .padding(.trailing, 10)
                .padding(.vertical, 8)
                .hoverBackground(p.bg3, radius: 0)
            }
            .buttonStyle(.clickable)
            Rectangle().fill(p.line).frame(width: 1)
            Button { Task { await download() } } label: {
                Icon("download", size: 14)
                    .frame(width: 35)
                    .frame(maxHeight: .infinity)
                    .hoverBackground(p.bg3, radius: 0)
            }
            .buttonStyle(.clickable)
            .hoverTint(p.ink4, p.ink)
            .tooltip("Download")
            .accessibilityLabel("Download \(attachment.filename)")
        }
        .fixedSize(horizontal: false, vertical: true)
        .background(p.bg2)
        .clipShape(.rect(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(p.line))
        .disabled(attachment.attachmentId == nil)
    }

    private var ext: String {
        let e = (attachment.filename as NSString).pathExtension
        return e.isEmpty ? "FILE" : e.uppercased()
    }

    private func download() async {
        do {
            let data = try await model.attachmentData(attachment)
            guard let destination = await Downloads.chooseSaveURL(
                named: attachment.filename,
                mimeType: attachment.mimeType,
                fallback: "attachment",
                in: NSApp.keyWindow
            ) else { return }
            try await Task.detached { try data.write(to: destination, options: .atomic) }.value
        } catch {
            app.showToast(AppModel.Toast(message: "Couldn’t save attachment: \(AppModel.userFacing(error.localizedDescription))"))
        }
    }
}

/// Wrapping row layout (`flex flex-wrap`).
struct FlowLayout: Layout {
    var spacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let rows = arrange(proposal.width ?? .infinity, subviews)
        return CGSize(width: rows.map(\.width).max() ?? 0, height: rows.reduce(0) { $0 + $1.height } + spacing * CGFloat(max(rows.count - 1, 0)))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in arrange(bounds.width, subviews) {
            var x = bounds.minX
            for index in row.items {
                let size = subviews[index].sizeThatFits(.unspecified)
                subviews[index].place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(size))
                x += size.width + spacing
            }
            y += row.height + spacing
        }
    }

    private func arrange(_ width: CGFloat, _ subviews: Subviews) -> [(items: [Int], width: CGFloat, height: CGFloat)] {
        var rows: [(items: [Int], width: CGFloat, height: CGFloat)] = []
        var current: (items: [Int], width: CGFloat, height: CGFloat) = ([], 0, 0)
        for index in subviews.indices {
            let size = subviews[index].sizeThatFits(.unspecified)
            let needed = current.items.isEmpty ? size.width : current.width + spacing + size.width
            if needed > width, !current.items.isEmpty {
                rows.append(current)
                current = ([index], size.width, size.height)
            } else {
                current = (current.items + [index], needed, max(current.height, size.height))
            }
        }
        if !current.items.isEmpty { rows.append(current) }
        return rows
    }
}
