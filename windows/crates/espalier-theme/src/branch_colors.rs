// Which color each branch has, for the sidebar's dots, History's graph, and
// ref tags (DesignSystem/BranchColors.swift, TrackPalette.swift, and the
// trunk and tone choices in Theme.swift). A branch's color comes from its
// name and the repository's other branches, never from what History has
// loaded, so a dot, a tag, and the line a branch starts agree.

use std::collections::{HashMap, HashSet};

use crate::oklch::{chroma, hue, hue_distance};
use crate::{Dynamic, ThemeDefinition, Tones};

/// A branch hue (`TrackPalette.Tone`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    Pink,
    Violet,
    Orange,
    Green,
    Blue,
    Cyan,
}

impl Tones {
    pub fn color(&self, tone: Tone) -> Dynamic {
        match tone {
            Tone::Pink => self.pink,
            Tone::Violet => self.violet,
            Tone::Orange => self.orange,
            Tone::Green => self.green,
            Tone::Blue => self.blue,
            Tone::Cyan => self.cyan,
        }
    }
}

/// A trunk color and the tones branches take beside it (`BranchTones`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BranchTones {
    pub trunk: Dynamic,
    pub tones: &'static [Tone],
}

/// An accent hue nearer than this to a color is "near" it, in degrees.
const NEAR_ACCENT_HUE: f64 = 30.0;
/// How far the trunk's hue stays from the accent's.
const TRUNK_CLEARANCE: f64 = 50.0;
/// An accent with less chroma than this has no hue.
const MINIMUM_ACCENT_CHROMA: f64 = 0.03;

/// The accent's hue in its light shade, or None for a gray accent.
fn accent_hue(accent: Dynamic) -> Option<f64> {
    (chroma(accent.light) >= MINIMUM_ACCENT_CHROMA).then(|| hue(accent.light))
}

/// Which of `candidates` stands apart from the accent: the first at least
/// `clearance` degrees from it, else the farthest (`Theme.indexApart`).
fn index_apart(accent: Dynamic, candidates: &[Dynamic], clearance: f64) -> usize {
    let Some(accent_hue) = accent_hue(accent).filter(|_| candidates.len() > 1) else { return 0 };
    let distances: Vec<f64> = candidates.iter().map(|c| hue_distance(hue(c.light), accent_hue)).collect();
    if let Some(first) = distances.iter().position(|d| *d >= clearance) {
        return first;
    }
    (0..distances.len()).max_by(|a, b| distances[*a].total_cmp(&distances[*b])).unwrap_or(0)
}

impl ThemeDefinition {
    /// The renamed and destructive colors that stand apart from the accent.
    pub(crate) fn apart_from_accent(mut self) -> Self {
        let renamed = [self.renamed, self.renamed_near_accent];
        self.renamed = renamed[index_apart(self.palette.accent, &renamed, NEAR_ACCENT_HUE)];
        self.destructive[0] = self.destructive[index_apart(self.palette.accent, &self.destructive, NEAR_ACCENT_HUE)];
        self
    }

    /// The trunk's color: of the theme's trunks, the first apart from the
    /// accent.
    pub fn trunk(&self) -> Dynamic {
        let trunks: Vec<Dynamic> = self.branch_tones.iter().map(|b| b.trunk).collect();
        trunks[index_apart(self.palette.accent, &trunks, TRUNK_CLEARANCE)]
    }

    /// The tones branches other than the current and default ones take, in
    /// the order they're handed out: those that go with the trunk, without
    /// the ones near the accent's hue.
    pub fn branch_tone_order(&self) -> Vec<Tone> {
        let trunks: Vec<Dynamic> = self.branch_tones.iter().map(|b| b.trunk).collect();
        let tones = self.branch_tones[index_apart(self.palette.accent, &trunks, TRUNK_CLEARANCE)].tones;
        let Some(accent_hue) = accent_hue(self.palette.accent) else { return tones.to_vec() };
        tones
            .iter()
            .copied()
            .filter(|t| hue_distance(hue(self.tones.color(*t).light), accent_hue) >= NEAR_ACCENT_HUE)
            .collect()
    }
}

