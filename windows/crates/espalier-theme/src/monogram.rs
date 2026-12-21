// Monograms, the avatar wherever a real one isn't loaded: the person's
// initials on their own color, a hue from their email
// (DesignSystem/Monogram.swift).

use crate::{Color, Dynamic};

/// The first letters of the first and last words of the name, uppercased
/// ("Joe Bloggs" → "JB"); one letter for a one-word name; the email's first
/// letter when there's no name; empty when there's neither.
pub fn initials(name: &str, email: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '.' | '_'))
        .filter(|w| w.chars().next().is_some_and(char::is_alphabetic))
        .collect();
    if let Some(first) = words.first().and_then(|w| w.chars().next()) {
        let mut out: String = first.to_uppercase().collect();
        if words.len() > 1 {
            if let Some(last) = words.last().and_then(|w| w.chars().next()) {
                out.extend(last.to_uppercase());
            }
        }
        return out;
    }
    email.chars().find(|c| c.is_alphabetic()).map(|c| c.to_uppercase().collect()).unwrap_or_default()
}

/// The person's hue, 0 to 1: FNV-1a over their email, ignoring case, else
/// their name, so a person has one color everywhere.
pub fn hue(name: &str, email: &str) -> f64 {
    let email = email.trim().to_lowercase();
    let key = if email.is_empty() { name.trim().to_string() } else { email };
    let mut hash: u32 = 2_166_136_261;
    for byte in key.bytes() {
        hash = (hash ^ byte as u32).wrapping_mul(16_777_619);
    }
    (hash % 360) as f64 / 360.0
}

/// The person's color: the OKLCH hue of their hue's pure color, at the
/// monograms' lightness and chroma (0.64 and 0.12 in light, 0.52 and 0.09
/// in dark), with as much of that chroma as sRGB holds.
pub fn color(name: &str, email: &str) -> Dynamic {
    let h = hue(name, email);
    let pure = hsb_pure(h);
    let oklch_hue = crate::branch_colors::hue_of(pure);
    Dynamic::new(oklch(0.64, 0.12, oklch_hue), oklch(0.52, 0.09, oklch_hue))
}

/// The sRGB color of `hue` (0 to 1) at full saturation and brightness.
fn hsb_pure(hue: f64) -> Color {
    let h = (hue * 6.0) % 6.0;
    let x = 1.0 - ((h % 2.0) - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    Color { r: r as f32, g: g as f32, b: b as f32, a: 1.0 }
}

/// An OKLCH color, its chroma reduced until it's in sRGB.
fn oklch(lightness: f64, chroma: f64, hue: f64) -> Color {
    let radians = hue.to_radians();
    let at = |c: f64| linear_rgb(lightness, c * radians.cos(), c * radians.sin());
    let in_gamut = |rgb: (f64, f64, f64)| [rgb.0, rgb.1, rgb.2].iter().all(|v| *v >= -1e-6 && *v <= 1.0 + 1e-6);
    let rgb = if in_gamut(at(chroma)) {
        at(chroma)
    } else {
        let (mut low, mut high) = (0.0, chroma);
        for _ in 0..40 {
            let middle = (low + high) / 2.0;
            if in_gamut(at(middle)) { low = middle } else { high = middle }
        }
        at(low)
    };
    let encode = |v: f64| {
        let v = v.clamp(0.0, 1.0);
        (if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }) as f32
    };
    Color { r: encode(rgb.0), g: encode(rgb.1), b: encode(rgb.2), a: 1.0 }
}

fn linear_rgb(l: f64, a: f64, b: f64) -> (f64, f64, f64) {
    let cube = |v: f64| v * v * v;
    let l_ = cube(l + 0.3963377774 * a + 0.2158037573 * b);
    let m_ = cube(l - 0.1055613458 * a - 0.0638541728 * b);
    let s_ = cube(l - 0.0894841775 * a - 1.2914855480 * b);
    (
        4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
        -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
        -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_take_the_first_and_last_words() {
        assert_eq!(initials("Joe Bloggs", ""), "JB");
        assert_eq!(initials("Priya van der Raman", ""), "PR");
        assert_eq!(initials("cher", ""), "C");
        assert_eq!(initials("", "7maya@example.com"), "M");
        assert_eq!(initials("", ""), "");
    }

    #[test]
    fn a_persons_color_ignores_the_emails_case() {
        assert_eq!(color("A", "Maya@Example.com"), color("B", "maya@example.com"));
    }
}
