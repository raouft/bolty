import SwiftUI

/// PageBackButton.svelte: the chevron in a page's top-left corner, clear of the traffic lights.
struct PageBackButton: View {
    @Environment(\.palette) private var p
    @FocusState private var focused: Bool
    let label: String
    let hint: String
    var autofocus = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Icon("chevron", size: 15).rotationEffect(.degrees(180)).frame(width: 28, height: 28)
        }
        .buttonStyle(.pressable)
        .keyboardActivatable()
        .focused($focused)
        .hoverTint(p.ink4, p.ink)
        .tooltip(hint)
        .accessibilityLabel(label)
        .padding(.leading, 84)
        .padding(.top, 12)
        .onAppear { focused = autofocus }
    }
}

/// What a page's scroller reports to its title: whether it is off the top, and the width a visible scroll bar takes.
struct PageScrollMetrics {
    var scrolled = false
    fileprivate var scrollWidth: CGFloat = 0
    fileprivate var contentWidth: CGFloat = 0
    fileprivate var scrollerWidth: CGFloat { max(0, scrollWidth - contentWidth) }
}

extension View {
    /// Apply to the `ScrollView`.
    func tracksPageScroll(_ metrics: Binding<PageScrollMetrics>) -> some View {
        onGeometryChange(for: CGFloat.self) { $0.size.width } action: { metrics.wrappedValue.scrollWidth = $0 }
            .onScrollGeometryChange(for: Bool.self) { $0.contentOffset.y > 0 } action: { _, value in
                metrics.wrappedValue.scrolled = value
            }
    }

    /// Apply to the scroll view's full-width content.
    func tracksPageContent(_ metrics: Binding<PageScrollMetrics>) -> some View {
        onGeometryChange(for: CGFloat.self) { $0.size.width } action: { metrics.wrappedValue.contentWidth = $0 }
    }
}

/// PageTitle.svelte: the title bar above a page's scroller. Replaces the top bar, so it clears the traffic lights and drags the window.
struct PageTitle: View {
    @Environment(\.palette) private var p
    let title: String
    let metrics: PageScrollMetrics

    var body: some View {
        let scrolled = metrics.scrolled
        Text(title)
            .font(BoltyFont.sans(22, .medium))
            .tracking(-0.3)
            .lineSpacing(22 * 0.3 - 6)
            .foregroundStyle(p.ink)
            .padding(.horizontal, 28)
            .frame(maxWidth: 680, alignment: .leading)
            .frame(maxWidth: .infinity)
            .padding(.trailing, metrics.scrollerWidth)
            .padding(.horizontal, 124)
            .padding(.top, 20)
            .padding(.bottom, 12)
            .background { p.bg.gesture(WindowDragGesture()).allowsWindowActivationEvents(true) }
            .overlay(alignment: .bottom) {
                Rectangle().fill(scrolled ? p.line : .clear).frame(height: 1)
            }
            .shadow(color: .black.opacity(scrolled ? 0.18 : 0), radius: 3, y: 2)
            .zIndex(1)
            .animation(.easeOut(duration: 0.15), value: scrolled)
    }
}
