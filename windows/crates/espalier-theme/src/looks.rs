// The look: the design theme, the palette, and the background tint, each
// picked in Settings (Look.swift, Palettes.swift, BackgroundTints.swift,
// FrostTheme.swift).

use serde::{Deserialize, Serialize};

use crate::{oklch, Appearance, BranchTones, Color, Dynamic, Fonts, GraphStyle, Palette, Radii, Syntax, ThemeDefinition, Tone, Tones};

/// How the app looks: its layout, shapes, fonts, and marks, and where it
/// puts the palette's colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DesignTheme {
    #[default]
    Default,
    Frost,
}

/// The accent color and the colors made from it, in Settings' order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DesignPalette {
    /// Windows' accent color.
    System,
    #[default]
    Blueberry,
    Slate,
    Iris,
    Lagoon,
    Plum,
    Tangerine,
    Magenta,
    Volt,
    White,
}

/// The tint of a theme's backgrounds, in Settings' order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackgroundTint {
    /// The theme's own backgrounds.
    #[default]
    Own,
    Neutral,
    Warm,
    Cool,
    Sage,
    Rose,
    Lavender,
}

impl DesignTheme {
    pub const ALL: [Self; 2] = [Self::Default, Self::Frost];

    pub fn title(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Frost => "Frost",
        }
    }
}

impl DesignPalette {
    pub const ALL: [Self; 10] = [
        Self::System, Self::Blueberry, Self::Slate, Self::Iris, Self::Lagoon,
        Self::Plum, Self::Tangerine, Self::Magenta, Self::Volt, Self::White,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Blueberry => "Blueberry",
            Self::Slate => "Slate",
            Self::Iris => "Iris",
            Self::Lagoon => "Lagoon",
            Self::Plum => "Plum",
            Self::Tangerine => "Tangerine",
            Self::Magenta => "Magenta",
            Self::Volt => "Volt",
            Self::White => "White",
        }
    }

    /// The palette's name, and the theme it's made for.
    pub fn summary(self) -> String {
        match self {
            Self::System => "Your PC's accent color".into(),
            Self::Blueberry | Self::Slate => format!("{}, made for the Default theme", self.title()),
            Self::Iris => format!("{}, made for the Frost theme", self.title()),
            _ => self.title().into(),
        }
    }

    /// The palette's colors; `system` is Windows' accent color.
    fn colors(self, system: Color) -> Source {
        let f = Dynamic::fixed;
        let from = Source::from_accent;
        match self {
            // Deepened in light, under white text.
            Self::System => {
                let accent = Dynamic::new(system, system);
                let deep = Color { r: system.r * 0.88, g: system.g * 0.88, b: system.b * 0.88, a: 1. };
                Source { prominent: Dynamic::new(deep, system), marks: Marks::White, ..from(accent) }
            }
            Self::Blueberry => {
                let p = Palette::BLUEBERRY;
                Source { ink: p.ink, deep_ink: p.deep_ink, prominent: p.prominent, prominent_text: p.prominent_text, marks: Marks::Color(p.marks), ..from(p.accent) }
            }
            Self::Slate => from(f(0x4B5C74, 0x95A6BE)),
            Self::Iris => from(f(0x5B43E8, 0x8B7CF6)),
            Self::Lagoon => Source {
                ink: f(0x096C7C, 0x5CC6D6),
                deep_ink: f(0x075E6C, 0x93DCE7),
                prominent: f(0x0A6F80, 0x0E8094),
                ..from(f(0x0B7A8C, 0x5CC6D6))
            },
            Self::Plum => from(f(0x781E98, 0xCA8DEF)),
            Self::Tangerine => Source {
                ink: f(0xC2470A, 0xFF9A5E),
                deep_ink: f(0xA63C06, 0xFFB386),
                prominent: f(0xFF6A1F, 0xFF7A2E),
                prominent_text: f(0x1B0F05, 0x1B0F05),
                marks: Marks::Color(f(0x1B0F05, 0x1B0F05)),
                ..from(f(0xF25C0F, 0xFF8A47))
            },
            Self::Magenta => Source {
                ink: f(0xAE1F71, 0xF47FBF),
                deep_ink: f(0x941A60, 0xF8A6D2),
                prominent: f(0xC2247E, 0xD62C8C),
                ..from(f(0xC2247E, 0xF062B0))
            },
            Self::Volt => Source {
                ink: f(0x548100, 0xC2F75B),
                deep_ink: f(0x3B6600, 0xDAF99E),
                prominent: f(0xAFEC32, 0xACE92C),
                prominent_text: f(0x152502, 0x152502),
                marks: Marks::Color(f(0x152502, 0x152502)),
                ..from(f(0x6E9E00, 0xB5EF32))
            },
            // White wouldn't show as a line or a link on light surfaces, so
            // what's drawn in the accent is ink there.
            Self::White => {
                let ink = f(0x2B2119, 0xFFF9EE);
                Source {
                    ink,
                    deep_ink: ink,
                    prominent: f(0xFFFFFF, 0xFFF9EE),
                    prominent_text: f(0x2B2119, 0x16130F),
                    marks: Marks::Color(f(0xFFF9EE, 0x16130F)),
                    ..from(ink)
                }
            }
        }
    }
}

