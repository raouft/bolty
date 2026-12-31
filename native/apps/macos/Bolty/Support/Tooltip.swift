import SwiftUI

/// TooltipHost.svelte: a quick label and key under a control. The system `.help` is slow and often never shows.
extension View {
    /// `text` is "Label" or "Label  Key"; two spaces set off the shortcut.
    func tooltip(_ text: String, side: TooltipSide = .below) -> some View {
        let parts = text.components(separatedBy: "  ")
        return modifier(TooltipTarget(label: parts[0], key: parts.count > 1 ? parts[1] : nil, side: side))
    }

    /// Draws the hovered control's tooltip above everything inside this view.
    func tooltipHost() -> some View {
        overlayPreferenceValue(TooltipKey.self) { item in
            if let item { TooltipPill(item: item) }
        }
    }
}

/// `.right` for controls in a vertical strip (the account rail), where below would cover the next control.
enum TooltipSide { case below, right }

struct TooltipItem {
    let label: String
    let key: String?
    let side: TooltipSide
    let anchor: Anchor<CGRect>
}

private struct TooltipKey: PreferenceKey {
    static let defaultValue: TooltipItem? = nil
    static func reduce(value: inout TooltipItem?, nextValue: () -> TooltipItem?) {
        value = nextValue() ?? value
    }
}

@MainActor private enum TooltipTiming {
    static let delay = Duration.milliseconds(350)
    /// Moving straight to another control shows its tooltip at once.
    static var hiddenAt = Date.distantPast
    static var warm: Bool { Date.now.timeIntervalSince(hiddenAt) < 0.3 }
}

private struct TooltipTarget: ViewModifier {
    let label: String
    let key: String?
    let side: TooltipSide
    @State private var shown = false
    @State private var pending: Task<Void, Never>?

    func body(content: Content) -> some View {
        content
            .onHover { inside in
                pending?.cancel()
                if inside {
                    let delay = TooltipTiming.warm ? .zero : TooltipTiming.delay
                    pending = Task {
                        try? await Task.sleep(for: delay)
                        if !Task.isCancelled { shown = true }
                    }
                } else {
                    if shown { TooltipTiming.hiddenAt = .now }
                    shown = false
                }
            }
            .simultaneousGesture(TapGesture().onEnded {
                pending?.cancel()
                shown = false
            })
            // A control inside this one wins; `anchorPreference` would replace its tooltip.
            .transformAnchorPreference(key: TooltipKey.self, value: .bounds) { item, anchor in
                if item == nil, shown, !label.isEmpty {
                    item = TooltipItem(label: label, key: key, side: side, anchor: anchor)
                }
            }
    }
}

private struct TooltipPill: View {
    @Environment(\.palette) private var p
    let item: TooltipItem
    @State private var size = CGSize.zero

    var body: some View {
        GeometryReader { geo in
            let rect = geo[item.anchor]
            let gap: CGFloat = 6
            // Below the control unless that runs off the window.
            let below = rect.maxY + gap + size.height <= geo.size.height - 4
            let x = min(max(rect.midX, size.width / 2 + 6), geo.size.width - size.width / 2 - 6)
            HStack(spacing: 8) {
                Text(item.label).foregroundStyle(p.ink2)
                if let key = item.key { Text(key).foregroundStyle(p.ink4) }
            }
            .font(BoltyFont.sans(12, .medium))
            .lineSpacing(3)
            .fixedSize()
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(p.panel, in: .rect(cornerRadius: 7))
            .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(p.line2))
            .shadow(color: .black.opacity(0.18), radius: 8, y: 4)
            .onGeometryChange(for: CGSize.self) { $0.size } action: { size = $0 }
            .position(
                x: item.side == .right ? rect.maxX + gap + size.width / 2 : x,
                y: item.side == .right ? rect.midY : below ? rect.maxY + gap + size.height / 2 : rect.minY - gap - size.height / 2
            )
            .opacity(size == .zero ? 0 : 1)
        }
        .allowsHitTesting(false)
        .transition(.opacity.animation(.easeOut(duration: 0.1)))
    }
}

/// LinkStatus.svelte: where the link under the pointer goes, in the bottom corner like a browser's status bar.
struct LinkStatus: View {
    @Environment(\.palette) private var p
    let url: String?

    var body: some View {
        ZStack(alignment: .bottomLeading) {
            Color.clear
            if let url {
                Text(verbatim: url)
                    .font(BoltyFont.sans(12, .medium))
                    .foregroundStyle(p.ink2)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(p.panel, in: .rect(cornerRadius: 7))
                    .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(p.line2))
                    .shadow(color: .black.opacity(0.18), radius: 8, y: 4)
                    .frame(maxWidth: 640, alignment: .leading)
                    .transition(.opacity)
            }
        }
        .padding(8)
        .animation(.easeOut(duration: 0.1), value: url == nil)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}
