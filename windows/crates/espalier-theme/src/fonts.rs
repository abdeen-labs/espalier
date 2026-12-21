//! The bundled faces (EspalierUI's Resources/Fonts), as the Windows build
//! loads them.

/// A bundled font file.
#[derive(Clone, Copy, Debug)]
pub struct BundledFont {
    /// The file's path in Resources/Fonts.
    pub file: &'static str,
    pub bytes: &'static [u8],
}

macro_rules! bundled {
    ($($path:literal),* $(,)?) => {
        [$(BundledFont {
            file: $path,
            bytes: include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../Packages/EspalierKit/Sources/EspalierUI/Resources/Fonts/",
                $path
            )),
        }),*]
    };
}

/// Allo (Default's text), Maple Mono NL (Default's code), Geist and Geist
/// Mono (Frost's).
pub const BUNDLED: [BundledFont; 4] = bundled![
    "allo/AlloVariable-Round.ttf",
    "maple-mono/MapleMonoNL[wght].ttf",
    "geist/Geist[wght].ttf",
    "geist-mono/GeistMono[wght].ttf",
];

/// Allo's family as DirectWrite names its weights.
///
/// The bundled Allo pins its roundness axis at 100, and its `STAT` table
/// names that value "Round" without marking it elidable. DirectWrite builds
/// the family name of a variable font's named instances from `STAT`, adding
/// each non-elidable value of an axis other than weight, width, and slope,
/// so Thin to Black are "Allo Variable Round". "Allo Variable" matches only
/// the file's default instance, Regular, whatever weight is asked for.
pub const ALLO_FAMILY_ON_WINDOWS: &str = "Allo Variable Round";
