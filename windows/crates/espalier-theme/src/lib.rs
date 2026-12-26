//! Espalier's design tokens for the Windows build. The values are the Mac
//! app's (`EspalierUI/DesignSystem`): Default's colors in
//! `Themes/DefaultTheme.swift`, Blueberry's in `Themes/Palettes.swift`, and
//! the metrics in `Metrics.swift`. `docs/DESIGN.md` is the look.

pub mod branch_colors;
mod looks;
pub mod oklch;
pub mod fonts;
pub mod monogram;

pub use branch_colors::{BranchColors, BranchTones, Tone, TrackPalette};

pub use looks::{BackgroundTint, DesignPalette, DesignTheme, Look};

/// An sRGB color with straight alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    /// An opaque color from `0xRRGGBB`.
    pub const fn hex(hex: u32) -> Self {
        Self::hex_alpha(hex, 1.0)
    }

    /// A color from `0xRRGGBB` at `alpha`.
    pub const fn hex_alpha(hex: u32, alpha: f32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as f32 / 255.0,
            g: ((hex >> 8) & 0xFF) as f32 / 255.0,
            b: (hex & 0xFF) as f32 / 255.0,
            a: alpha,
        }
    }

    /// This color at `alpha`.
    pub const fn with_alpha(self, alpha: f32) -> Self {
        Self { a: alpha, ..self }
    }

    pub const BLACK: Self = Self::hex(0x000000);
    pub const WHITE: Self = Self::hex(0xFFFFFF);

    /// This color blended `fraction` of the way to `other`, as AppKit's
    /// `blended(withFraction:of:)` does: per component, alpha included.
    pub fn blended(self, fraction: f32, other: Self) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * fraction;
        Self { r: mix(self.r, other.r), g: mix(self.g, other.g), b: mix(self.b, other.b), a: mix(self.a, other.a) }
    }

    /// This color drawn over an opaque `base`.
    pub fn over(self, base: Self) -> Self {
        let mix = |top: f32, bottom: f32| top * self.a + bottom * (1.0 - self.a);
        Self { r: mix(self.r, base.r), g: mix(self.g, base.g), b: mix(self.b, base.b), a: 1.0 }
    }
}

/// Light or dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Appearance {
    #[default]
    Light,
    Dark,
}

/// A color's light and dark values (`.espalierDynamic` on the Mac).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dynamic {
    pub light: Color,
    pub dark: Color,
}

impl Dynamic {
    pub const fn new(light: Color, dark: Color) -> Self {
        Self { light, dark }
    }

    /// `ThemeColor.fixed` and `.surface`: opaque hex values.
    pub const fn fixed(light: u32, dark: u32) -> Self {
        Self::new(Color::hex(light), Color::hex(dark))
    }

    /// `ThemeColor.wash`: a translucent wash of a color.
    pub const fn wash(light: u32, light_alpha: f32, dark: u32, dark_alpha: f32) -> Self {
        Self::new(Color::hex_alpha(light, light_alpha), Color::hex_alpha(dark, dark_alpha))
    }

    /// This color's alpha set per appearance (`ThemeColor.wash(color, l, d)`).
    pub const fn at_alpha(self, light: f32, dark: f32) -> Self {
        Self::new(self.light.with_alpha(light), self.dark.with_alpha(dark))
    }

    pub fn resolve(self, appearance: Appearance) -> Color {
        match appearance {
            Appearance::Light => self.light,
            Appearance::Dark => self.dark,
        }
    }
}

/// A palette: an accent and the colors made from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub accent: Dynamic,
    /// Links and counts in the accent's color.
    pub ink: Dynamic,
    /// A selected item's title on the accent's wash.
    pub deep_ink: Dynamic,
    /// The prominent button's fill and text.
    pub prominent: Dynamic,
    pub prominent_text: Dynamic,
    /// Marks drawn on the accent (a checkbox's check).
    pub marks: Dynamic,
}

impl Palette {
    /// Blueberry, Default's palette: a juicy blue, with cream text and marks.
    pub const BLUEBERRY: Self = Self {
        accent: Dynamic::fixed(0x3D5BD9, 0x8FA2FF),
        ink: Dynamic::fixed(0x3350C9, 0xA3B2FF),
        deep_ink: Dynamic::fixed(0x253E9E, 0xC4CEFF),
        prominent: Dynamic::fixed(0x3D5BD9, 0x7F94FF),
        prominent_text: Dynamic::fixed(0xFFF9EE, 0x16130F),
        marks: Dynamic::fixed(0xFFF9EE, 0x16130F),
    };
}

