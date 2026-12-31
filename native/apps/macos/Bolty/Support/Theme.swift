import AppKit
import CoreText
import SwiftUI

extension Color {
    init(hex: UInt32, opacity: Double = 1) {
        self.init(
            .sRGB,
            red: Double((hex >> 16) & 0xFF) / 255,
            green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255,
            opacity: opacity
        )
    }

    /// `#rrggbb`, as Gmail gives label colours.
    init?(hexString: String) {
        guard let hex = UInt32(hexString.trimmingCharacters(in: ["#"]), radix: 16), hexString.count == 7 else { return nil }
        self.init(hex: hex)
    }
}

extension EnvironmentValues {
    @Entry var palette: Palette = .dark
    /// `clamp(32px, 7vw, 120px)`: the list's horizontal inset.
    @Entry var gutter: CGFloat = 32
}

// MARK: - Type

enum BoltyFont {
    enum Weight {
        case regular, medium, semibold, bold

        var calibre: String {
            switch self {
            case .regular: "Regular"
            case .medium: "Medium"
            case .semibold: "Semibold"
            case .bold: "Bold"
            }
        }

        var system: Font.Weight {
            switch self {
            case .regular: .regular
            case .medium: .medium
            case .semibold: .semibold
            case .bold: .bold
            }
        }
    }

    /// Calibre ships Regular/Medium/Semibold/Bold; CSS 450 resolves to Medium.
    static func sans(_ size: CGFloat, _ weight: Weight = .regular, italic: Bool = false) -> Font {
        var name = "Calibre-\(weight.calibre)"
        if italic {
            name = weight == .medium ? "Calibre-MediumItalic" : "Calibre-RegularItalic"
        }
        return .custom(name, fixedSize: size)
    }

    static func mono(_ size: CGFloat, _ weight: Weight = .regular) -> Font {
        Font.custom("JetBrainsMono-Regular", fixedSize: size).weight(weight.system)
    }

    static func nsSans(_ size: CGFloat, _ weight: Weight = .regular) -> NSFont {
        NSFont(name: "Calibre-\(weight.calibre)", size: size) ?? .systemFont(ofSize: size)
    }

    /// The message being written, the size sent mail reads at (`.plain-body` in email_render.rs).
    static var message: NSFont { nsSans(16) }

    static func registerBundled() {
        let urls = ["otf", "ttf"].flatMap { Bundle.main.urls(forResourcesWithExtension: $0, subdirectory: nil) ?? [] }
        CTFontManagerRegisterFontURLs(urls as CFArray, .process, true, nil)
    }
}

// MARK: - Motion

extension AnyTransition {
    /// Fades in while growing to its size; leaves the same way, quicker (extension: motion.ts `settle`).
    /// The animation belongs to the transition: animating the state change instead also animates the
    /// view's layout, which stretched the selection bar in from the window's width.
    static func settle(from scale: CGFloat, enter: Double, leave: Double, anchor: UnitPoint = .center) -> AnyTransition {
        let settle = AnyTransition.opacity.combined(with: .scale(scale: scale, anchor: anchor))
        return .asymmetric(
            insertion: settle.animation(.timingCurve(0.23, 1, 0.32, 1, duration: enter)),
            removal: settle.animation(.timingCurve(0.23, 1, 0.32, 1, duration: leave))
        )
    }
}

// MARK: - Primitives

/// Bolty's 1.5px-stroke icon set (Icon.svelte), compiled into the asset catalog.
struct Icon: View {
    let name: String
    var size: CGFloat = 16

    init(_ name: String, size: CGFloat = 16) {
        self.name = name
        self.size = size
    }

    var body: some View {
        Image("icon.\(name)")
            .resizable()
            .renderingMode(.template)
            .interpolation(.high)
            .frame(width: size, height: size)
    }
}

/// KeyCap.svelte: modifier glyphs become icons.
struct KeyCap: View {
    let char: String
    var size: CGFloat = 11
    @Environment(\.palette) private var p

    private static let glyphs = ["⇧": "shift", "⌘": "command", "⏎": "enter", "⇥": "tab", "⌥": "option", "→": "arrowright"]

    var body: some View {
        Group {
            if let icon = Self.glyphs[char] {
                Icon(icon, size: size)
            } else {
                Text(char).font(BoltyFont.mono(10, .semibold))
            }
        }
        .padding(.horizontal, 5)
        .frame(minWidth: 18, minHeight: 18)
        .foregroundStyle(p.ink3)
        .background(p.panel, in: .rect(cornerRadius: 4))
        .overlay {
            RoundedRectangle(cornerRadius: 4).strokeBorder(p.line2)
        }
    }
}

/// `active:scale-[0.97]` press feedback without any button chrome.
struct PressableStyle: ButtonStyle {
    var scale: CGFloat = 0.97

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .contentShape(.rect)
            .scaleEffect(configuration.isPressed ? scale : 1)
            .pointerStyle(.link)
    }
}

/// Unstyled button that still shows the pointing-hand cursor, like every clickable surface.
struct ClickableStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.pointerStyle(.link)
    }
}

extension ButtonStyle where Self == ClickableStyle {
    static var clickable: ClickableStyle { ClickableStyle() }
}

extension ButtonStyle where Self == PressableStyle {
    static var pressable: PressableStyle { PressableStyle() }
}

/// Hover-aware foreground for text buttons (`text-ink-4 hover:text-ink-2`).
struct HoverTint: ViewModifier {
    let normal: Color
    let hover: Color
    @State private var hovering = false

    func body(content: Content) -> some View {
        content
            .foregroundStyle(hovering ? hover : normal)
            .onHover { hovering = $0 }
    }
}

extension View {
    func hoverTint(_ normal: Color, _ hover: Color) -> some View {
        modifier(HoverTint(normal: normal, hover: hover))
    }

    /// Tailwind-style uppercase micro label.
    func microLabel(_ size: CGFloat = 10, _ weight: BoltyFont.Weight = .semibold, tracking: CGFloat = 1.1, color: Color) -> some View {
        font(BoltyFont.sans(size, weight)).tracking(tracking).textCase(.uppercase).foregroundStyle(color)
    }
}

/// Row background that lights up on hover (`hover:bg-bg-3`).
struct HoverBackground: ViewModifier {
    let color: Color
    var radius: CGFloat = 7
    var active = false
    @State private var hovering = false

    func body(content: Content) -> some View {
        content
            .background((hovering || active) ? color : .clear, in: .rect(cornerRadius: radius))
            // The whole highlight takes clicks, not just the glyphs; a clear background isn't hit-tested.
            .contentShape(.rect(cornerRadius: radius))
            .onHover { hovering = $0 }
    }
}

extension View {
    func hoverBackground(_ color: Color, radius: CGFloat = 7, active: Bool = false) -> some View {
        modifier(HoverBackground(color: color, radius: radius, active: active))
    }
}

/// BoltySymbol.svelte: the embossed mark on dark, the flat mark in ink on light.
struct BoltySymbol: View {
    @Environment(\.palette) private var p
    let height: CGFloat

    var body: some View {
        if p.dark {
            Image("bolty-symbol").resizable().scaledToFit().frame(height: height)
        } else {
            Image("bolty-symbol-flat").resizable().renderingMode(.template).scaledToFit().frame(height: height)
                .foregroundStyle(p.ink)
        }
    }
}
