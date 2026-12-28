// The colors a look draws in: the Mac's (EspalierUI's DefaultTheme) as
// plain values, with its surfaces in the background tint.

import EspalierLink
import EspalierPhoneData
import Foundation
import SwiftUI

nonisolated public struct Theme: Sendable, Hashable {
    public let look: Look

    // Surfaces.
    /// Behind the cards.
    public let backdrop: ThemeColor
    /// Cards.
    public let card: ThemeColor
    public let field: ThemeColor
    public let hunk: ThemeColor
    public let line: ThemeColor
    public let line2: ThemeColor
    /// Quiet buttons.
    public let control: ThemeColor
    public let segment: ThemeColor
    public let shadow: ThemeColor
    public let scrim: ThemeColor

    // Text.
    public let text: ThemeColor
    public let text2: ThemeColor
    public let text3: ThemeColor

    // The palette.
    public let accent: ThemeColor
    public let ink: ThemeColor
    public let prominent: ThemeColor
    public let prominentText: ThemeColor
    /// What a prominent button stands on.
    public let lip: ThemeColor
    public let destructive: ThemeColor
    public let destructiveLip: ThemeColor

    // Status and code.
    public let added = ThemeColor(0x2F8A4C, 0x7FD49A)
    public let deleted = ThemeColor(0xD8432F, 0xFF8B78)
    public let modified = ThemeColor(0xB97800, 0xF5C451)
    public let orange = ThemeColor(0xD9690F, 0xFFA35C)
    public let blue = ThemeColor(0x3D6FE0, 0x86A8FF)
    public let violet = ThemeColor(0x8A4FD0, 0xC59BFF)
    public let pink = ThemeColor(0xC2347F, 0xF57FB8)
    public let green = ThemeColor(0x3B9152, 0x86D79E)
    public let teal = ThemeColor(0x13858A, 0x5ECFCF)
    public let comment = ThemeColor(0xA08A73, 0x8C7A69)
    public let punctuation = ThemeColor(0x8A7764, 0xA8978A)

    /// The default look's.
    public static let standard = Theme(Look())

    public init(_ look: Look) {
        self.look = look
        func surface(_ light: UInt32, _ dark: UInt32) -> ThemeColor {
            guard look.background != .own else {
                return ThemeColor(light, dark)
            }
            return ThemeColor(
                light: OKLCH.tinted(RGBA(light), look.background, isDark: false),
                dark: OKLCH.tinted(RGBA(dark), look.background, isDark: true)
            )
        }
        backdrop = surface(0xF2EADB, 0x1D1814)
        card = surface(0xFFFBF3, 0x2A231D)
        field = surface(0xF5EDDF, 0x352C25)
        hunk = surface(0xF4EEE6, 0x30281F)
        line = surface(0xEEE4D3, 0x3A3029)
        line2 = surface(0xE0D3BE, 0x463A31)
        control = surface(0xFFFDF8, 0x3A3028)
        segment = surface(0xFFFDF8, 0x4F4237)
        shadow = ThemeColor(light: RGBA(0x6B4A22, alpha: 0.10), dark: RGBA(0x000000, alpha: 0.35))
        scrim = ThemeColor(light: RGBA(0x3A2A18, alpha: 0.28), dark: RGBA(0x000000, alpha: 0.55))
        text = ThemeColor(0x2B2119, 0xF6ECDF)
        text2 = ThemeColor(0x7A6858, 0xBCAA97)
        text3 = ThemeColor(0xAA9784, 0x806F60)

        let palette = PaletteColors(look.palette)
        accent = palette.accent
        ink = palette.ink
        prominent = palette.prominent
        prominentText = palette.prominentText
        let black = ThemeColor(0x000000, 0x000000)
        lip = palette.prominent.mixed(with: black, light: 0.24, dark: 0.27)
        destructive = ThemeColor(0xD9352C, 0xD23A30)
        destructiveLip = destructive.mixed(with: black, light: 0.24, dark: 0.3)
    }

    public func tone(_ tone: BranchTone) -> ThemeColor {
        switch tone {
        case .orange: orange
        case .pink: pink
        case .violet: violet
        case .blue: blue
        case .green: green
        case .cyan: teal
        }
    }

    public func status(_ status: FileStatus) -> ThemeColor {
        switch status {
        case .added: added
        case .modified, .conflicted: modified
        case .deleted: deleted
        case .renamed, .copied: violet
        }
    }

    public func mark(_ tone: MarkTone) -> ThemeColor {
        switch tone {
        case .accent: accent
        case .orange: orange
        case .plum: pink
        case .warning: modified
        case .failure: deleted
        case .success: added
        case .secondary: text2
        case .tertiary: text3
        }
    }

    public func token(_ kind: LinkTokenKind) -> ThemeColor {
        switch kind {
        case .keyword: pink
        case .string: added
        case .comment: comment
        case .number: orange
        case .type: teal
        case .function: ink
        case .punctuation: punctuation
        }
    }

    /// Text in a tint of `color`, on its pill.
    public func pillText(_ color: ThemeColor) -> ThemeColor {
        color.mixed(with: text, light: 0.16, dark: 0.16)
    }

    public func pillFill(_ color: ThemeColor) -> ThemeColor {
        color.alpha(0.16, 0.24)
    }

    /// The palette's swatch in Settings: White's is its fill, as its accent
    /// is ink on light surfaces.
    public static func swatch(_ palette: PhonePalette) -> ThemeColor {
        let colors = PaletteColors(palette)
        return palette == .white ? colors.prominent : colors.accent
    }

    /// The background's swatch: the soft fill as light draws it, its tint
    /// three times as strong, so tints this faint tell apart.
    public static func swatch(_ tint: BackgroundTint) -> ThemeColor {
        let fill = RGBA(0xF0E6D5)
        let tinted = tint == .own ? fill : OKLCH.tinted(fill, tint, isDark: false)
        let swatch = OKLCH.adjusted(tinted, lightness: { $0 }, chroma: 3)
        return ThemeColor(light: swatch, dark: swatch)
    }
}

extension EnvironmentValues {
    /// The colors the app draws in.
    @Entry public var theme = Theme.standard
}