/// The color of marks drawn on the accent, a checkbox's check.
enum Marks {
    /// White, but on a near-white accent.
    White,
    /// White in light, the theme's background in dark.
    WhiteOnDeep,
    Color(Dynamic),
}

/// A palette before its marks are matched to a theme's background.
struct Source {
    accent: Dynamic,
    ink: Dynamic,
    deep_ink: Dynamic,
    prominent: Dynamic,
    prominent_text: Dynamic,
    marks: Marks,
}

/// White on an accent paler than this wouldn't show.
const WHITE_MARK_CONTRAST: f64 = 1.3;

impl Source {
    /// What a palette doesn't set, made from its accent.
    fn from_accent(accent: Dynamic) -> Self {
        Self {
            accent,
            ink: Dynamic::new(oklch::adjusted(accent.light, |l| l - 0.035, 0.93), oklch::adjusted(accent.dark, |l| l + 0.03, 0.88)),
            deep_ink: Dynamic::new(oklch::adjusted(accent.light, |l| l - 0.088, 0.84), oklch::adjusted(accent.dark, |_| 0.83, 0.6)),
            prominent: Dynamic::new(accent.light, oklch::adjusted(accent.light, |l| l.max(0.56), 1.)),
            prominent_text: Dynamic::new(Color::WHITE, Color::WHITE),
            marks: Marks::WhiteOnDeep,
        }
    }

    fn palette(self, background: Dynamic) -> Palette {
        let white = |accent: Color, background: Color| if oklch::contrast(Color::WHITE, accent) >= WHITE_MARK_CONTRAST { Color::WHITE } else { background };
        Palette {
            accent: self.accent,
            ink: self.ink,
            deep_ink: self.deep_ink,
            prominent: self.prominent,
            prominent_text: self.prominent_text,
            marks: match self.marks {
                Marks::White => Dynamic::new(white(self.accent.light, background.light), white(self.accent.dark, background.dark)),
                Marks::WhiteOnDeep => Dynamic::new(Color::WHITE, background.dark),
                Marks::Color(color) => color,
            },
        }
    }
}

impl BackgroundTint {
    pub const ALL: [Self; 7] = [Self::Own, Self::Neutral, Self::Warm, Self::Cool, Self::Sage, Self::Rose, Self::Lavender];