/// Corner radii (`ThemeRadii`). `f32::INFINITY` is fully rounded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    pub row: f32,
    pub card: f32,
    pub small: f32,
    pub tag: f32,
}

/// A font weight on the 100 to 900 scale.
pub type Weight = u16;

/// The theme's fonts: family names as the bundled files name them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fonts {
    pub text_family: &'static str,
    /// Sizes are scaled so the face reads at about the system font's size.
    pub text_scale: f32,
    /// The weight Regular is drawn at.
    pub text_regular: Weight,
    pub code_family: &'static str,
    pub code_scale: f32,
}

/// The graph's strokes (`GraphStyle`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphStyle {
    pub line_width: f32,
    pub lane_pitch: f32,
}

/// Every color, size, and face a theme sets (`ThemeDefinition`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeDefinition {
    pub design: DesignTheme,
    pub palette: Palette,
    /// The panes' cards.
    pub background: Dynamic,
    pub sidebar: Dynamic,
    pub field: Dynamic,
    pub hunk: Dynamic,
    pub hover: Dynamic,
    pub line: Dynamic,
    pub line2: Dynamic,
    pub quiet: Dynamic,
    pub soft: Dynamic,
    pub quiet_control: Dynamic,
    pub segment_selection: Dynamic,
    pub scrim: Dynamic,
    /// The window behind the cards.
    pub backdrop: Dynamic,
    pub raised_shadow: Dynamic,
    pub raised_ring: Dynamic,
    pub text: Dynamic,
    pub text2: Dynamic,
    pub text3: Dynamic,
    /// Links' text.
    pub link: Dynamic,
    /// The accent's faint and mid washes, light and dark alphas.
    pub accent_faint_alpha: (f32, f32),
    pub accent_mid_alpha: (f32, f32),
    pub text_selection_alpha: (f32, f32),
    pub selection: Dynamic,
    pub add: Dynamic,
    pub delete: Dynamic,
    pub modified: Dynamic,
    pub renamed: Dynamic,
    pub renamed_near_accent: Dynamic,
    pub conflict_ours: Dynamic,
    pub conflict_theirs: Dynamic,
    /// The destructive button's fill, then the one beside a red accent.
    pub destructive: [Dynamic; 2],
    /// How much stronger added and deleted lines' bands are, light and dark.
    pub diff_line_strength: (f32, f32),
    pub syntax: Syntax,
    pub tones: Tones,
    /// The trunks the theme can draw, each with the tones beside it; the
    /// first apart from the accent is used.
    pub branch_tones: &'static [BranchTones],
    pub sidebar_selection: Dynamic,
    pub sidebar_selection_text: Dynamic,
    /// The selected row's symbol.
    pub sidebar_selection_icon: Dynamic,
    pub sidebar_selection_is_bold: bool,
    pub section_label_size: f32,
    pub section_label_weight: Weight,
    pub radii: Radii,
    pub commit_title_size: f32,
    pub commit_title_weight: Weight,
    pub quiet_button_weight: Weight,
    pub prominent_button_weight: Weight,
    pub graph: GraphStyle,
    /// Ref tags' fill alpha and how far their text mixes toward ink.
    pub ref_tag_alpha: (f32, f32),
    pub ref_tag_text_mix: (f32, f32),
    pub ref_tag_ink: u32,
    /// The height of a capsule button's lip.
    pub control_lip: f32,
    pub scroll_edge_fade: f32,
    pub fonts: Fonts,
}

/// Code colors (`syntaxColors`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Syntax {
    pub keyword: Dynamic,
    pub string: Dynamic,
    pub comment: Dynamic,
    pub number: Dynamic,
    pub type_name: Dynamic,
    pub function: Dynamic,
    pub operator_or_punctuation: Dynamic,
}

/// The hues branches and places take (`ToneColors`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tones {
    pub pink: Dynamic,
    pub violet: Dynamic,
    pub orange: Dynamic,
    pub green: Dynamic,
    pub blue: Dynamic,
    pub cyan: Dynamic,
}

