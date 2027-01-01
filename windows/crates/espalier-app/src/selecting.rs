// Choosing several rows of a list, with clicks and with the keyboard, as a
// Windows list does: Ctrl toggles a row, Shift reaches from where the
// selection started, and the arrows, Home, End and the page keys move it.

use std::collections::BTreeSet;

use gpui::Modifiers;

/// The rows a page key moves by.
const PAGE: usize = 10;

/// A list's selected rows, the one the keys move from, and where a range
/// starts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rows {
    pub chosen: BTreeSet<usize>,
    pub lead: usize,
    pub anchor: usize,
}

impl Rows {
    pub fn one(row: usize) -> Self {
        Self { chosen: BTreeSet::from([row]), lead: row, anchor: row }
    }

    fn reaching(&self, row: usize) -> Self {
        Self { chosen: (self.anchor.min(row)..=self.anchor.max(row)).collect(), lead: row, anchor: self.anchor }
    }

    /// After a click on `row`.
    pub fn clicked(&self, row: usize, modifiers: Modifiers) -> Self {
        if modifiers.shift && !self.chosen.is_empty() {
            return self.reaching(row);
        }
        if !modifiers.control {
            return Self::one(row);
        }
        let mut chosen = self.chosen.clone();
        if !chosen.remove(&row) {
            chosen.insert(row);
            return Self { chosen, lead: row, anchor: row };
        }
        // One row always stays: the nearest to the one left out.
        match chosen.iter().copied().min_by_key(|r| r.abs_diff(row)) {
            Some(lead) => Self { chosen, lead, anchor: lead },
            None => Self::one(row),
        }
    }

    /// After a key in a list of `count` rows, or None when it isn't one
    /// that moves. `goes_around` takes Up from the first row to the last,
    /// and Down from the last to the first.
    pub fn moved(&self, key: &str, modifiers: Modifiers, count: usize, goes_around: bool) -> Option<Self> {
        if count == 0 || modifiers.alt || modifiers.platform {
            return None;
        }
        let last = count - 1;
        if modifiers.control {
            return (key == "a" && !modifiers.shift).then(|| Self { chosen: (0..count).collect(), lead: self.lead.min(last), anchor: 0 });
        }
        if self.chosen.is_empty() {
            return matches!(key, "up" | "down" | "home" | "end" | "pageup" | "pagedown").then(|| Self::one(if key == "end" { last } else { 0 }));
        }
        let around = goes_around && !modifiers.shift && self.chosen.len() == 1;
        let row = match key {
            "up" if around && self.lead == 0 => last,
            "down" if around && self.lead == last => 0,
            "up" => self.lead.saturating_sub(1),
            "down" => (self.lead + 1).min(last),
            "home" => 0,
            "end" => last,
            "pageup" => self.lead.saturating_sub(PAGE),
            "pagedown" => (self.lead + PAGE).min(last),
            _ => return None,
        };
        Some(if modifiers.shift { self.reaching(row) } else { Self::one(row) })
    }
}

/// The modifiers held, with those `ESPALIER_TEST_HELD` names a file of:
/// ones that are posted to a test window can't be. Debug builds only.
pub fn held(modifiers: Modifiers) -> Modifiers {
    #[cfg(debug_assertions)]
    if let Some(file) = std::env::var_os("ESPALIER_TEST_HELD") {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        return Modifiers { shift: modifiers.shift || text.contains("shift"), control: modifiers.control || text.contains("ctrl"), ..modifiers };
    }
    modifiers
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers { control: false, alt: false, shift: false, platform: false, function: false };
    const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
    const CTRL: Modifiers = Modifiers { control: true, ..NONE };

    fn chosen(rows: &Rows) -> Vec<usize> {
        rows.chosen.iter().copied().collect()
    }

    #[test]
    fn shift_reaches_from_where_the_selection_started() {
        let rows = Rows::one(4).clicked(7, SHIFT);
        assert_eq!(chosen(&rows), [4, 5, 6, 7]);
        // Back past the start, it turns around.
        let rows = rows.clicked(2, SHIFT);
        assert_eq!(chosen(&rows), [2, 3, 4]);
        let rows = rows.moved("down", SHIFT, 10, false).unwrap();
        assert_eq!((chosen(&rows), rows.lead), (vec![3, 4], 3));
    }

    #[test]
    fn control_toggles_and_leaves_one_row() {
        let rows = Rows::one(1).clicked(5, CTRL).clicked(3, CTRL);
        assert_eq!(chosen(&rows), [1, 3, 5]);
        let rows = rows.clicked(3, CTRL).clicked(1, CTRL);
        assert_eq!(chosen(&rows), [5]);
        assert_eq!(chosen(&rows.clicked(5, CTRL)), [5]);
        assert_eq!(chosen(&Rows::one(0).moved("a", CTRL, 3, false).unwrap()), [0, 1, 2]);
    }

    #[test]
    fn arrows_stop_at_the_ends_or_go_around() {
        assert_eq!(Rows::one(0).moved("up", NONE, 3, false), Some(Rows::one(0)));
        assert_eq!(Rows::one(0).moved("up", NONE, 3, true), Some(Rows::one(2)));
        assert_eq!(Rows::one(2).moved("down", NONE, 3, true), Some(Rows::one(0)));
        assert_eq!(Rows::one(1).moved("pagedown", NONE, 3, false), Some(Rows::one(2)));
        assert_eq!(Rows::default().moved("down", NONE, 3, false), Some(Rows::one(0)));
        assert_eq!(Rows::one(0).moved("down", NONE, 0, false), None);
        assert_eq!(Rows::one(0).moved("x", NONE, 3, false), None);
    }
}
