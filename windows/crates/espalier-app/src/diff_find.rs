// Finding text in the shown diff (DiffFindModel.swift, DiffFindText.swift,
// DiffFindBar.swift): every match is washed, the current one in the accent,
// and closing find selects it.

use crate::motion::Washed;
use std::collections::HashMap;
use std::ops::Range;

use espalier_git::FileDiff;
use gpui::{div, prelude::*, px, BoxShadow, Context, Div, Focusable, Stateful};

use crate::diff_select::{selected_text, TextPlace, TextSelection};
use crate::diff_view::{DiffPlace, RowSet};
use crate::formatting::count;
use crate::icons::{icon, Icon};
use crate::style::{sans, ThemeExt};
use crate::views::MainWindow;

const MATCH_LIMIT: usize = 10_000;
const FIELD_WIDTH: f32 = 220.;
const MINIMUM_FIELD_WIDTH: f32 = 96.;
const PADDING: f32 = 5.;
const BUTTON: f32 = 28.;
const TOP_INSET: f32 = 8.;
const SIDE_INSET: f32 = 16.;
/// How much of the table's top the bar covers.
pub const COVERED_HEIGHT: f32 = TOP_INSET + BUTTON + PADDING * 2.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// Its line's place among the searched ones.
    segment: usize,
    pub line: usize,
    pub after: bool,
    pub range: Range<usize>,
}

/// Where a search goes on from: a line by its numbers, which it keeps when
/// the diff is expanded or laid out again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Origin {
    numbers: (Option<u32>, Option<u32>),
    after: bool,
    at: usize,
}

impl Origin {
    fn new(diff: &FileDiff, line: usize, after: bool, at: usize) -> Self {
        let line = &diff.lines[line];
        Self { numbers: (line.old_number, line.new_number), after, at }
    }
}

/// Which match becomes the current one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Placement {
    AtOrAfter,
    After,
    Before,
}

/// What the matches were found in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindKey {
    pub place: DiffPlace,
    pub path: String,
    /// The shown lines, which a new diff or an expansion changes.
    pub version: (u64, u64),
    pub is_split: bool,
}

#[derive(Default)]
pub struct DiffFind {
    pub is_shown: bool,
    query: String,
    key: Option<FindKey>,
    matches: Vec<Match>,
    is_capped: bool,
    current: Option<usize>,
    origin: Origin,
    /// How to choose the current match when they're next found.
    pending: Option<Placement>,
    /// The current match is to be scrolled into view.
    pub reveals: bool,
}

/// Every place `query` is in the rows' text, whatever its case, in reading
/// order; and whether there are more than `limit`.
fn find(diff: &FileDiff, rows: &RowSet, query: &str, limit: usize) -> (Vec<Match>, bool) {
    let wanted: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    let mut matches = Vec::new();
    if wanted.is_empty() {
        return (matches, false);
    }
    let mut folded: Vec<(char, usize, usize)> = Vec::new();
    for (segment, (line, after)) in segments(rows).enumerate() {
        let text = diff.lines[line].display_text();
        folded.clear();
        folded.extend(text.char_indices().flat_map(|(at, c)| c.to_lowercase().map(move |l| (l, at, at + c.len_utf8()))));
        let mut from = 0;
        while from + wanted.len() <= folded.len() {
            if !folded[from..].iter().zip(&wanted).all(|((c, ..), w)| c == w) {
                from += 1;
                continue;
            }
            if matches.len() == limit {
                return (matches, true);
            }
            let end = from + wanted.len();
            matches.push(Match { segment, line, after, range: folded[from].1..folded[end - 1].2 });
            from = end;
        }
    }
    (matches, false)
}

/// The lines in reading order: each row's old side, then its new one.
fn segments(rows: &RowSet) -> impl Iterator<Item = (usize, bool)> + '_ {
    rows.pairs.iter().flat_map(|(before, after)| [before.map(|l| (l, false)), after.map(|l| (l, true))]).flatten()
}

impl DiffFind {
    fn has_query(&self) -> bool {
        !self.query.trim().is_empty()
    }

    pub fn current(&self) -> Option<&Match> {
        self.current.map(|ix| &self.matches[ix])
    }

    /// "3 of 12", "1 of 10,000+", or "No matches".
    fn count_text(&self) -> Option<String> {
        if !self.has_query() {
            return None;
        }
        if self.matches.is_empty() {
            return Some("No matches".into());
        }
        let more = if self.is_capped { "+" } else { "" };
        Some(format!("{} of {}{more}", count(self.current.unwrap_or(0) + 1), count(self.matches.len())))
    }

