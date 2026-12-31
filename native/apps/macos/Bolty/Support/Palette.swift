// Generated from design/tokens.json by `bun run tokens`. Do not edit.
import SwiftUI

struct Palette: Equatable {
    let dark: Bool
    let bg, bg2, bg3, panel, line, line2, ink, ink2, ink3, ink4, accent, accentSoft, accent2, warn, caution, star, find, findCurrent, mailInk, mailLink: Color

    static let light = Palette(
        dark: false,
        bg: Color(hex: 0xFBFAF9),
        bg2: Color(hex: 0xF4F3F1),
        bg3: Color(hex: 0xECEBE8),
        panel: Color(hex: 0xFFFFFF),
        line: Color(hex: 0xE6E4E2),
        line2: Color(hex: 0xD9D7D4),
        ink: Color(hex: 0x1D1A17),
        ink2: Color(hex: 0x4B4743),
        ink3: Color(hex: 0x7E7976),
        ink4: Color(hex: 0xA8A3A0),
        accent: Color(hex: 0x496DC3),
        accentSoft: Color(hex: 0xE5EFFF),
        accent2: Color(hex: 0x33854A),
        warn: Color(hex: 0xD74745),
        caution: Color(hex: 0xF3B01D),
        star: Color(hex: 0xCD9C1F),
        find: Color(hex: 0xFEE484),
        findCurrent: Color(hex: 0xFFA538),
        mailInk: Color(hex: 0x111111),
        mailLink: Color(hex: 0x1A66D2)
    )

    static let dark = Palette(
        dark: true,
        bg: Color(hex: 0x232529),
        bg2: Color(hex: 0x2A2D32),
        bg3: Color(hex: 0x34383E),
        panel: Color(hex: 0x232529),
        line: Color(hex: 0x33363C),
        line2: Color(hex: 0x3D4148),
        ink: Color(hex: 0xE6E8EB),
        ink2: Color(hex: 0xB5B7BB),
        ink3: Color(hex: 0x83868B),
        ink4: Color(hex: 0x5E6165),
        accent: Color(hex: 0x83A3EA),
        accentSoft: Color(hex: 0x212D47),
        accent2: Color(hex: 0x53A367),
        warn: Color(hex: 0xE2726B),
        caution: Color(hex: 0xF7C243),
        star: Color(hex: 0xD7AA42),
        find: Color(hex: 0x644C10),
        findCurrent: Color(hex: 0xB46200),
        mailInk: Color(hex: 0xFAFAFA),
        mailLink: Color(hex: 0x8AB4F8)
    )

    /// Every drop shadow.
    static let shadow = Color(hex: 0x1A1512)
}