    pub fn title(self) -> &'static str {
        match self {
            Self::Own => "Default",
            Self::Neutral => "Neutral",
            Self::Warm => "Warm",
            Self::Cool => "Cool",
            Self::Sage => "Sage",
            Self::Rose => "Rose",
            Self::Lavender => "Lavender",
        }
    }

    pub(crate) fn hue(self) -> Option<f64> {
        match self {
            Self::Own | Self::Neutral => None,
            Self::Warm => Some(75.),
            Self::Cool => Some(250.),
            Self::Sage => Some(150.),
            Self::Rose => Some(10.),
            Self::Lavender => Some(300.),
        }
    }

    /// A surface's chroma, which grows with its depth.
    pub(crate) fn chroma(self, lightness: f64, is_dark: bool) -> f64 {
        match self.hue() {
            None => 0.,
            Some(_) if is_dark => 0.07 * lightness,
            Some(_) => 0.006 + 0.18 * (1. - lightness),
        }
    }

    /// Default's highlighter on the tints its yellow sits badly on.
    fn highlighter(self) -> Option<Dynamic> {
        match self {
            Self::Cool => Some(Dynamic::wash(0x4C8DFF, 0.20, 0x6FA8FF, 0.20)),
            Self::Sage => Some(Dynamic::wash(0x2DB56C, 0.22, 0x57D18C, 0.17)),
            Self::Rose => Some(Dynamic::wash(0xFF5F8F, 0.20, 0xFF7FA6, 0.18)),
            Self::Lavender => Some(Dynamic::wash(0xA070FF, 0.20, 0xB794FF, 0.20)),
            Self::Own | Self::Neutral | Self::Warm => None,
        }
    }
}

/// The design theme, the palette, and the background tint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub theme: DesignTheme,
    pub palette: DesignPalette,
    pub background: BackgroundTint,
}

impl Look {
    /// The look's colors and shapes; `system` is Windows' accent color.
    pub fn definition(self, system: Color) -> ThemeDefinition {
        let source = self.palette.colors(system);
        let own_background = |palette: Palette| match self.theme {
            DesignTheme::Default => ThemeDefinition::default_theme(palette),
            DesignTheme::Frost => ThemeDefinition::frost(palette),
        };
        // The marks are drawn against the background, as tinted.
        let background = own_background(Palette::BLUEBERRY).tinted(self.background).background;
        own_background(source.palette(background)).tinted(self.background).apart_from_accent()
    }
}

impl ThemeDefinition {
    /// The surfaces in the tint's hue. Washes stay as they are and take the
    /// tint from what's under them.
    fn tinted(mut self, tint: BackgroundTint) -> Self {
        if tint == BackgroundTint::Own {
            return self;
        }
        for color in [
            &mut self.background, &mut self.sidebar, &mut self.field, &mut self.hunk, &mut self.line, &mut self.line2,
            &mut self.quiet, &mut self.soft, &mut self.quiet_control, &mut self.segment_selection, &mut self.backdrop,
        ] {
            *color = Dynamic::new(oklch::tinted(color.light, tint, Appearance::Light), oklch::tinted(color.dark, tint, Appearance::Dark));
        }
        if let Some(highlighter) = tint.highlighter().filter(|_| self.design == DesignTheme::Default) {
            self.selection = highlighter;
            self.sidebar_selection = highlighter;
        }
        self
    }

