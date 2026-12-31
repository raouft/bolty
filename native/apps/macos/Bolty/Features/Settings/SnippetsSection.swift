import BoltyCore
import SwiftUI

/// SnippetsSection.svelte: the snippet list with an inline editor.
struct SnippetsSection: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    /// A snippet id, `newKey`, or nothing open.
    @State private var editing: String?
    @State private var name = ""
    @State private var body_ = ""

    private static let newKey = "new"

    private func edit(_ snippet: Snippet?) {
        editing = snippet?.id ?? Self.newKey
        name = snippet?.name ?? ""
        body_ = snippet?.body ?? ""
    }

    var body: some View {
        SettingsRow(label: "Snippets", description: "Reusable text. Insert one with the snippet button in a message") {
            SettingsOutlineButton(title: "New snippet") { edit(nil) }
        } below: {
            VStack(alignment: .leading, spacing: 4) {
                if editing == Self.newKey { SnippetEditor(existing: nil, name: $name, body: $body_) { editing = nil } }
                ForEach(app.snippets, id: \.id) { snippet in
                    if editing == snippet.id {
                        SnippetEditor(existing: snippet, name: $name, body: $body_) { editing = nil }
                    } else {
                        Button { edit(snippet) } label: {
                            VStack(alignment: .leading, spacing: 0) {
                                Text(snippet.name).font(BoltyFont.sans(13.5, .medium)).foregroundStyle(p.ink)
                                Text(snippet.body.split(whereSeparator: \.isWhitespace).joined(separator: " "))
                                    .font(BoltyFont.sans(12.5)).foregroundStyle(p.ink3)
                            }
                            .lineLimit(1)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 8)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .hoverBackground(p.bg3, radius: 8)
                        }
                        .buttonStyle(.clickable)
                        .keyboardActivatable()
                    }
                }
            }
            .padding(.top, 12)
        }
    }
}

private struct SnippetEditor: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    let existing: Snippet?
    @Binding var name: String
    @Binding var body_: String
    let close: () -> Void
    @FocusState private var nameFocused: Bool
    @FocusState private var bodyFocused: Bool

    init(existing: Snippet?, name: Binding<String>, body: Binding<String>, close: @escaping () -> Void) {
        self.existing = existing
        _name = name
        _body_ = body
        self.close = close
    }

    private var canSave: Bool {
        !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !body_.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            TextField("", text: $name, prompt: Text("Snippet name (e.g. Intro)").foregroundStyle(p.ink4))
                .textFieldStyle(.plain)
                .font(BoltyFont.sans(13))
                .foregroundStyle(p.ink)
                .tint(p.accent)
                .focused($nameFocused)
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .background(p.panel, in: .rect(cornerRadius: 6))
                .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(nameFocused ? p.accent : p.line))
                .accessibilityLabel("Snippet name")
            SettingsTextArea(
                text: $body_, placeholder: "Hi {{firstName}}, thanks for reaching out…", fill: p.panel,
                radius: 6, size: 13, minHeight: 88, horizontal: 10, vertical: 8, focus: $bodyFocused
            )
            .accessibilityLabel("Snippet body")
            Text("Variables: \(variable("firstName")), \(variable("fullName")), \(variable("email")), \(variable("subject"))")
                .font(BoltyFont.sans(12)).foregroundStyle(p.ink3)
            HStack(spacing: 8) {
                if let existing {
                    editorButton("Delete", color: p.warn) {
                        close()
                        Task { await app.deleteSnippet(existing.id) }
                    }
                }
                Spacer(minLength: 0)
                editorButton("Cancel", color: p.ink2, action: close)
                Button {
                    guard canSave else { return }
                    Task {
                        await app.saveSnippet(existing, name: name, body: body_)
                        close()
                    }
                } label: {
                    Text("Save").font(BoltyFont.sans(12.5, .medium)).foregroundStyle(.white)
                        .padding(.horizontal, 14).padding(.vertical, 6)
                        .background(p.accent, in: .rect(cornerRadius: 6))
                        .opacity(canSave ? 1 : 0.4)
                        .contentShape(.rect(cornerRadius: 6))
                }
                .buttonStyle(.clickable)
                .keyboardActivatable()
                .disabled(!canSave)
            }
        }
        .padding(12)
        .background(p.bg2, in: .rect(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(p.line))
        // On the next runloop turn: at once, focus stays in the signature editor.
        .onAppear { DispatchQueue.main.async { nameFocused = true } }
    }

    private func variable(_ key: String) -> Text {
        Text("{{\(key)}}").font(BoltyFont.mono(11))
    }

    private func editorButton(_ title: String, color: Color, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title).font(BoltyFont.sans(12.5, .medium)).foregroundStyle(color)
                .padding(.horizontal, 10).padding(.vertical, 6)
                .hoverBackground(p.bg3, radius: 6)
        }
        .buttonStyle(.clickable)
        .keyboardActivatable()
    }
}
