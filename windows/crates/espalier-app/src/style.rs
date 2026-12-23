// Bridges espalier-theme's tokens to GPUI: colors, the theme's faces at
// their scale, and the floating card's ring and shadow.

use espalier_theme::{Color, Dynamic, Theme, Weight};
use gpui::{point, px, BoxShadow, FontWeight, Hsla, Rgba, Styled};

/// A token color as GPUI's.
pub fn hsla(color: Color) -> Hsla {
    Rgba { r: color.r, g: color.g, b: color.b, a: color.a }.into()
}

/// Reads tokens for the current appearance.
pub trait ThemeExt {
    fn col(&self, color: Dynamic) -> Hsla;
}

impl ThemeExt for Theme {
    fn col(&self, color: Dynamic) -> Hsla {
        hsla(self.c(color))
    }
}

/// The theme's text face at `size` (scaled as the Mac scales it) and
/// `weight`.
pub fn sans<E: Styled>(el: E, theme: &Theme, size: f32, weight: Weight) -> E {
    let fonts = theme.definition.fonts;
    el.font_family(fonts.text_family)
        .text_size(px(size * fonts.text_scale))
        .font_weight(FontWeight(drawn_weight(theme, weight)))
}

/// The weight the text face draws `weight` at: Frost's Regular is its
/// Medium.
pub fn drawn_weight(theme: &Theme, weight: Weight) -> f32 {
    f32::from(if weight == 400 { theme.definition.fonts.text_regular } else { weight })
}

/// The theme's code face at `size` and `weight`.
pub fn mono<E: Styled>(el: E, theme: &Theme, size: f32, weight: Weight) -> E {
    let fonts = theme.definition.fonts;
    el.font_family(fonts.code_family)
        .text_size(px(size * fonts.code_scale))
        .font_weight(FontWeight(weight as f32))
}

/// A sentence with a path or a name in the code face.
pub(crate) fn with_mono(before: &str, name: &str, after: &str, theme: &Theme) -> gpui::StyledText {
    let fonts = theme.definition.fonts;
    let color = theme.col(theme.definition.text3);
    let run = |text: &str, family: &'static str| gpui::TextRun {
        len: text.len(),
        font: gpui::Font { weight: FontWeight(drawn_weight(theme, 400)), ..gpui::font(family) },
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    gpui::StyledText::new(format!("{before}{name}{after}")).with_runs(vec![run(before, fonts.text_family), run(name, fonts.code_family), run(after, fonts.text_family)])
}

/// A floating card's ring and soft shadow: the raised shadow 1 down,
/// blurred 3, and the raised ring as a hairline around it.
/// The lip a filled capsule stands on: a deeper shade of its fill.
pub fn lip(t: &Theme, fill: espalier_theme::Color) -> Hsla {
    hsla(fill.blended(if t.is_dark() { 0.45 } else { 0.3 }, espalier_theme::Color::BLACK))
}

pub fn card_shadow(theme: &Theme) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: theme.col(theme.definition.raised_shadow),
            offset: point(px(0.), px(1.)),
            blur_radius: px(3.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: theme.col(theme.definition.raised_ring),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: false,
        },
    ]
}

/// Whether Windows' "Animation effects" setting is off.
pub fn reduces_motion() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
    let mut animates = windows::core::BOOL(1);
    // SAFETY: this setting is read into a BOOL, which outlives the call.
    let read = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut animates).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    read.is_ok() && !animates.as_bool()
}

/// How a sheet, an alert or a toast comes in; at once with reduced motion.
pub fn entrance() -> gpui::Animation {
    let lasts = std::time::Duration::from_millis(if reduces_motion() { 1 } else { 220 });
    gpui::Animation::new(lasts).with_easing(gpui::ease_out_quint())
}