    /// Finds the matches again where the diff or the query changed.
    pub fn follow(&mut self, key: FindKey, diff: &FileDiff, rows: &RowSet) {
        if !self.is_shown {
            return;
        }
        if self.key.as_ref().is_some_and(|k| k.place != key.place) {
            // Another place's diff has its own find, which isn't open.
            *self = Self { query: std::mem::take(&mut self.query), ..Default::default() };
            return;
        }
        if self.key.as_ref() == Some(&key) && self.pending.is_none() {
            return;
        }
        let is_new_file = self.key.as_ref().is_some_and(|k| k.path != key.path);
        if is_new_file {
            self.origin = Origin::default();
        }
        self.key = Some(key);
        self.reveals |= is_new_file || self.pending.is_some();
        let placement = self.pending.take().unwrap_or(Placement::AtOrAfter);
        (self.matches, self.is_capped) = if self.has_query() { find(diff, rows, &self.query, MATCH_LIMIT) } else { Default::default() };
        let Origin { numbers, after, at } = self.origin;
        let same = |(line, side): (usize, bool)| (diff.lines[line].old_number, diff.lines[line].new_number) == numbers && side == after;
        let origin = (segments(rows).position(same).unwrap_or(0), at);
        let start = |m: &Match| (m.segment, m.range.start);
        let chosen = match placement {
            Placement::AtOrAfter => self.matches.iter().position(|m| start(m) >= origin),
            Placement::After => self.matches.iter().position(|m| start(m) > origin),
            Placement::Before => self.matches.iter().rposition(|m| start(m) < origin).or(self.matches.len().checked_sub(1)),
        };
        self.current = chosen.or((!self.matches.is_empty()).then_some(0));
        self.keep_origin(diff);
    }

    fn keep_origin(&mut self, diff: &FileDiff) {
        if let Some(m) = self.current() {
            self.origin = Origin::new(diff, m.line, m.after, m.range.start);
        }
    }

    fn step(&mut self, forward: bool, diff: &FileDiff) {
        let (Some(current), count) = (self.current, self.matches.len()) else { return };
        self.current = Some((current + if forward { 1 } else { count - 1 }) % count);
        self.reveals = true;
        self.keep_origin(diff);
    }

    /// The matches on each line and side, and which is the current one.
    pub fn highlights(&self) -> HashMap<(usize, bool), Vec<(Range<usize>, bool)>> {
        let mut lines: HashMap<_, Vec<_>> = HashMap::new();
        if self.is_shown {
            for (ix, m) in self.matches.iter().enumerate() {
                lines.entry((m.line, m.after)).or_default().push((m.range.clone(), self.current == Some(ix)));
            }
        }
        lines
    }
}

impl MainWindow {
    /// Where find starts: the selection, else the first row in view.
    fn find_origin(&self, place: DiffPlace) -> Origin {
        let pane = self.diff_pane(place);
        let (Some(diff), Some(rows)) = (pane.shown_lines(), pane.laid_rows()) else { return Origin::default() };
        if let Some(selection) = pane.selection {
            let start = selection.start();
            return Origin::new(&diff, start.line, selection.after, start.at);
        }
        let top = (pane.scroll_y() / crate::detail::line_height(&self.theme)) as usize;
        let pair = rows.first.partition_point(|row| *row < top);
        rows.pairs.get(pair).and_then(|(before, after)| before.map(|l| (l, false)).or(after.map(|l| (l, true)))).map_or(Origin::default(), |(line, after)| {
            Origin::new(&diff, line, after, 0)
        })
    }

    /// Opens the find bar, or goes back to its field.
    pub(crate) fn show_diff_find(&mut self, place: DiffPlace, cx: &mut Context<Self>) {
        let origin = self.find_origin(place);
        let query = self.find_field.read(cx).text().to_string();
        let find = self.diff_find.get_mut();
        if !find.is_shown {
            *find = DiffFind { is_shown: true, query, origin, pending: Some(Placement::AtOrAfter), ..Default::default() };
        }
        self.find_field.update(cx, |field, cx| field.choose_all(cx));
        self.pending_focus = Some(self.find_field.read(cx).focus_handle(cx));
        cx.notify();
    }

