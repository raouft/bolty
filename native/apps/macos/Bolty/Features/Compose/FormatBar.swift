import SwiftUI

/// What the toolbar and shortcuts do to the text, named by icon.
enum TextFormat: String {
    case bold, italic, underline, strike, bulleted, numbered, link, clearformat
}

/// FormatBar.svelte: the composer's formatting buttons, lit for what the caret is in.
struct FormatBar: View {
    @Environment(\.palette) private var p
    let active: Set<TextFormat>
    let run: (TextFormat) -> Void

    private static let groups: [[(format: TextFormat, help: String)]] = [
        [(.bold, "Bold  ⌘B"), (.italic, "Italic  ⌘I"), (.underline, "Underline  ⌘U"), (.strike, "Strikethrough  ⌘⇧X")],
        [(.bulleted, "Bulleted list  ⌘⇧8"), (.numbered, "Numbered list  ⌘⇧7")],
        [(.link, "Link  ⌘K"), (.clearformat, "Clear formatting")],
    ]

    var body: some View {
        HStack(spacing: 0) {
            ForEach(Self.groups.indices, id: \.self) { index in
                if index > 0 { Rectangle().fill(p.line).frame(width: 1, height: 16).padding(.horizontal, 6) }
                ForEach(Self.groups[index], id: \.format) { format, help in
                    let on = active.contains(format)
                    Button { run(format) } label: {
                        Icon(format.rawValue, size: 15).frame(width: 28, height: 28)
                            .background(on ? p.bg3 : .clear, in: .rect(cornerRadius: 7))
                            .contentShape(.rect)
                    }
                    .buttonStyle(.clickable)
                    .hoverTint(on ? p.ink : p.ink4, p.ink)
                    .tooltip(help)
                    .accessibilityLabel(help.components(separatedBy: "  ")[0])
                    .accessibilityAddTraits(on ? .isSelected : [])
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Formatting")
    }
}
