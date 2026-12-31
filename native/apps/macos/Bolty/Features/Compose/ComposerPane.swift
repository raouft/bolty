import AppKit
import BoltyCore
import SwiftUI
import UniformTypeIdentifiers

/// ComposerPane.svelte: the new-message page, laid out like the reader with the draft card in the thread's place.
struct ComposerPane: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @Bindable var model: ComposerModel

    var body: some View {
        ZStack(alignment: .topLeading) {
            VStack(spacing: 0) {
                Text(model.subject.isEmpty ? "New message" : model.subject)
                    .font(BoltyFont.sans(22, .medium))
                    .tracking(-0.3)
                    .foregroundStyle(p.ink)
                    .lineLimit(1)
                    .padding(.horizontal, 28)
                    .frame(maxWidth: 680, alignment: .leading)
                    .frame(maxWidth: .infinity)
                    // Replaces the top bar, so it clears the traffic lights and drags the window (FocusView header).
                    .padding(.horizontal, 124)
                    .padding(.top, 20)
                    .padding(.bottom, 12)
                    .background { p.bg.gesture(WindowDragGesture()).allowsWindowActivationEvents(true) }
                // Sized to the message, like Superhuman: it grows to the window, then the body scrolls.
                ComposerCard(model: model, inline: false)
                    .frame(maxWidth: 680)
                    .padding(.top, 12)
                    .padding(.horizontal, 32)
                    .padding(.bottom, 32)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            }

            Button(action: app.closeComposer) {
                Icon("chevron", size: 15).rotationEffect(.degrees(180)).frame(width: 28, height: 28)
            }
            .buttonStyle(.pressable)
            .hoverTint(p.ink4, p.ink)
            .tooltip("Close  Esc")
            .padding(.leading, 84)
            .padding(.top, 12)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(p.bg)
    }
}

