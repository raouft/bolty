import BoltyCore
import SwiftUI

/// What the editor holds and has saved: the core stores the trimmed text, so `saved` is trimmed too.
@MainActor
@Observable
final class SignatureDraft {
    var text = ""
    private(set) var hint = false
    @ObservationIgnored private var saved = ""
    /// The account `text` and `saved` belong to; the field is editable only while it is the selected one.
    private(set) var loadedFor: String?
    @ObservationIgnored private var idle: Task<Void, Never>?
    @ObservationIgnored private var hintTask: Task<Void, Never>?
    @ObservationIgnored weak var app: AppModel?

    private var trimmed: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// Another UI's edit lands here unless this editor has unsaved typing of its own.
    func load(accountId: String?, currentId: @MainActor () -> String?) async {
        guard let accountId, let core = app?.core, let stored = try? await core.signature(accountId: accountId),
              accountId == currentId()
        else { return }
        if let held = loadedFor, held != accountId, trimmed != saved {
            guard await flush(), accountId == currentId() else { return }
        }
        if accountId != loadedFor || (stored != saved && trimmed == saved) {
            text = stored
            saved = stored
            loadedFor = accountId
        }
    }

    func edited() {
        idle?.cancel()
        idle = Task {
            try? await Task.sleep(for: .milliseconds(600))
            guard !Task.isCancelled else { return }
            await flush()
        }
    }

    /// Saves to the account the buffer belongs to; false when the write failed and the buffer stays dirty.
    @discardableResult
    func flush() async -> Bool {
        idle?.cancel()
        idle = nil
        guard let id = loadedFor, let core = app?.core, trimmed != saved else { return true }
        let body = trimmed
        do {
            try await core.setSignature(accountId: id, body: body)
        } catch {
            app?.showToast(.init(message: "Couldn’t save signature: \(AppModel.userFacing(error.localizedDescription))"))
            return false
        }
        if loadedFor == id { saved = body }
        hint = true
        hintTask?.cancel()
        hintTask = Task {
            try? await Task.sleep(for: .milliseconds(1500))
            guard !Task.isCancelled else { return }
            hint = false
        }
        return true
    }
}

/// SignatureEditor.svelte: saves on blur, after 600 ms idle, on switching account and on leaving the page.
struct SignatureEditor: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var draft = SignatureDraft()
    /// Pinned on appear; only the picker moves it, after flushing, so a default-account change elsewhere can't swap the buffer.
    @State private var pickedId: String?
    @FocusState private var editing: Bool

    private var account: AccountSummary? { app.accounts.first { $0.id == pickedId } ?? app.activeAccount }

    var body: some View {
        SettingsRow(label: "Signature") {
            Text("Saved")
                .font(BoltyFont.sans(12))
                .foregroundStyle(p.ink3)
                .opacity(draft.hint ? 1 : 0)
                .animation(reduceMotion ? nil : .easeOut(duration: 0.2), value: draft.hint)
                .accessibilityHidden(!draft.hint)
        } below: {
            VStack(alignment: .leading, spacing: 10) {
                if app.accounts.count > 1, let account { picker(account) }
                SettingsTextArea(
                    text: $draft.text, placeholder: "Add a signature, added to new emails",
                    fill: p.bg2, minHeight: 120, focus: $editing
                )
                .disabled(draft.loadedFor != account?.id)
                .opacity(draft.loadedFor == account?.id ? 1 : 0.6)
                .onChange(of: draft.text) { draft.edited() }
                .onChange(of: editing) { _, now in if !now { Task { await draft.flush() } } }
            }
            .padding(.top, 12)
        }
        .onAppear { if pickedId == nil { pickedId = app.activeAccount?.id } }
        .task(id: "\(account?.id ?? "")|\(app.settingsRevision)") {
            draft.app = app
            await draft.load(accountId: account?.id) { account?.id }
        }
        .onDisappear { Task { await draft.flush() } }
    }

    private func picker(_ account: AccountSummary) -> some View {
        Button { app.openMenu = app.openMenu == .signatureAccount ? nil : .signatureAccount } label: {
            HStack(spacing: 8) {
                AccountAvatar(label: account.displayName.isEmpty ? account.email : account.displayName, url: account.avatarUrl, size: 18)
                Text(account.email).font(BoltyFont.sans(13)).lineLimit(1)
                Icon("updown", size: 14).foregroundStyle(p.ink4)
            }
            .foregroundStyle(p.ink2)
            .padding(.horizontal, 10)
            .frame(height: 32)
            .frame(maxWidth: 320)
            .fixedSize()
            .hoverBackground(p.bg3, radius: 8)
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(p.line))
        }
        .buttonStyle(.clickable)
        .keyboardActivatable()
        .dropdown(.signatureAccount, edge: .leading, width: 300) {
            ForEach(app.accounts, id: \.id) { option in
                let on = option.id == account.id
                Button { Task { await pick(option.id) } } label: {
                    HStack(spacing: 10) {
                        AccountAvatar(label: option.displayName.isEmpty ? option.email : option.displayName, url: option.avatarUrl, size: 20)
                        Text(option.email)
                            .font(BoltyFont.sans(13, on ? .semibold : .medium))
                            .foregroundStyle(on ? p.ink : p.ink2)
                            .lineLimit(1)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if on { Icon("check", size: 13).foregroundStyle(p.ink3) }
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
                    .contentShape(.rect)
                    .hoverBackground(p.bg3, active: on)
                }
                .buttonStyle(.clickable)
            }
        }
    }

    private func pick(_ id: String) async {
        app.openMenu = nil
        if await draft.flush() { pickedId = id }
    }
}