/// Default's status, branch, and code colors.
pub mod orchard {
    use super::Dynamic;
    pub const LEAF: Dynamic = Dynamic::fixed(0x2F8A4C, 0x7FD49A);
    pub const TOMATO: Dynamic = Dynamic::fixed(0xD8432F, 0xFF8B78);
    pub const HONEY: Dynamic = Dynamic::fixed(0xB97800, 0xF5C451);
    pub const GRAPE: Dynamic = Dynamic::fixed(0x8A4FD0, 0xC59BFF);
    pub const PLUM: Dynamic = Dynamic::fixed(0xC2347F, 0xF57FB8);
    pub const TEAL: Dynamic = Dynamic::fixed(0x13858A, 0x5ECFCF);
    pub const APRICOT: Dynamic = Dynamic::fixed(0xD9690F, 0xFFA35C);
    pub const BLUE: Dynamic = Dynamic::fixed(0x3D6FE0, 0x86A8FF);
    pub const LEAF_TONE: Dynamic = Dynamic::fixed(0x3B9152, 0x86D79E);
    /// Every selection: a butter-yellow highlight (a honey glow in dark).
    pub const BUTTER: Dynamic = Dynamic::wash(0xFFC21A, 0.30, 0xFFB830, 0.17);
}

impl ThemeDefinition {
    /// Default: playful and creamy. Cream cards on an oat backdrop,
    /// espresso ink, and the butter highlight for every selection.
    pub const fn default_theme(palette: Palette) -> Self {
        use orchard::*;
        Self {
            design: DesignTheme::Default,
            palette,
            background: Dynamic::fixed(0xFFFBF3, 0x2A231D),
            sidebar: Dynamic::fixed(0xF2EADB, 0x1D1814),
            field: Dynamic::fixed(0xF5EDDF, 0x352C25),
            hunk: Dynamic::fixed(0xF4EEE6, 0x30281F),
            hover: Dynamic::wash(0x6B4A22, 0.06, 0xFFE7C2, 0.06),
            line: Dynamic::fixed(0xEEE4D3, 0x3A3029),
            line2: Dynamic::fixed(0xE0D3BE, 0x463A31),
            quiet: Dynamic::fixed(0xFFFBF3, 0x322A23),
            soft: Dynamic::fixed(0xF0E6D5, 0x352C25),
            quiet_control: Dynamic::fixed(0xFFFDF8, 0x3A3028),
            segment_selection: Dynamic::fixed(0xFFFDF8, 0x40352C),
            scrim: Dynamic::wash(0x3A2A18, 0.22, 0x000000, 0.5),
            backdrop: Dynamic::fixed(0xF2EADB, 0x1D1814),
            raised_shadow: Dynamic::wash(0x6B4A22, 0.10, 0x000000, 0.35),
            raised_ring: Dynamic::wash(0x6B4A22, 0.07, 0xFFE7C2, 0.06),
            text: Dynamic::fixed(0x2B2119, 0xF6ECDF),
            text2: Dynamic::fixed(0x7A6858, 0xBCAA97),
            text3: Dynamic::fixed(0xAA9784, 0x806F60),
            link: palette.ink,
            accent_faint_alpha: (0.06, 0.10),
            accent_mid_alpha: (0.18, 0.26),
            text_selection_alpha: (0.18, 0.28),
            selection: BUTTER,
            add: LEAF,
            delete: TOMATO,
            modified: HONEY,
            renamed: GRAPE,
            renamed_near_accent: PLUM,
            conflict_ours: TEAL,
            conflict_theirs: APRICOT,
            destructive: looks::DESTRUCTIVE,
            diff_line_strength: (1.35, 1.1),
            syntax: Syntax {
                keyword: PLUM,
                string: LEAF,
                comment: Dynamic::fixed(0xA08A73, 0x8C7A69),
                number: APRICOT,
                type_name: TEAL,
                function: palette.ink,
                operator_or_punctuation: Dynamic::fixed(0x8A7764, 0xA8978A),
            },
            tones: Tones { pink: PLUM, violet: GRAPE, orange: APRICOT, green: LEAF_TONE, blue: BLUE, cyan: TEAL },
            branch_tones: &[
                BranchTones { trunk: TEAL, tones: &[Tone::Orange, Tone::Pink, Tone::Violet, Tone::Blue, Tone::Green] },
                BranchTones { trunk: LEAF_TONE, tones: &[Tone::Orange, Tone::Pink, Tone::Violet, Tone::Blue, Tone::Cyan] },
            ],
            sidebar_selection: BUTTER,
            sidebar_selection_text: Dynamic::fixed(0x2B2119, 0xFFF2DA),
            sidebar_selection_icon: palette.accent,
            sidebar_selection_is_bold: true,
            section_label_size: 12.0,
            section_label_weight: 700,
            radii: Radii { row: 12.0, card: 18.0, small: 6.0, tag: f32::INFINITY },
            commit_title_size: 20.0,
            commit_title_weight: 700,
            quiet_button_weight: 600,
            prominent_button_weight: 700,
            graph: GraphStyle { line_width: 3.0, lane_pitch: 17.0 },
            ref_tag_alpha: (0.16, 0.24),
            ref_tag_text_mix: (0.38, 0.20),
            ref_tag_ink: 0x2B2119,
            control_lip: 3.0,
            scroll_edge_fade: 24.0,
            fonts: Fonts {
                // Allo, as DirectWrite names its weights (fonts.rs).
                text_family: fonts::ALLO_FAMILY_ON_WINDOWS,
                text_scale: 1.02,
                text_regular: 400,
                code_family: "Maple Mono NL",
                code_scale: 1.04,
            },
        }
    }
}

