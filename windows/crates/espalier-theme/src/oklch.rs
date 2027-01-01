// Colors in OKLCH, which puts colors that look alike near each other
// (`OKLCH` in BackgroundTints.swift): a palette's inks made from its accent,
// a background tint's surfaces, and the distance between two hues.

use crate::{Appearance, BackgroundTint, Color};

#[derive(Clone, Copy)]
struct Lab {
    lightness: f64,
    a: f64,
    b: f64,
}

/// Linear light.
#[derive(Clone, Copy)]
struct Rgb {
    r: f64,
    g: f64,
    b: f64,
}

impl Rgb {
    fn of(c: Color) -> Self {
        fn linear(v: f32) -> f64 {
            let v = v as f64;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        }
        Self { r: linear(c.r), g: linear(c.g), b: linear(c.b) }
    }

    fn is_in_gamut(self) -> bool {
        [self.r, self.g, self.b].iter().all(|v| (-1e-6..=1. + 1e-6).contains(v))
    }

    fn color(self) -> Color {
        fn encoded(v: f64) -> f32 {
            let v = v.clamp(0., 1.);
            (if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1. / 2.4) - 0.055 }) as f32
        }
        Color { r: encoded(self.r), g: encoded(self.g), b: encoded(self.b), a: 1. }
    }

    fn luminance(self) -> f64 {
        0.2126 * self.r + 0.7152 * self.g + 0.0722 * self.b
    }

    fn lab(self) -> Lab {
        let Self { r, g, b } = self;
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        Lab {
            lightness: 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            a: 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
            b: 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
        }
    }
}

impl Lab {
    /// From a lightness, a chroma, and a hue in degrees.
    fn polar(lightness: f64, chroma: f64, hue: f64) -> Self {
        let hue = hue.to_radians();
        Self { lightness, a: chroma * hue.cos(), b: chroma * hue.sin() }
    }

    fn rgb(self) -> Rgb {
        let l = (self.lightness + 0.3963377774 * self.a + 0.2158037573 * self.b).powi(3);
        let m = (self.lightness - 0.1055613458 * self.a - 0.0638541728 * self.b).powi(3);
        let s = (self.lightness - 0.0894841775 * self.a - 1.2914855480 * self.b).powi(3);
        Rgb {
            r: 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
            g: -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
            b: -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
        }
    }
}

/// The largest value between `low` and `high` that `holds`, which it does
/// from `low` up to some point.
fn largest(mut low: f64, mut high: f64, holds: impl Fn(f64) -> bool) -> f64 {
    for _ in 0..40 {
        let middle = (low + high) / 2.;
        if holds(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

/// A color's hue in degrees.
pub fn hue(color: Color) -> f64 {
    let lab = Rgb::of(color).lab();
    let degrees = lab.b.atan2(lab.a).to_degrees();
    if degrees < 0. { degrees + 360. } else { degrees }
}

pub fn chroma(color: Color) -> f64 {
    let lab = Rgb::of(color).lab();
    lab.a.hypot(lab.b)
}

pub fn lightness(color: Color) -> f64 {
    Rgb::of(color).lab().lightness
}

pub fn hue_distance(first: f64, second: f64) -> f64 {
    let difference = (first - second).abs() % 360.;
    difference.min(360. - difference)
}

/// The color at a lightness and hue, with as much of the chroma as sRGB has
/// there.
pub fn color(lightness: f64, chroma: f64, hue: f64) -> Color {
    let at = |chroma: f64| Lab::polar(lightness, chroma, hue).rgb();
    if at(chroma).is_in_gamut() {
        return at(chroma).color();
    }
    at(largest(0., chroma, |c| at(c).is_in_gamut())).color()
}

/// `source` at another lightness, with its chroma times `chroma_factor`.
pub fn adjusted(source: Color, to: impl Fn(f64) -> f64, chroma_factor: f64) -> Color {
    color(to(lightness(source)).clamp(0., 1.), chroma(source) * chroma_factor, hue(source))
}

/// The color with its chroma times `factor`, or as much of that as sRGB has.
pub fn saturated(source: Color, factor: f64) -> Color {
    let original = Rgb::of(source).lab();
    let at = |scale: f64| Lab { lightness: original.lightness, a: original.a * scale, b: original.b * scale }.rgb();
    if at(factor).is_in_gamut() {
        return at(factor).color();
    }
    at(largest(1., factor, |s| at(s).is_in_gamut())).color()
}

/// An opaque surface in the tint's hue at its own luminance; one too near
/// white to carry the hue is as light as the hue allows.
pub(crate) fn tinted(source: Color, tint: BackgroundTint, appearance: Appearance) -> Color {
    if source.a != 1. {
        return source;
    }
    let rgb = Rgb::of(source);
    let chroma = tint.chroma(rgb.lab().lightness, appearance == Appearance::Dark);
    let hue = tint.hue().unwrap_or(0.);
    let at = |lightness: f64| Lab::polar(lightness, chroma, hue).rgb();
    let target = rgb.luminance();
    let mut lightness = largest(0., 1., |l| at(l).luminance() < target);
    if !at(lightness).is_in_gamut() && target > 0.5 {
        lightness = largest(0., lightness, |l| at(l).is_in_gamut());
    }
    at(lightness).color()
}

/// The WCAG contrast of two opaque colors.
pub fn contrast(first: Color, second: Color) -> f64 {
    let (a, b) = (Rgb::of(first).luminance(), Rgb::of(second).luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
