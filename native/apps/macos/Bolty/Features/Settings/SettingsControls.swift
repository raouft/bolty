import BoltyCore
import SwiftUI

extension UndoSend {
    var ms: Int64 {
        switch self {
        case .five: 5_000
        case .ten: 10_000
        case .twenty: 20_000
        case .thirty: 30_000
        }
    }

    var label: String { "\(ms / 1000)s" }
}

extension View {
    /// Tab reaches it and Space or Return activates it, like the extension's buttons.
    func keyboardActivatable() -> some View {
        focusable(true, interactions: .activate)
    }
}

/// SettingsRow.svelte: label (and a muted description) left, control right; `below` is a full-width block under the label.
struct SettingsRow<Control: View, Below: View>: View {
    @Environment(\.palette) private var p
    let label: String
    var description: String?
    @ViewBuilder var control: Control
    @ViewBuilder var below: Below

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 24) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(label).font(BoltyFont.sans(14, .medium)).foregroundStyle(p.ink)
                    if let description {
                        Text(description).font(BoltyFont.sans(12.5)).foregroundStyle(p.ink3)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                control
            }
            .frame(minHeight: 32)
            below
        }
        .padding(.vertical, 14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(alignment: .bottom) { Rectangle().fill(p.line).frame(height: 1) }
    }
}

extension SettingsRow where Below == EmptyView {
    init(label: String, description: String? = nil, @ViewBuilder control: () -> Control) {
        self.init(label: label, description: description, control: control, below: { EmptyView() })
    }
}

/// Toggle.svelte: 36 by 20 switch.
struct SettingsToggle: View {
    @Environment(\.palette) private var p
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let label: String
    let checked: Bool
    let onChange: (Bool) -> Void
    @State private var hovering = false

    var body: some View {
        Button { onChange(!checked) } label: {
            Capsule()
                .fill(checked ? p.accent : hovering ? p.ink4 : p.line2)
                .frame(width: 36, height: 20)
                .overlay(alignment: .leading) {
                    Circle()
                        .fill(.white)
                        .frame(width: 16, height: 16)
                        .shadow(color: Palette.shadow.opacity(0.15), radius: 1, y: 1)
                        .padding(2)
                        .offset(x: checked ? 16 : 0)
                }
                .animation(reduceMotion ? nil : .easeOut(duration: 0.15), value: checked)
        }
        .buttonStyle(.clickable)
        .keyboardActivatable()
        .onHover { hovering = $0 }
        .accessibilityLabel(label)
        .accessibilityValue(checked ? "On" : "Off")
        .accessibilityAddTraits(.isToggle)
    }
}

/// SegmentedControl.svelte: pick one; the arrow keys move and select.
struct SegmentedControl<Value: Hashable>: View {
    @Environment(\.palette) private var p
    let label: String
    let options: [(value: Value, label: String)]
    let value: Value
    let onChange: (Value) -> Void
    @FocusState private var focused: Int?

    var body: some View {
        HStack(spacing: 2) {
            ForEach(Array(options.enumerated()), id: \.offset) { index, option in
                Segment(label: option.label, selected: option.value == value) { onChange(option.value) }
                    .focused($focused, equals: index)
                    .accessibilityLabel("\(label) \(option.label)")
            }
        }
        .padding(2)
        .background(p.bg3, in: .rect(cornerRadius: 8))
        .onKeyPress(keys: [.leftArrow, .rightArrow, .upArrow, .downArrow]) { press in
            guard let current = focused ?? options.firstIndex(where: { $0.value == value }) else { return .ignored }
            let step = press.key == .rightArrow || press.key == .downArrow ? 1 : -1
            let next = (current + step + options.count) % options.count
            onChange(options[next].value)
            focused = next
            return .handled
        }
    }

    private struct Segment: View {
        @Environment(\.palette) private var p
        let label: String
        let selected: Bool
        let action: () -> Void
        @State private var hovering = false

        var body: some View {
            Button(action: action) {
                Text(label)
                    .font(BoltyFont.sans(13, .medium))
                    .foregroundStyle(selected ? p.ink : hovering ? p.ink : p.ink3)
                    .frame(minWidth: 52 - 24, minHeight: 28)
                    .padding(.horizontal, 12)
                    .background {
                        if selected {
                            RoundedRectangle(cornerRadius: 6).fill(p.panel)
                                .shadow(color: Palette.shadow.opacity(0.12), radius: 1, y: 1)
                        }
                    }
                    .contentShape(.rect(cornerRadius: 6))
            }
            .buttonStyle(.clickable)
            .keyboardActivatable()
            .onHover { hovering = $0 }
            .accessibilityAddTraits(selected ? .isSelected : [])
        }
    }
}

/// The settings page's quiet text buttons ("Sign out", "View").
struct SettingsTextButton: View {
    @Environment(\.palette) private var p
    let title: String
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(BoltyFont.sans(13, .medium))
                .foregroundStyle(hovering ? p.ink : p.ink3)
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(hovering ? p.bg3 : .clear, in: .rect(cornerRadius: 6))
                .contentShape(.rect(cornerRadius: 6))
        }
        .buttonStyle(.clickable)
        .keyboardActivatable()
        .onHover { hovering = $0 }
    }
}

/// The outlined 32pt button ("New snippet", "Connect another account").
struct SettingsOutlineButton: View {
    @Environment(\.palette) private var p
    let title: String
    var icon: String?
    var disabled = false
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                if let icon { Icon(icon, size: 14).foregroundStyle(p.ink3) }
                Text(title).font(BoltyFont.sans(13, .medium))
            }
            .foregroundStyle(hovering ? p.ink : p.ink2)
            .padding(.horizontal, 12)
            .frame(height: 32)
            .background(hovering ? p.bg3 : .clear, in: .rect(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(p.line))
            .contentShape(.rect(cornerRadius: 8))
        }
        .buttonStyle(.clickable)
        .keyboardActivatable()
        .disabled(disabled)
        .opacity(disabled ? 0.5 : 1)
        .onHover { hovering = $0 }
    }
}

/// Bordered multiline plain-text field on `bg2`/`panel`; the border turns accent while focused.
struct SettingsTextArea: View {
    @Environment(\.palette) private var p
    @Binding var text: String
    let placeholder: String
    var fill: Color
    var radius: CGFloat = 8
    var size: CGFloat = 13.5
    var minHeight: CGFloat
    var horizontal: CGFloat = 12
    var vertical: CGFloat = 10
    var focus: FocusState<Bool>.Binding

    var body: some View {
        TextEditor(text: $text)
            .font(BoltyFont.sans(size))
            .foregroundStyle(p.ink)
            .tint(p.accent)
            .scrollContentBackground(.hidden)
            .scrollIndicators(.never)
            .focused(focus)
            .padding(.horizontal, horizontal - 5)
            .padding(.vertical, vertical - 1)
            .frame(minHeight: minHeight, alignment: .topLeading)
            .overlay(alignment: .topLeading) {
                if text.isEmpty {
                    Text(placeholder)
                        .font(BoltyFont.sans(size))
                        .foregroundStyle(p.ink4)
                        .padding(.horizontal, horizontal)
                        .padding(.vertical, vertical)
                        .allowsHitTesting(false)
                }
            }
            .background(fill, in: .rect(cornerRadius: radius))
            .overlay(RoundedRectangle(cornerRadius: radius).strokeBorder(focus.wrappedValue ? p.accent : p.line))
    }
}