/// A theme resolved for one appearance: what views read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub definition: ThemeDefinition,
    pub appearance: Appearance,
    /// The diff's code size, as a share of its own.
    pub code_zoom: f32,
}

impl Theme {
    pub const fn new(definition: ThemeDefinition, appearance: Appearance) -> Self {
        Self { definition, appearance, code_zoom: 1. }
    }

    /// Default in Blueberry, the look a new install opens in.
    pub const fn default_look(appearance: Appearance) -> Self {
        Self::new(ThemeDefinition::default_theme(Palette::BLUEBERRY), appearance)
    }

    pub fn is_dark(&self) -> bool {
        self.appearance == Appearance::Dark
    }

    /// Resolves a token for this theme's appearance.
    pub fn c(&self, color: Dynamic) -> Color {
        color.resolve(self.appearance)
    }

    pub fn accent(&self) -> Color {
        self.c(self.definition.palette.accent)
    }

    /// The accent's faint wash.
    pub fn accent_faint(&self) -> Color {
        let (l, d) = self.definition.accent_faint_alpha;
        self.c(self.definition.palette.accent.at_alpha(l, d))
    }

    /// The accent's mid wash: the current branch's count pill, a ref pill.
    pub fn accent_mid(&self) -> Color {
        let (l, d) = self.definition.accent_mid_alpha;
        self.c(self.definition.palette.accent.at_alpha(l, d))
    }

    /// A candy pill's fill in a tint of `color`.
    pub fn ref_tag_fill(&self, color: Dynamic) -> Color {
        let (l, d) = self.definition.ref_tag_alpha;
        self.c(color.at_alpha(l, d))
    }

    /// A candy pill's text: its color mixed toward the ink in light and
    /// toward white in dark.
    pub fn ref_tag_text(&self, color: Dynamic) -> Color {
        let (l, d) = self.definition.ref_tag_text_mix;
        match self.appearance {
            Appearance::Light => color.light.blended(l, Color::hex(self.definition.ref_tag_ink)),
            Appearance::Dark => color.dark.blended(d, Color::WHITE),
        }
    }
}

/// Fixed spacing and sizes (`Metrics`).
pub mod metrics {
    pub const GRID: f32 = 4.0;
    pub const INSET_SMALL: f32 = 8.0;
    pub const INSET_MEDIUM: f32 = 12.0;
    pub const INSET_LARGE: f32 = 16.0;
    pub const SYMBOL_WIDTH: f32 = 16.0;
    pub const SHEET_RADIUS: f32 = 22.0;

    /// Control heights.
    pub mod control {
        pub const SMALL: f32 = 26.0;
        pub const REGULAR: f32 = 28.0;
        pub const TOOLBAR: f32 = 32.0;
        pub const LARGE: f32 = 34.0;
    }

