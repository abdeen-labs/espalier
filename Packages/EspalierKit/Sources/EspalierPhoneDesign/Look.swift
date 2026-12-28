// The look's two choices, as in the Mac's Settings ▸ Appearance: a palette
// and a background tint. The Mac's System palette is its accent color,
// which an iPhone hasn't, so it isn't here.

import EspalierLink
import Foundation
import SwiftUI

nonisolated public enum PhonePalette: String, Sendable, Hashable, CaseIterable, Codable {
    case blueberry, slate, iris, lagoon, plum, tangerine, magenta, volt, white

    public var title: String {
        rawValue.capitalized
    }
}

nonisolated public enum BackgroundTint: String, Sendable, Hashable, CaseIterable, Codable {
    /// Espalier's own cream and cocoa.
    case own
    case neutral, warm, cool, sage, rose, lavender

    public var title: String {
        self == .own ? "Default" : rawValue.capitalized
    }

    /// The tint's hue, in degrees; nil for Espalier's own and Neutral.
    var hue: Double? {
        switch self {
        case .own, .neutral: nil
        case .warm: 75
        case .cool: 250
        case .sage: 150
        case .rose: 10
        case .lavender: 300
        }
    }

    func chroma(lightness: Double, isDark: Bool) -> Double {
        guard hue != nil else {
            return 0
        }
        return isDark ? 0.07 * lightness : 0.006 + 0.18 * (1 - lightness)
    }
}

/// The palette and the background tint.
nonisolated public struct Look: Sendable, Hashable {
    public var palette: PhonePalette
    public var background: BackgroundTint

    public init(palette: PhonePalette = .blueberry, background: BackgroundTint = .own) {
        self.palette = palette
        self.background = background
    }

    /// The look of stored names, the default for one that's unknown.
    public init(paletteName: String?, backgroundName: String?) {
        self.init(
            palette: paletteName.flatMap(PhonePalette.init) ?? .blueberry,
            background: backgroundName.flatMap(BackgroundTint.init) ?? .own
        )
    }
}

/// A palette's colors.
nonisolated struct PaletteColors: Sendable {
    let accent: ThemeColor
    /// Links and text in the accent's color.
    let ink: ThemeColor
    /// The prominent fill, and the text on it.
    let prominent: ThemeColor
    let prominentText: ThemeColor

    init(_ palette: PhonePalette) {
        let cream = ThemeColor(0xFFF9EE, 0x16130F)
        switch palette {
        case .blueberry:
            self.init(accent: ThemeColor(0x3D5BD9, 0x8FA2FF), ink: ThemeColor(0x3350C9, 0xA3B2FF), prominent: ThemeColor(0x3D5BD9, 0x7F94FF), text: cream)
        case .slate:
            self.init(accent: ThemeColor(0x4B5C74, 0x95A6BE))
        case .iris:
            self.init(accent: ThemeColor(0x5B43E8, 0x8B7CF6))
        case .lagoon:
            self.init(accent: ThemeColor(0x0B7A8C, 0x5CC6D6), ink: ThemeColor(0x096C7C, 0x5CC6D6), prominent: ThemeColor(0x0A6F80, 0x0E8094))
        case .plum:
            self.init(accent: ThemeColor(0x781E98, 0xCA8DEF))
        case .tangerine:
            self.init(accent: ThemeColor(0xF25C0F, 0xFF8A47), ink: ThemeColor(0xC2470A, 0xFF9A5E), prominent: ThemeColor(0xFF6A1F, 0xFF7A2E), text: ThemeColor(0x1B0F05, 0x1B0F05))
        case .magenta:
            self.init(accent: ThemeColor(0xC2247E, 0xF062B0), ink: ThemeColor(0xAE1F71, 0xF47FBF), prominent: ThemeColor(0xC2247E, 0xD62C8C))
        case .volt:
            self.init(accent: ThemeColor(0x6E9E00, 0xB5EF32), ink: ThemeColor(0x548100, 0xC2F75B), prominent: ThemeColor(0xAFEC32, 0xACE92C), text: ThemeColor(0x152502, 0x152502))
        case .white:
            let ink = ThemeColor(0x2B2119, 0xFFF9EE)
            self.init(accent: ink, ink: ink, prominent: ThemeColor(0xFFFFFF, 0xFFF9EE), text: ThemeColor(0x2B2119, 0x16130F))
        }
    }

    /// What a palette doesn't set is made from its accent, as on the Mac.
    private init(accent: ThemeColor, ink: ThemeColor? = nil, prominent: ThemeColor? = nil, text: ThemeColor = ThemeColor(0xFFFFFF, 0xFFFFFF)) {
        self.accent = accent
        self.ink = ink ?? ThemeColor(
            light: OKLCH.adjusted(accent.light, lightness: { $0 - 0.035 }, chroma: 0.93),
            dark: OKLCH.adjusted(accent.dark, lightness: { $0 + 0.03 }, chroma: 0.88)
        )
        self.prominent = prominent ?? ThemeColor(
            light: accent.light,
            dark: OKLCH.adjusted(accent.light, lightness: { max($0, 0.56) }, chroma: 1)
        )
        prominentText = text
    }
}
