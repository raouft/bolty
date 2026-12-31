import SwiftUI

/// FindBar.svelte: ⌘F in an open thread. Its keys are in KeyboardController.
struct FindBar: View {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    @Bindable var find: ThreadFind
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 2) {
            Icon("search", size: 15).foregroundStyle(p.ink4)
            TextField("", text: $find.query, prompt: Text("Find in conversation").foregroundStyle(p.ink4))
                .textFieldStyle(.plain)
                .font(BoltyFont.sans(15))
                .foregroundStyle(p.ink)
                .tint(p.ink)
                .focused($focused)
                .accessibilityLabel("Find in conversation")
                .padding(.leading, 8)
            Text(status)
                .font(BoltyFont.sans(12.5))
                .monospacedDigit()
                .foregroundStyle(p.ink3)
                .fixedSize()
                .padding(.horizontal, 8)
            button("chevron", turn: -90, "Previous match", hint: "⇧⏎") { find.step(-1) }
                .disabled(find.total == 0)
            button("chevron", turn: 90, "Next match", hint: "⏎") { find.step(1) }
                .disabled(find.total == 0)
            button("close", "Close find", hint: "Esc") { app.closeFind() }
        }
        .padding(.leading, 12)
        .padding(.trailing, 6)
        .frame(width: 340, height: 44)
        .background(p.panel, in: .rect(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(p.line2))
        .compositingGroup()
        .shadow(color: Palette.shadow.opacity(0.16), radius: 12, y: 8)
        .onChange(of: focused) { find.fieldFocused = focused }
        .onChange(of: find.focusRequests) {
            if focused { NSApp.sendAction(#selector(NSText.selectAll(_:)), to: nil, from: nil) } else { focused = true }
        }
        .task {
            try? await Task.sleep(for: .milliseconds(30))
            focused = true
        }
        .onDisappear { find.fieldFocused = false }
    }

    private var status: String {
        if find.query.allSatisfy(\.isWhitespace) { return "" }
        if find.total > 0 { return "\(find.position + 1) of \(find.total)" }
        return find.settled ? "No results" : ""
    }

    private func button(_ icon: String, turn: Double = 0, _ label: String, hint: String, action: @escaping () -> Void) -> some View {
        FindButton(icon: icon, turn: turn, label: label, hint: hint, action: action)
    }
}

private struct FindButton: View {
    @Environment(\.palette) private var p
    @Environment(\.isEnabled) private var enabled
    let icon: String
    let turn: Double
    let label: String
    let hint: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Icon(icon, size: 14)
                .rotationEffect(.degrees(turn))
                .frame(width: 28, height: 28)
                .hoverBackground(enabled ? p.bg3 : .clear, radius: 7)
        }
        .buttonStyle(.pressable)
        .hoverTint(p.ink3, enabled ? p.ink : p.ink3)
        .opacity(enabled ? 1 : 0.4)
        .tooltip("\(label)  \(hint)")
        .accessibilityLabel(label)
    }
}
