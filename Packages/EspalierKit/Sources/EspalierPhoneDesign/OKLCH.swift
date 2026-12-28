// OKLab in polar form, for the background tints and the palettes: the Mac's
// arithmetic (EspalierUI's BackgroundTints) on plain values.

import Foundation

nonisolated enum OKLCH {
    /// An opaque color in `tint`, at its own luminance where the tint can
    /// reach it.
    static func tinted(_ color: RGBA, _ tint: BackgroundTint, isDark: Bool) -> RGBA {
        let source = Linear(color)
        let chroma = tint.chroma(lightness: Lab(source).lightness, isDark: isDark)
        let hue = (tint.hue ?? 0) * .pi / 180
        func at(_ lightness: Double) -> Linear {
            Linear(Lab(lightness: lightness, a: chroma * cos(hue), b: chroma * sin(hue)))
        }
        // The lightness at which the tinted color has the color's
        // luminance, which rises with lightness.
        let target = source.luminance
        var lightness = search(0, 1) { at($0).luminance < target }
        if !at(lightness).isInGamut, target > 0.5 {
            // Too near white for the hue: as light as it can be.
            lightness = search(0, lightness) { at($0).isInGamut }
        }
        return at(lightness).color
    }

    /// `color` with its lightness changed by `lightness` and `chroma` times
    /// its chroma, or as much as sRGB holds there.
    static func adjusted(_ color: RGBA, lightness change: (Double) -> Double, chroma factor: Double) -> RGBA {
        let source = Lab(Linear(color))
        let lightness = min(max(change(source.lightness), 0), 1)
        func at(_ scale: Double) -> Linear {
            Linear(Lab(lightness: lightness, a: source.a * scale, b: source.b * scale))
        }
        guard !at(factor).isInGamut else {
            return at(factor).color
        }
        return at(search(0, factor) { at($0).isInGamut }).color
    }

    /// The highest value from `low` to `high` that `holds`, which holds up
    /// to some point.
    private static func search(_ low: Double, _ high: Double, _ holds: (Double) -> Bool) -> Double {
        var low = low
        var high = high
        for _ in 0..<40 {
            let middle = (low + high) / 2
            if holds(middle) {
                low = middle
            } else {
                high = middle
            }
        }
        return low
    }

    struct Lab {
        var lightness: Double
        var a: Double
        var b: Double

        init(lightness: Double, a: Double, b: Double) {
            self.lightness = lightness
            self.a = a
            self.b = b
        }

        init(_ rgb: Linear) {
            let l = cbrt(0.4122214708 * rgb.red + 0.5363325363 * rgb.green + 0.0514459929 * rgb.blue)
            let m = cbrt(0.2119034982 * rgb.red + 0.6806995451 * rgb.green + 0.1073969566 * rgb.blue)
            let s = cbrt(0.0883024619 * rgb.red + 0.2817188376 * rgb.green + 0.6299787005 * rgb.blue)
            lightness = 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s
            a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s
            b = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s
        }
    }

    /// Linear sRGB.
    struct Linear {
        var red: Double
        var green: Double
        var blue: Double

        init(_ color: RGBA) {
            func decoded(_ channel: Double) -> Double {
                channel <= 0.04045 ? channel / 12.92 : pow((channel + 0.055) / 1.055, 2.4)
            }
            red = decoded(color.red)
            green = decoded(color.green)
            blue = decoded(color.blue)
        }

        init(_ lab: Lab) {
            func cube(_ value: Double) -> Double { value * value * value }
            let l = cube(lab.lightness + 0.3963377774 * lab.a + 0.2158037573 * lab.b)
            let m = cube(lab.lightness - 0.1055613458 * lab.a - 0.0638541728 * lab.b)
            let s = cube(lab.lightness - 0.0894841775 * lab.a - 1.2914855480 * lab.b)
            red = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s
            green = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s
            blue = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s
        }

        var isInGamut: Bool {
            [red, green, blue].allSatisfy { $0 >= -1e-6 && $0 <= 1 + 1e-6 }
        }

        var luminance: Double {
            0.2126 * red + 0.7152 * green + 0.0722 * blue
        }

        /// The color, its channels clamped to sRGB.
        var color: RGBA {
            func encoded(_ channel: Double) -> Double {
                let channel = min(max(channel, 0), 1)
                return channel <= 0.0031308 ? 12.92 * channel : 1.055 * pow(channel, 1 / 2.4) - 0.055
            }
            return RGBA(red: encoded(red), green: encoded(green), blue: encoded(blue))
        }
    }
}