/// A repository's branch colors (`BranchColors`).
#[derive(Clone, Debug)]
pub struct BranchColors {
    tones: Vec<Tone>,
    current: Option<String>,
    default_branch: Option<String>,
    assigned: HashMap<String, Tone>,
    tone_colors: Tones,
    trunk: Dynamic,
    accent: Dynamic,
}

impl BranchColors {
    /// Hands each local branch but the current and default ones a tone,
    /// preferring the one its name hashes to and taking each tone once
    /// before any twice, in name order.
    pub fn new(definition: &ThemeDefinition, branches: &[String], current: Option<&str>, default_branch: Option<&str>) -> Self {
        let tones = definition.branch_tone_order();
        let mut names: Vec<&String> = branches
            .iter()
            .filter(|n| Some(n.as_str()) != current && Some(n.as_str()) != default_branch)
            .collect();
        names.sort();
        names.dedup();
        let mut assigned = HashMap::new();
        let mut taken: HashSet<Tone> = HashSet::new();
        if !tones.is_empty() {
            for name in names {
                if taken.len() == tones.len() {
                    taken.clear();
                }
                let preferred = name_index(name, tones.len());
                let tone = (0..tones.len())
                    .map(|i| tones[(preferred + i) % tones.len()])
                    .find(|t| !taken.contains(t))
                    .unwrap_or(tones[preferred]);
                taken.insert(tone);
                assigned.insert(name.clone(), tone);
            }
        }
        Self {
            tones,
            current: current.map(Into::into),
            default_branch: default_branch.map(Into::into),
            assigned,
            tone_colors: definition.tones,
            trunk: definition.trunk(),
            accent: definition.palette.accent,
        }
    }

    /// A local branch's color: the current one's the accent, the default
    /// one's the trunk's, the others their tone.
    pub fn color_for_branch(&self, name: &str) -> Option<Dynamic> {
        if self.current.as_deref() == Some(name) {
            return Some(self.accent);
        }
        if self.default_branch.as_deref() == Some(name) {
            return Some(self.trunk);
        }
        self.assigned.get(name).map(|t| self.tone_colors.color(*t))
    }

    /// A remote branch's color: the default branch's is the trunk's, else
    /// its local branch's, else the tone its local name hashes to.
    pub fn color_for_remote_branch(&self, name: &str, remotes: &[String]) -> Dynamic {
        if self.default_branch.as_deref() == Some(name) {
            return self.trunk;
        }
        let local = local_name(name, remotes);
        if let Some(color) = self.color_for_branch(local) {
            return color;
        }
        if self.tones.is_empty() {
            return self.trunk;
        }
        self.tone_colors.color(self.tones[name_index(local, self.tones.len())])
    }

    /// A branch's color, local or remote.
    pub fn color_of(&self, name: &str, is_remote: bool, remotes: &[String]) -> Dynamic {
        if is_remote {
            return self.color_for_remote_branch(name, remotes);
        }
        self.color_for_branch(name).unwrap_or_else(|| match self.tones.len() {
            0 => self.trunk,
            count => self.tone_colors.color(self.tones[name_index(name, count)]),
        })
    }

    /// The color of a branch a merge brought in: its own while it exists,
    /// else a tone no branch has, by its name, or by the merge's SHA when
    /// the merge names none.
    pub fn color_for_merged_branch(&self, name: Option<&str>, is_pull_request: bool, merge: &str, remotes: &[String]) -> Dynamic {
        if let Some(name) = name {
            if let Some(color) = self.color_for_branch(name) {
                return color;
            }
            if remotes.iter().any(|r| name.strip_prefix(r.as_str()).is_some_and(|rest| rest.starts_with('/'))) {
                return self.color_for_remote_branch(name, remotes);
            }
            if let Some(color) = self.color_for_branch(local_name(name, remotes)).filter(|_| is_pull_request) {
                return color;
            }
        }
        match self.other_tones() {
            free if free.is_empty() => self.trunk,
            free => self.tone_colors.color(free[name_index(name.unwrap_or(merge), free.len())]),
        }
    }