    /// Frost: quiet and precise. Near-white and near-black surfaces, a
    /// neutral wash for every selection, and ink for the prominent action.
    pub const fn frost(palette: Palette) -> Self {
        use frost_colors::*;
        Self {
            design: DesignTheme::Frost,
            palette: Palette { prominent: Dynamic::fixed(0x232328, 0xEBEBEF), prominent_text: Dynamic::fixed(0xFFFFFF, 0x0A0A0A), ..palette },
            background: Dynamic::fixed(0xFFFFFF, 0x0A0A0A),
            sidebar: Dynamic::fixed(0xEBEBED, 0x171717),
            field: Dynamic::wash(0x000000, 0.035, 0xFFFFFF, 0.035),
            hunk: Dynamic::wash(0x3A5378, 0.07, 0x7592BD, 0.05),
            hover: Dynamic::wash(0x1A1A1A, 0.06, 0xEBEBEB, 0.11),
            line: Dynamic::wash(0x000000, 0.10, 0xFFFFFF, 0.08),
            line2: Dynamic::wash(0x000000, 0.17, 0xFFFFFF, 0.14),
            quiet: Dynamic::fixed(0xFFFFFF, 0x1C1C1E),
            soft: Dynamic::fixed(0xDDDDE0, 0x303033),
            quiet_control: Dynamic::fixed(0xEAEAEC, 0x222224),
            segment_selection: Dynamic::fixed(0xFFFFFF, 0x333336),
            scrim: Dynamic::wash(0x000000, 0.2, 0x000000, 0.6),
            backdrop: Dynamic::fixed(0xF3F3F5, 0x0D0D0D),
            raised_shadow: Dynamic::wash(0x000000, 0.08, 0x000000, 0.),
            raised_ring: Dynamic::wash(0x000000, 0.06, 0xFFFFFF, 0.08),
            text: Dynamic::fixed(0x303035, 0xE8E8EA),
            text2: Dynamic::fixed(0x62626A, 0xA9A9AE),
            text3: Dynamic::fixed(0x8B8B93, 0x6F6F75),
            link: palette.accent,
            accent_faint_alpha: (0.06, 0.10),
            accent_mid_alpha: (0.16, 0.24),
            text_selection_alpha: (0.16, 0.24),
            selection: SELECTION,
            add: Dynamic::fixed(0x15803D, 0x34D399),
            delete: Dynamic::fixed(0xDC2626, 0xF87171),
            modified: Dynamic::fixed(0xA16207, 0xFACC15),
            renamed: VIOLET,
            renamed_near_accent: BLUE,
            conflict_ours: CYAN,
            conflict_theirs: ORANGE,
            destructive: DESTRUCTIVE,
            diff_line_strength: (1., 1.),
            syntax: Syntax {
                keyword: IRIS,
                string: Dynamic::fixed(0x15803D, 0x34D399),
                comment: Dynamic::fixed(0x6B7280, 0x8A8A92),
                number: Dynamic::fixed(0xA16207, 0xFACC15),
                type_name: VIOLET,
                function: BLUE,
                operator_or_punctuation: Dynamic::fixed(0x52525B, 0xA1A1AA),
            },
            tones: Tones { pink: PINK, violet: VIOLET, orange: ORANGE, green: GREEN, blue: BLUE, cyan: CYAN },
            branch_tones: &[
                BranchTones { trunk: CYAN, tones: &[Tone::Orange, Tone::Pink, Tone::Violet, Tone::Blue, Tone::Green] },
                BranchTones { trunk: GREEN, tones: &[Tone::Orange, Tone::Pink, Tone::Violet, Tone::Blue, Tone::Cyan] },
            ],
            sidebar_selection: SELECTION,
            sidebar_selection_text: Dynamic::fixed(0x303035, 0xE8E8EA),
            sidebar_selection_icon: Dynamic::fixed(0x303035, 0xE8E8EA),
            sidebar_selection_is_bold: false,
            section_label_size: 12.,
            section_label_weight: 500,
            radii: Radii { row: 8., card: 12., small: 5., tag: 5. },
            commit_title_size: 16.,
            commit_title_weight: 600,
            quiet_button_weight: 400,
            prominent_button_weight: 500,
            graph: GraphStyle { line_width: 2., lane_pitch: 15. },
            ref_tag_alpha: (0.10, 0.16),
            ref_tag_text_mix: (0.30, 0.15),
            ref_tag_ink: 0x000000,
            control_lip: 0.,
            scroll_edge_fade: 24.,
            fonts: Fonts { text_family: "Geist", text_scale: 1., text_regular: 500, code_family: "Geist Mono", code_scale: 1. },
        }
    }

