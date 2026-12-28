// A color, light and dark, as plain values. SwiftUI resolves it as it draws,
// from the view's color scheme; UIKit and Core Graphics take a side of it.

import CoreGraphics
import Foundation
import SwiftUI

/// An sRGB color.
nonisolated public struct RGBA: Sendable, Hashable {
    public var red: Double
    public var green: Double
    public var blue: Double
    public var alpha: Double

    public init(red: Double, green: Double, blue: Double, alpha: Double = 1) {
        self.red = red
        self.green = green
        self.blue = blue
        self.alpha = alpha
    }

    public init(_ hex: UInt32, alpha: Double = 1) {
        self.init(
            red: Double(hex >> 16 & 0xFF) / 255, green: Double(hex >> 8 & 0xFF) / 255, blue: Double(hex & 0xFF) / 255,
            alpha: alpha
        )
    }

    public func opacity(_ alpha: Double) -> RGBA {
        RGBA(red: red, green: green, blue: blue, alpha: self.alpha * alpha)
    }

    /// `fraction` of `other` mixed in, in sRGB.
    public func mixed(with other: RGBA, _ fraction: Double) -> RGBA {
        func mix(_ a: Double, _ b: Double) -> Double { a + (b - a) * fraction }
        return RGBA(red: mix(red, other.red), green: mix(green, other.green), blue: mix(blue, other.blue), alpha: mix(alpha, other.alpha))
    }

    public var cgColor: CGColor {
        CGColor(srgbRed: red, green: green, blue: blue, alpha: alpha)
    }

    public var color: Color {
        Color(.sRGB, red: red, green: green, blue: blue, opacity: alpha)
    }
}

/// A color in light and in dark.
nonisolated public struct ThemeColor: Sendable, Hashable, ShapeStyle {
    public var light: RGBA
    public var dark: RGBA

    public init(light: RGBA, dark: RGBA) {
        self.light = light
        self.dark = dark
    }

    public init(_ light: UInt32, _ dark: UInt32) {
        self.init(light: RGBA(light), dark: RGBA(dark))
    }

    public func resolve(in environment: EnvironmentValues) -> Color {
        self[environment.colorScheme == .dark].color
    }

    /// The color in dark, or in light.
    public subscript(isDark: Bool) -> RGBA {
        isDark ? dark : light
    }

    /// The color at an alpha in light and another in dark.
    public func alpha(_ light: Double, _ dark: Double) -> ThemeColor {
        ThemeColor(light: self.light.opacity(light), dark: self.dark.opacity(dark))
    }

    public func mixed(with other: ThemeColor, light: Double, dark: Double) -> ThemeColor {
        ThemeColor(light: self.light.mixed(with: other.light, light), dark: self.dark.mixed(with: other.dark, dark))
    }
}