    /// The tones no branch has (all of them when fewer than two are free),
    /// for lines no local branch starts.
    pub fn other_tones(&self) -> Vec<Tone> {
        let used: HashSet<Tone> = self.assigned.values().copied().collect();
        let free: Vec<Tone> = self.tones.iter().copied().filter(|t| !used.contains(t)).collect();
        if free.len() >= 2 { free } else { self.tones.clone() }
    }

    pub fn trunk(&self) -> Dynamic {
        self.trunk
    }

    pub fn accent(&self) -> Dynamic {
        self.accent
    }

    pub fn tone_color(&self, tone: Tone) -> Dynamic {
        self.tone_colors.color(tone)
    }
}

/// The colors of the graph's tracks (`TrackPalette.Resolved`): the current
/// branch's track in the accent, each track a local branch starts in that
/// branch's color, the trunk's color for track 0, and the rest in the tones
/// no branch has.
#[derive(Clone, Debug)]
pub struct TrackPalette {
    current_track: Option<usize>,
    named: HashMap<usize, Dynamic>,
    others: Vec<Dynamic>,
    trunk: Dynamic,
    accent: Dynamic,
}

impl TrackPalette {
    pub fn new(colors: &BranchColors, current_track: Option<usize>, track_branches: &HashMap<usize, String>) -> Self {
        let named = track_branches
            .iter()
            .filter_map(|(track, name)| colors.color_for_branch(name).map(|c| (*track, c)))
            .collect();
        Self {
            current_track,
            named,
            others: colors.other_tones().into_iter().map(|t| colors.tone_color(t)).collect(),
            trunk: colors.trunk(),
            accent: colors.accent(),
        }
    }

    pub fn color(&self, track: usize) -> Dynamic {
        if Some(track) == self.current_track {
            return self.accent;
        }
        if let Some(color) = self.named.get(&track) {
            return *color;
        }
        if track == 0 || self.others.is_empty() {
            return self.trunk;
        }
        self.others[(track - 1) % self.others.len()]
    }
}

/// A remote branch's name without its remote: the longest remote that
/// prefixes it, else everything after the first slash.
fn local_name<'a>(name: &'a str, remotes: &[String]) -> &'a str {
    let mut sorted: Vec<&String> = remotes.iter().collect();
    sorted.sort_by_key(|r| std::cmp::Reverse(r.len()));
    for remote in sorted {
        if let Some(rest) = name.strip_prefix(remote.as_str()).and_then(|r| r.strip_prefix('/')) {
            return rest;
        }
    }
    name.split_once('/').map_or(name, |(_, rest)| rest)
}

/// A name's preferred index among `count`: FNV-1a over its UTF-8.
fn name_index(name: &str, count: usize) -> usize {
    let mut hash: u32 = 2_166_136_261;
    for byte in name.bytes() {
        hash = (hash ^ byte as u32).wrapping_mul(16_777_619);
    }
    (hash % count.max(1) as u32) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Palette;

    #[test]
    fn blueberry_keeps_the_teal_trunk_and_drops_blue() {
        let d = ThemeDefinition::default_theme(Palette::BLUEBERRY);
        assert_eq!(d.trunk(), crate::orchard::TEAL);
        let tones = d.branch_tone_order();
        assert!(!tones.contains(&Tone::Blue), "{tones:?}");
        assert!(tones.contains(&Tone::Orange));
    }

    #[test]
    fn branches_take_distinct_tones_before_repeating() {
        let d = ThemeDefinition::default_theme(Palette::BLUEBERRY);
        let names: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        let colors = BranchColors::new(&d, &names, Some("a"), Some("b"));
        assert_eq!(colors.color_for_branch("a"), Some(d.palette.accent));
        assert_eq!(colors.color_for_branch("b"), Some(d.trunk()));
        assert_ne!(colors.color_for_branch("c"), colors.color_for_branch("d"));
    }
}