    pub const fn is_frost(&self) -> bool {
        matches!(self.design, DesignTheme::Frost)
    }

    /// Height of a pane's header row.
    pub const fn pane_header_height(&self) -> f32 {
        if self.is_frost() { 40. } else { 46. }
    }

    /// The swatch a palette shows as.
    pub fn palette_swatch(&self, palette: DesignPalette) -> Dynamic {
        // White's accent is ink on light surfaces.
        if palette == DesignPalette::White { Dynamic::fixed(0xFFFFFF, 0xFFF9EE) } else { self.palette.accent }
    }

    /// The swatch a background tint shows as: its fills, their tint made
    /// easier to see.
    pub fn background_swatch(&self) -> Color {
        oklch::saturated(self.soft.light, 3.)
    }
}

/// The destructive button's fills; the second beside a red accent.
pub const DESTRUCTIVE: [Dynamic; 2] = [Dynamic::fixed(0xD9352C, 0xD23A30), Dynamic::fixed(0xCF2257, 0xD42F62)];

/// Frost's branch and code colors.
mod frost_colors {
    pub use super::DESTRUCTIVE;
    use super::Dynamic;
    pub const IRIS: Dynamic = Dynamic::fixed(0x5B43E8, 0x8B7CF6);
    pub const VIOLET: Dynamic = Dynamic::fixed(0x7E22CE, 0xC084FC);
    pub const BLUE: Dynamic = Dynamic::fixed(0x2563EB, 0x60A5FA);
    pub const CYAN: Dynamic = Dynamic::fixed(0x0E7490, 0x22D3EE);
    pub const GREEN: Dynamic = Dynamic::fixed(0x15803D, 0x4ADE80);
    pub const ORANGE: Dynamic = Dynamic::fixed(0xDB6A00, 0xFB923C);
    pub const PINK: Dynamic = Dynamic::fixed(0xD02F9B, 0xF472B6);
    /// Every selection: one neutral wash.
    pub const SELECTION: Dynamic = Dynamic::wash(0x1A1A1A, 0.10, 0xEBEBEB, 0.16);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_looks() -> impl Iterator<Item = Look> {
        DesignTheme::ALL.into_iter().flat_map(|theme| {
            DesignPalette::ALL.into_iter().flat_map(move |palette| BackgroundTint::ALL.into_iter().map(move |background| Look { theme, palette, background }))
        })
    }

    #[test]
    fn text_and_marks_read_in_every_look() {
        for look in all_looks() {
            let d = look.definition(Color::hex(0x0078D4));
            for appearance in [Appearance::Light, Appearance::Dark] {
                let c = |color: Dynamic| color.resolve(appearance);
                let text = oklch::contrast(c(d.text), c(d.background));
                assert!(text >= 7., "{look:?} {appearance:?} text {text:.2}");
                let marks = oklch::contrast(c(d.palette.marks), c(d.palette.accent));
                assert!(marks >= 2.5, "{look:?} {appearance:?} marks {marks:.2}");
            }
        }
    }

    #[test]
    fn a_tint_keeps_a_surfaces_luminance() {
        for tint in BackgroundTint::ALL {
            let source = Color::hex(0xF2EADB);
            let made = oklch::tinted(source, tint, Appearance::Light);
            assert!(oklch::contrast(source, made) < 1.02, "{tint:?}");
            if let Some(hue) = tint.hue() {
                assert!(oklch::hue_distance(oklch::hue(made), hue) < 2., "{tint:?}");
            }
        }
    }

    #[test]
    fn the_trunk_stands_apart_from_every_accent() {
        for look in all_looks() {
            let d = look.definition(Color::hex(0x0078D4));
            let accent = d.palette.accent.light;
            if oklch::chroma(accent) < 0.03 {
                continue;
            }
            {
                let color = d.trunk();
                assert!(oklch::hue_distance(oklch::hue(color.light), oklch::hue(accent)) >= 25., "{look:?}");
            }
        }
    }
}