    pub(crate) fn find_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.find_field.read(cx).text().to_string();
        let find = self.diff_find.get_mut();
        if find.query != query {
            find.query = query;
            find.pending = Some(Placement::AtOrAfter);
            cx.notify();
        }
    }

    /// Find Next and Find Previous.
    pub(crate) fn step_diff_find(&mut self, place: DiffPlace, forward: bool, cx: &mut Context<Self>) {
        let query = self.find_field.read(cx).text().to_string();
        if query.trim().is_empty() {
            self.show_diff_find(place, cx);
            return;
        }
        let origin = self.find_origin(place);
        let Some(diff) = self.diff_pane(place).shown_lines() else { return };
        let find = self.diff_find.get_mut();
        if find.is_shown {
            find.step(forward, &diff);
        } else {
            let placement = if forward { Placement::After } else { Placement::Before };
            *find = DiffFind { is_shown: true, query, origin, pending: Some(placement), ..Default::default() };
        }
        cx.notify();
    }

    /// Finds the selected text's first line.
    pub(crate) fn find_selection(&mut self, place: DiffPlace, cx: &mut Context<Self>) {
        let Some(line) = self.selection_to_find(place) else { return };
        let origin = self.find_origin(place);
        *self.diff_find.get_mut() = DiffFind { is_shown: true, query: line.clone(), origin, pending: Some(Placement::AtOrAfter), ..Default::default() };
        self.find_field.update(cx, |field, cx| field.set_text(&line, cx));
        cx.notify();
    }

    pub(crate) fn selection_to_find(&self, place: DiffPlace) -> Option<String> {
        let pane = self.diff_pane(place);
        let text = selected_text(&*pane.shown_lines()?, self.store.diff.is_split, &pane.selection?);
        text.lines().next().filter(|l| !l.is_empty()).map(str::to_string)
    }

    /// Closes find, selecting the match it was on. False when it's closed.
    pub(crate) fn close_diff_find(&mut self, cx: &mut Context<Self>) -> bool {
        let find = self.diff_find.get_mut();
        if !find.is_shown {
            return false;
        }
        find.is_shown = false;
        let current = find.current().cloned();
        if let (Some(m), Some(place)) = (current, self.shown_diff.get()) {
            let place_at = |at| TextPlace { line: m.line, at };
            let pane = self.diff_pane_mut(place);
            pane.selection = Some(TextSelection { after: m.after, anchor: place_at(m.range.start), head: place_at(m.range.end) });
            pane.cursor = Some((m.line, m.line));
            pane.shows_cursor = false;
        }
        self.pending_focus = Some(self.diff_focus.clone());
        cx.notify();
        true
    }

    /// The bar over the diff's top trailing corner.
    pub(crate) fn diff_find_bar(&self, place: DiffPlace, cx: &mut Context<Self>) -> Option<Div> {
        let find = self.diff_find.borrow();
        if !find.is_shown {
            return None;
        }
        let t = self.theme;
        let d = &t.definition;
        let has_matches = !find.matches.is_empty();
        let step = |id: &'static str, image: Icon, tip: &'static str, forward: bool, cx: &mut Context<Self>| -> Stateful<Div> {
            let button = div()
                .id(id)
                .size(px(BUTTON))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .tooltip(crate::tooltip::tooltip(&t, tip))
                .child(icon(image, 14., t.col(d.text2)));
            if has_matches {
                button
                    .cursor_pointer()
                    .button_wash(t.col(t.definition.hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.step_diff_find(place, forward, cx)))
            } else {
                button.opacity(0.4)
            }
        };
        let handle = self.find_field.read(cx).focus_handle(cx);
        let field = div()
            .flex_1()
            .min_w(px(MINIMUM_FIELD_WIDTH))
            .max_w(px(FIELD_WIDTH))
            .h(px(BUTTON))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded_full()
            .bg(t.col(d.field))
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| window.focus(&handle, cx))
            .child(icon(Icon::Search, 12., t.col(d.text3)))
            .child(div().flex_1().min_w_0().child(self.find_field.clone()))
            .children(find.count_text().map(|text| sans(div(), &t, 11., 400).flex_shrink_0().text_color(t.col(d.text3)).child(text)));
        let shadow = |color: (f32, f32), y: f32, blur: f32, spread: f32| BoxShadow {
            color: t.col(espalier_theme::Dynamic::wash(0, color.0, 0, color.1)),
            offset: gpui::point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(spread),
            inset: false,
        };
        let ring = BoxShadow { color: t.col(d.raised_ring), ..shadow((0., 0.), 0., 0., 1.) };
        let bar = div()
            .occlude()
            .w(px(FIELD_WIDTH + 150.))
            .max_w_full()
            .p(px(PADDING))
            .flex()
            .items_center()
            .gap(px(2.))
            .rounded_full()
            .bg(t.col(d.quiet_control))
            .shadow(vec![shadow((0.12, 0.45), 8., 24., 0.), ring])
            .child(field)
            .child(step("find-previous", Icon::ChevronUp, "Previous Match (Ctrl+Shift+G)", false, cx))
            .child(step("find-next", Icon::ChevronDown, "Next Match (Ctrl+G)", true, cx))
            .child(self.small_button("find-done", "Done").ml(px(2.)).on_click(cx.listener(|this, _, _, cx| {
                this.close_diff_find(cx);
            })));
        Some(div().absolute().top(px(TOP_INSET)).left(px(SIDE_INSET)).right(px(SIDE_INSET)).flex().justify_end().child(bar))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff_view::{lay_rows, RowsKey};
    use espalier_git::changes::parse_unified_diff;

    fn rows(diff: &FileDiff, is_split: bool) -> RowSet {
        RowSet::new(lay_rows(diff, RowsKey { is_split, tab: 4, before: 8, after: 8 }))
    }

    fn key(path: &str, version: u64) -> FindKey {
        FindKey { place: DiffPlace::History, path: path.into(), version: (version, 0), is_split: false }
    }

    fn sample() -> FileDiff {
        parse_unified_diff("@@ -1,3 +1,3 @@ Tide\n tide TIDE, a line that wraps\n-old tide\n+new Tide\n")
    }

    #[test]
    fn finds_whatever_the_case_in_reading_order() {
        let diff = sample();
        let places = |is_split| {
            let (matches, _) = find(&diff, &rows(&diff, is_split), "tIdE", 100);
            matches.into_iter().map(|m| (m.line, m.after, m.range)).collect::<Vec<_>>()
        };
        assert_eq!(places(false), [(1, false, 0..4), (1, false, 5..9), (2, false, 4..8), (3, false, 4..8)]);
        // Split, a context line is on both sides.
        assert_eq!(
            places(true),
            [(1, false, 0..4), (1, false, 5..9), (1, true, 0..4), (1, true, 5..9), (2, false, 4..8), (3, true, 4..8)]
        );
    }

    #[test]
    fn matches_do_not_overlap_and_stop_at_the_limit() {
        let diff = parse_unified_diff("@@ -0,0 +1 @@\n+aaaaa É\n");
        let found = |query, limit| find(&diff, &rows(&diff, false), query, limit);
        assert_eq!(found("aa", 9).0.iter().map(|m| m.range.clone()).collect::<Vec<_>>(), [0..2, 2..4]);
        assert!(found("aa", 1).1);
        assert!(!found("aa", 2).1);
        assert_eq!(found("é", 9).0[0].range, 6..8);
        assert!(found("", 9).0.is_empty());
    }

    #[test]
    fn steps_around_and_keeps_its_place() {
        let diff = sample();
        let laid = rows(&diff, false);
        let mut find = DiffFind { is_shown: true, query: "tide".into(), pending: Some(Placement::AtOrAfter), ..Default::default() };
        find.follow(key("a", 1), &diff, &laid);
        assert_eq!(find.current, Some(0));
        find.step(false, &diff);
        assert_eq!(find.current, Some(3));
        find.step(true, &diff);
        find.step(true, &diff);
        find.step(true, &diff);
        assert_eq!((find.current, find.reveals), (Some(2), true));
        // The same file's lines moved: the match is still the current one.
        find.reveals = false;
        let moved = parse_unified_diff("@@ -1,4 +1,4 @@\n tide TIDE, a line that wraps\n+tide\n-old tide\n+new Tide\n");
        let numbered = FileDiff { lines: { let mut l = moved.lines; l[2].new_number = Some(99); l[2].old_number = None; l }, ..Default::default() };
        find.follow(key("a", 2), &numbered, &rows(&numbered, false));
        assert_eq!((find.current().unwrap().line, find.reveals), (3, false));
        // Another file starts over and shows its first match.
        find.follow(key("b", 3), &diff, &laid);
        assert_eq!((find.current, find.reveals), (Some(0), true));
    }
}