/// ComposerCard.svelte: the draft card, inline under a thread for replies and forwards or filling the new-message page.
struct ComposerCard: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @Bindable var model: ComposerModel
    /// Under the thread in the reader, rather than a page of its own.
    let inline: Bool
    @State private var picking = false
    @State private var recipientsOpen = false
    @State private var focus: Field?
    @State private var ring = FocusRing<Field>()

    /// The card's text fields, in Tab order.
    enum Field: Hashable { case to, cc, bcc, subject, body }

    private var showCc: Bool { model.ccOpen || !model.cc.isEmpty }
    private var showBcc: Bool { model.bccOpen || !model.bcc.isEmpty }

    private var fields: [Field] {
        guard showRecipients else { return [.body] }
        return [.to] + (showCc ? [.cc] : []) + (showBcc ? [.bcc] : []) + (inline ? [] : [.subject]) + [.body]
    }

    /// Tab and Shift-Tab: the field `step` places along from `field`.
    private func move(from field: Field, by step: Int) -> () -> Void {
        {
            guard let index = fields.firstIndex(of: field), fields.indices.contains(index + step) else { return }
            focus = fields[index + step]
            ring.focus(fields[index + step])
        }
    }

    private func focusChanged(_ field: Field) -> (Bool) -> Void {
        { isFocused in
            if isFocused, focus != field { focus = field } else if !isFocused, focus == field { focus = nil }
        }
    }

    /// Replies show "Draft to …" until opened; forwards and new mail need recipients up front.
    private var showRecipients: Bool { !inline || !model.isReply || recipientsOpen || model.to.isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if inline { inlineHeader }

            if showRecipients {
                VStack(spacing: 0) {
                    if app.accounts.count > 1 { fromRow }
                    row("To") {
                        HStack(spacing: 14) {
                            recipients(.to, text: $model.to, prompt: "name@example.com")
                            if !showCc || !showBcc { copyToggle }
                        }
                    }
                    if showCc { row("Cc") { recipients(.cc, text: $model.cc) } }
                    if showBcc { row("Bcc") { recipients(.bcc, text: $model.bcc) } }
                    if !inline {
                        row("Subject") {
                            PlainTextField(
                                text: $model.subject, placeholder: "Subject", font: BoltyFont.nsSans(15),
                                color: NSColor(p.ink), placeholderColor: NSColor(p.ink4), spellChecks: true,
                                focused: focus == .subject, focusChanged: focusChanged(.subject),
                                tab: move(from: .subject, by: 1), backtab: move(from: .subject, by: -1),
                                register: { ring.register($0, as: .subject) }
                            )
                        }
                    }
                }
                .padding(.top, inline ? 8 : 0)
            }

            if model.attachments.contains(where: { $0.source?.inline != true }) { attachmentChips }

            RichTextEditor(
                text: $model.body,
                font: BoltyFont.message,
                color: NSColor(p.mailInk),
                linkColor: NSColor(p.mailLink),
                placeholder: "Write your message…",
                placeholderColor: NSColor(p.ink4),
                growsWithContent: true,
                scrollsPastFit: !inline,
                minHeight: inline ? 120 : 220,
                complete: app.settings.autocomplete ? { [core = app.core, to = model.to, thread = model.threadKey] text in
                    try? await core?.complete(request: CompletionRequest(
                        to: [to], text: text, accountId: thread?.accountId, threadId: thread?.threadId
                    ))
                } : nil,
                focused: focus == .body,
                focusChanged: focusChanged(.body),
                backtab: move(from: .body, by: -1),
                register: {
                    ring.register($0, as: .body)
                    model.editor = $0 as? PlaceholderTextView
                },
                formatsChanged: { if model.formats != $0 { model.formats = $0 } }
            )
            .padding(.top, 12)

            if let remindAt = model.remindAt { reminderChip(remindAt) }
            actionBar
        }
        .padding(.horizontal, 28)
        .padding(.top, inline ? 14 : 16)
        .padding(.bottom, 16)
        .background(p.bg2, in: .rect(cornerRadius: 12))
        .recipientSuggestionsHost(model.suggestions)
        .onAppear { focus = model.isReply ? .body : .to }
        .onChange(of: model.focusRequest) { _, line in
            guard let line else { return }
            recipientsOpen = true
            focus = line == .cc ? .cc : .bcc
            model.focusRequest = nil
        }
        .fileImporter(isPresented: $picking, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            if case .success(let urls) = result {
                model.addAttachments(urls)
            }
        }
    }

    private var inlineHeader: some View {
        HStack(spacing: 8) {
            Button { recipientsOpen.toggle() } label: {
                Text("\(Text(model.mode == .forward ? "Forward" : "Draft").foregroundStyle(p.accent2))\(Text(model.recipientNames.isEmpty ? "" : " to \(model.recipientNames)").foregroundStyle(p.ink))")
                    .font(BoltyFont.sans(15, .semibold))
                    .lineLimit(1)
            }
            .buttonStyle(.clickable)
            .tooltip(recipientsOpen ? "Hide recipients" : "Edit recipients")
            Spacer(minLength: 12)
            Button(action: app.closeComposer) {
                Icon("close", size: 13).frame(width: 24, height: 24).hoverBackground(p.bg3, radius: 4)
            }
            .buttonStyle(.pressable)
            .hoverTint(p.ink4, p.ink)
            .tooltip("Close and keep draft")
        }
    }

    private var fromRow: some View {
        row("From") {
            if model.isThreaded {
                Text(app.accounts.first { $0.id == model.accountId }?.email ?? "").foregroundStyle(p.ink2)
            } else {
                FromButton(model: model)
            }
        }
    }

    private func recipients(_ field: Field, text: Binding<String>, prompt: String = "") -> some View {
        let kind: RecipientSuggestions.Field = switch field {
        case .cc: .cc
        case .bcc: .bcc
        default: .to
        }
        return RecipientField(
            field: kind, text: text, suggestions: model.suggestions, prompt: prompt,
            focused: focus == field, focusChanged: focusChanged(field),
            tab: move(from: field, by: 1), backtab: move(from: field, by: -1),
            register: { ring.register($0, as: field) }
        )
    }

    /// Opens Cc and Bcc together; each also has its own shortcut.
    private var copyToggle: some View {
        Button {
            model.ccOpen = true
            model.bccOpen = true
            focus = .cc
        } label: {
            Icon("chevron", size: 14).rotationEffect(.degrees(90)).frame(width: 22, height: 22)
        }
        .buttonStyle(.clickable)
        .hoverTint(p.ink4, p.ink)
        .tooltip("Cc  ⌘⇧C   ·   Bcc  ⌘⇧B")
    }

    private func row(_ label: String, @ViewBuilder content: () -> some View) -> some View {
        HStack(spacing: 12) {
            Text(label).font(BoltyFont.sans(15, .semibold)).foregroundStyle(p.ink3)
                .frame(width: 64, alignment: .leading)
            content().frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(BoltyFont.sans(15))
        .padding(.vertical, 6)
    }

    private var attachmentChips: some View {
        FlowLayout(spacing: 8) {
            // Pictures within the quoted mail travel with it, so they aren't listed.
            ForEach(model.attachments.enumerated().filter { $0.element.source?.inline != true }, id: \.offset) { index, attachment in
                HStack(spacing: 6) {
                    Icon("paperclip", size: 12)
                    Text(attachment.filename).foregroundStyle(p.ink).lineLimit(1).frame(maxWidth: 224, alignment: .leading).fixedSize()
                    if attachment.size > 0 {
                        Text(DateText.size(attachment.size)).foregroundStyle(p.ink4)
                    }
                    Button { model.removeAttachment(at: index) } label: {
                        Icon("close", size: 11).frame(width: 16, height: 16).contentShape(.circle)
                    }
                    .buttonStyle(.clickable)
                    .hoverTint(p.ink3, p.ink)
                    .tooltip("Remove attachment")
                }
                .font(BoltyFont.sans(11))
                .padding(.leading, 12)
                .padding(.trailing, 4)
                .padding(.vertical, 4)
                .background(p.bg, in: .capsule)
                .overlay(Capsule().strokeBorder(p.line))
            }
        }
        .padding(.top, 12)
    }

    private func reminderChip(_ remindAt: Int64) -> some View {
        HStack(spacing: 6) {
            Icon("alarm", size: 12).foregroundStyle(p.ink3)
            Text("Remind me \(DateText.dateTime(Date(ms: remindAt))) if no reply")
                .font(BoltyFont.sans(12)).foregroundStyle(p.ink2).lineLimit(1)
            Button { model.remindAt = nil } label: {
                Icon("close", size: 10).frame(width: 20, height: 20).contentShape(.rect)
            }
            .buttonStyle(.clickable)
            .hoverTint(p.ink4, p.ink)
            .hoverBackground(p.line, radius: 10)
            .tooltip("Cancel reminder")
        }
        .padding(.leading, 10)
        .padding(.trailing, 4)
        .frame(height: 28)
        .background(p.bg3, in: .capsule)
        .padding(.top, 12)
    }

    private var actionBar: some View {
        HStack(spacing: 16) {
            SendButton(model: model)
            FormatBar(active: model.formats) { model.editor?.run($0) }
            Spacer()
            HStack(spacing: 4) {
                if !app.snippets.isEmpty { snippetButton }
                iconButton("paperclip", size: 16, help: "Attach files") { picking = true }
                iconButton("trash", size: 15, help: "Discard draft  ⌘⇧,", run: app.discardComposer)
            }
        }
        .padding(.top, 14)
        .overlay(alignment: .top) { Rectangle().fill(p.line).frame(height: 1) }
        .padding(.top, 12)
    }

    private var snippetButton: some View {
        iconButton("draft", size: 16, help: "Insert snippet") {
            app.openMenu = app.openMenu == .snippets ? nil : .snippets
        }
        .dropdown(.snippets, edge: .trailing, width: 224, above: true) {
            ForEach(app.snippets, id: \.id) { snippet in
                Button {
                    app.openMenu = nil
                    model.insert(snippet)
                } label: {
                    Text(snippet.name)
                        .font(BoltyFont.sans(13))
                        .foregroundStyle(p.ink2)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 8)
                        .contentShape(.rect)
                        .hoverBackground(p.bg2)
                }
                .buttonStyle(.clickable)
            }
        }
    }

    private func iconButton(_ name: String, size: CGFloat, help: String, run: @escaping () -> Void) -> some View {
        Button(action: run) {
            Icon(name, size: size).frame(width: 30, height: 30).contentShape(.rect)
        }
        .buttonStyle(.clickable)
        .hoverTint(p.ink4, p.ink)
        .tooltip(help)
    }
}