    pub mod toolbar {
        pub const HEIGHT: f32 = 52.0;
        pub const SEARCH_WIDTH: f32 = 250.0;
        pub const SEARCH_SPACING: f32 = 10.0;
    }

    pub mod sidebar {
        pub const ROW_INSET: f32 = 10.0;
        pub const ROW_PADDING: f32 = 8.0;
        pub const DOT_SIZE: f32 = 8.0;
        pub const GLYPH_SIZE: f32 = 18.0;
    }

    pub mod window {
        pub const DEFAULT_WIDTH: f32 = 1280.0;
        pub const DEFAULT_HEIGHT: f32 = 820.0;
        pub const MINIMUM_WIDTH: f32 = 960.0;
        pub const MINIMUM_HEIGHT: f32 = 600.0;
    }

    /// A resizable column's widths.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct ColumnWidth {
        pub min: f32,
        pub ideal: f32,
        pub max: f32,
    }

    pub mod columns {
        use super::ColumnWidth;
        pub const SIDEBAR: ColumnWidth = ColumnWidth { min: 200.0, ideal: 240.0, max: 320.0 };
        pub const CHANGES_FILE_LIST: ColumnWidth = ColumnWidth { min: 260.0, ideal: 320.0, max: 480.0 };
        pub const SIMPLE_LIST: ColumnWidth = ColumnWidth { min: 260.0, ideal: 320.0, max: 480.0 };
        pub const GRAPH_LIST: ColumnWidth = ColumnWidth { min: 320.0, ideal: 420.0, max: 900.0 };
        pub const COMMIT_FILE_LIST: ColumnWidth = ColumnWidth { min: 180.0, ideal: 200.0, max: 320.0 };
        pub const DIFF_MINIMUM: f32 = 400.0;
        pub const INSPECTOR: ColumnWidth = ColumnWidth { min: 260.0, ideal: 300.0, max: 380.0 };
    }

    pub mod graph {
        pub const COMPRESSED_LANE_PITCH: f32 = 9.0;
        pub const MAX_UNCOMPRESSED_LANES: usize = 12;
        pub const LEADING_INSET: f32 = 12.0;
        pub const TRAILING_INSET: f32 = 6.0;
        pub const MINIMUM_COLUMN_WIDTH: f32 = 36.0;
        pub const MAXIMUM_COLUMN_WIDTH: f32 = 186.0;
        pub const COMPRESSED_NODE_SCALE: f32 = 0.65;
        pub const BEND_FRACTION: f32 = 0.28;
        pub const AVATAR_SIZE: f32 = 16.0;
        pub const ROW_AVATAR_SIZE: f32 = 20.0;
        pub const SPACING: f32 = 10.0;
        pub const TRAILING_PADDING: f32 = 12.0;
    }
}

/// macOS's text styles at the default text size, which Typography's roles
/// are relative to.
pub mod text_style {
    pub const TITLE: f32 = 22.0;
    pub const TITLE3: f32 = 15.0;
    pub const HEADLINE: f32 = 13.0;
    pub const BODY: f32 = 13.0;
    pub const CALLOUT: f32 = 12.0;
    pub const SUBHEADLINE: f32 = 11.0;
    pub const CAPTION: f32 = 10.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blending_moves_each_component_by_the_fraction() {
        let mid = Color::hex(0x000000).blended(0.5, Color::hex(0xFFFFFF));
        assert!((mid.r - 0.5).abs() < 1e-6 && (mid.a - 1.0).abs() < 1e-6);
    }

    #[test]
    fn washes_compose_over_their_base() {
        let butter = orchard::BUTTER.light.over(Color::hex(0xFFFBF3));
        // 30% of FFC21A over the cream.
        let expected_g = (0xC2 as f32 / 255.0) * 0.3 + (0xFB as f32 / 255.0) * 0.7;
        assert!((butter.g - expected_g).abs() < 1e-6);
    }

    #[test]
    fn ref_tag_text_mixes_toward_ink_in_light_and_white_in_dark() {
        let light = Theme::default_look(Appearance::Light);
        let dark = Theme::default_look(Appearance::Dark);
        let teal = orchard::TEAL;
        assert!(light.ref_tag_text(teal).g < teal.light.g);
        assert!(dark.ref_tag_text(teal).r > teal.dark.r);
    }
}
