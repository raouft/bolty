import SwiftUI

/// Dropdown.svelte: every dropdown menu. One open at a time (`AppModel.openMenu`). The panel
/// renders at window level above a window-wide catcher, so any click outside it closes the
/// menu and is swallowed, exactly like the extension's `fixed inset-0` backdrop.
enum MenuId: Equatable { case folder, send, from, signatureAccount, snippets, rail(String) }

extension View {
    /// Anchors menu `id` under this view, or over it when `above`; `dropdownHost` draws it while it's open.
    func dropdown<Menu: View>(
        _ id: MenuId, edge: HorizontalEdge, width: CGFloat, above: Bool = false, @ViewBuilder menu: @escaping () -> Menu
    ) -> some View {
        modifier(DropdownAnchor(id: id, edge: edge, width: width, above: above, menu: menu))
    }

    /// Draws the open dropdown over this view, which must span the window.
    func dropdownHost(close: @escaping () -> Void) -> some View {
        overlayPreferenceValue(DropdownKey.self) { presentation in
            if let presentation {
                GeometryReader { proxy in
                    let rect = proxy[presentation.anchor]
                    let leading = presentation.edge == .leading
                    let above = presentation.above
                    ZStack(alignment: above ? (leading ? .bottomLeading : .bottomTrailing) : (leading ? .topLeading : .topTrailing)) {
                        Color.clear.contentShape(.rect).onTapGesture(perform: close)
                        presentation.panel
                            .padding(above ? .bottom : .top, above ? proxy.size.height - rect.minY + 8 : rect.maxY + 8)
                            .padding(leading ? .leading : .trailing, leading ? rect.minX : proxy.size.width - rect.maxX)
                    }
                }
            }
        }
    }
}

private struct DropdownPresentation {
    let anchor: Anchor<CGRect>
    let edge: HorizontalEdge
    let above: Bool
    let panel: AnyView
}

private struct DropdownKey: PreferenceKey {
    static var defaultValue: DropdownPresentation? { nil }
    static func reduce(value: inout DropdownPresentation?, nextValue: () -> DropdownPresentation?) {
        value = value ?? nextValue()
    }
}

private struct DropdownAnchor<Menu: View>: ViewModifier {
    @Environment(AppModel.self) private var app
    @Environment(\.palette) private var p
    let id: MenuId
    let edge: HorizontalEdge
    let width: CGFloat
    let above: Bool
    let menu: () -> Menu

    func body(content: Content) -> some View {
        let open = app.openMenu == id
        let panel = AnyView(
            VStack(alignment: .leading, spacing: 1) { menu() }
                .padding(6)
                .frame(width: width)
                .fixedSize(horizontal: false, vertical: true)
                .background(p.bg2, in: .rect(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(p.line2))
                .compositingGroup()
                .shadow(color: Palette.shadow.opacity(0.16), radius: 20, y: 16)
        )
        return content.anchorPreference(key: DropdownKey.self, value: .bounds) { anchor in
            open ? DropdownPresentation(anchor: anchor, edge: edge, above: above, panel: panel) : nil
        }
    }
}