/// Send, with sending later and reminders behind the arrow (ComposerCard.svelte).
private struct SendButton: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    let model: ComposerModel

    var body: some View {
        HStack(spacing: 0) {
            Button { model.send() } label: {
                Text("Send").font(BoltyFont.sans(14, .semibold))
                    .padding(.leading, 16).padding(.trailing, 12)
                    .frame(maxHeight: .infinity)
                    .contentShape(.rect)
                    .hoverBackground(.white.opacity(0.1), radius: 0)
            }
            .buttonStyle(.clickable)
            .tooltip("Send  ⌘⏎")
            Rectangle().fill(.white.opacity(0.3)).frame(width: 1, height: 16)
            Button { app.openMenu = app.openMenu == .send ? nil : .send } label: {
                Icon("chevron", size: 12).rotationEffect(.degrees(90))
                    .padding(.leading, 8).padding(.trailing, 12)
                    .frame(maxHeight: .infinity)
                    .contentShape(.rect)
                    .hoverBackground(.white.opacity(0.1), radius: 0)
            }
            .buttonStyle(.clickable)
            .tooltip("More send options")
        }
        .foregroundStyle(.white)
        .frame(height: 32)
        .background(p.accent)
        .clipShape(.capsule)
        .dropdown(.send, edge: .leading, width: 220, above: true) {
            option("clock", "Send later…", .sendLater)
            option("alarm", "Remind me…", .remind)
        }
    }

    private func option(_ icon: String, _ label: String, _ purpose: WhenPicker.Purpose) -> some View {
        Button {
            app.openMenu = nil
            app.whenPicker = WhenPicker(purpose, core: app.core)
        } label: {
            HStack(spacing: 10) {
                Icon(icon, size: 14).foregroundStyle(p.ink3)
                Text(label).font(BoltyFont.sans(13, .medium)).foregroundStyle(p.ink2)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .contentShape(.rect)
            .hoverBackground(p.bg3)
        }
        .buttonStyle(.clickable)
    }
}

/// A visible switcher, so it's clear another account can send this (ComposerCard.svelte "from" menu).
private struct FromButton: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @Bindable var model: ComposerModel

    var body: some View {
        let account = app.accounts.first { $0.id == model.accountId }
        Button { app.openMenu = app.openMenu == .from ? nil : .from } label: {
            HStack(spacing: 8) {
                if let account {
                    AccountAvatar(label: account.displayName.isEmpty ? account.email : account.displayName, url: account.avatarUrl, size: 18)
                }
                Text(account?.email ?? "").foregroundStyle(p.ink).lineLimit(1).truncationMode(.tail)
                Icon("updown", size: 14).foregroundStyle(p.ink4)
            }
            .padding(.horizontal, 10)
            .frame(height: 32)
            .hoverBackground(p.line, radius: 8)
            .background(p.bg3, in: .rect(cornerRadius: 8))
        }
        .buttonStyle(.pressable)
        .tooltip("Choose the account to send from")
        .dropdown(.from, edge: .leading, width: 300) { FromMenu(model: model) }
    }
}

/// The accounts, with a search box on top that takes the keyboard: ↑/↓ move, Return picks.
private struct FromMenu: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @Bindable var model: ComposerModel
    @State private var query = ""
    @State private var active = 0

    private var matches: [AccountSummary] {
        let typed = query.trimmingCharacters(in: .whitespaces).lowercased()
        // Address matches first; a name can match every account.
        let byEmail = app.accounts.filter { typed.isEmpty || $0.email.lowercased().contains(typed) }
        let byName = app.accounts.filter { !byEmail.contains($0) && $0.displayName.lowercased().contains(typed) }
        return byEmail + byName
    }

    var body: some View {
        let matches = matches
        PlainTextField(
            text: $query, placeholder: "Search accounts", font: BoltyFont.nsSans(13), color: NSColor(p.ink),
            placeholderColor: NSColor(p.ink4), focused: true,
            submit: { if matches.indices.contains(active) { pick(matches[active]) } },
            arrow: { step in if !matches.isEmpty { active = (active + step + matches.count) % matches.count } }
        )
        .frame(height: 18)
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        // Untyped, the chosen one is active, so Return keeps it.
        .onAppear { active = app.accounts.firstIndex { $0.id == model.accountId } ?? 0 }
        .onChange(of: query) { active = 0 }
        Rectangle().fill(p.line2).frame(height: 1).padding(.horizontal, -6).padding(.vertical, 4)
        if matches.isEmpty {
            Text("No account matches").font(BoltyFont.sans(13)).foregroundStyle(p.ink4).padding(.horizontal, 10).padding(.vertical, 8)
        }
        ForEach(Array(matches.enumerated()), id: \.element.id) { index, account in
            let on = account.id == model.accountId
            Button { pick(account) } label: {
                HStack(spacing: 10) {
                    AccountAvatar(label: account.displayName.isEmpty ? account.email : account.displayName, url: account.avatarUrl, size: 20)
                    Text(account.email)
                        .font(BoltyFont.sans(13, on ? .semibold : .medium))
                        .foregroundStyle(on ? p.ink : p.ink2)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if on { Icon("check", size: 13).foregroundStyle(p.ink3) }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .background(index == active ? p.bg3 : .clear, in: .rect(cornerRadius: 7))
                .contentShape(.rect)
                .onHover { if $0 { active = index } }
            }
            .buttonStyle(.clickable)
        }
    }

    private func pick(_ account: AccountSummary) {
        app.openMenu = nil
        if account.id != model.accountId { model.accountId = account.id }
    }
}
