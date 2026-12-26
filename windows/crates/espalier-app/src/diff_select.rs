// Selecting text in a diff (Diff/Text/DiffTextSelection.swift and the
// pointer and keys of DiffTableController.swift): drags over the code select
// it on one side, a double-click a word, a triple-click a line; drags down
// the numbers include or leave out lines. The arrow keys move a cursor over
// the rows, and Space includes or leaves out the rows it's on.

use std::ops::Range;
use std::rc::Rc;

use espalier_git::{DiffLine, DiffLineKind, FileDiff, Direction, EXPANSION_STEP};
use gpui::{actions, prelude::*, px, ClipboardItem, Context, KeyBinding, MouseButton, MouseDownEvent, Pixels, Point, Stateful, Window};

use crate::changes::block_ranges;
use crate::diff_text::Laid;
use crate::diff_view::{DiffPlace, Row, RowSet, TableGeometry};
use crate::menu::{MenuAction, MenuEntry};
use crate::views::MainWindow;

actions!(diff, [CopyText, SelectAllText, LineUp, LineDown, ExtendUp, ExtendDown, HunkUp, HunkDown, ToggleRows, ToggleBlock]);

/// The key context of the table.
pub const CONTEXT: &str = "Diff";

pub fn bind_keys(cx: &mut gpui::App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("ctrl-c", CopyText, context),
        KeyBinding::new("ctrl-a", SelectAllText, context),
        KeyBinding::new("ctrl-c", CopyText, Some(crate::selectable::CONTEXT)),
        KeyBinding::new("ctrl-a", SelectAllText, Some(crate::selectable::CONTEXT)),
        KeyBinding::new("up", LineUp, context),
        KeyBinding::new("down", LineDown, context),
        KeyBinding::new("shift-up", ExtendUp, context),
        KeyBinding::new("shift-down", ExtendDown, context),
        KeyBinding::new("alt-up", HunkUp, context),
        KeyBinding::new("alt-down", HunkDown, context),
        KeyBinding::new("space", ToggleRows, context),
        KeyBinding::new("alt-space", ToggleBlock, context),
    ]);
}

/// A place in a diff's text: a line and a byte of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextPlace {
    pub line: usize,
    pub at: usize,
}

/// Selected text, on one side of a split diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSelection {
    pub after: bool,
    pub anchor: TextPlace,
    pub head: TextPlace,
}

impl TextSelection {
    pub fn start(&self) -> TextPlace {
        self.anchor.min(self.head)
    }

    fn end(&self) -> TextPlace {
        self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// What's selected of a line `len` bytes long.
    pub fn range_in(&self, line: usize, len: usize) -> Option<Range<usize>> {
        let (start, end) = (self.start(), self.end());
        if line < start.line || line > end.line {
            return None;
        }
        let from = if line == start.line { start.at.min(len) } else { 0 };
        let to = if line == end.line { end.at.min(len) } else { len };
        Some(from..to)
    }
}

/// Whether a side shows a line's text. Unified, there's one side.
pub fn side_shows(line: &DiffLine, is_split: bool, after: bool) -> bool {
    match line.kind {
        DiffLineKind::Hunk => false,
        DiffLineKind::Context => true,
        DiffLineKind::Add => !is_split || after,
        DiffLineKind::Delete => !is_split || !after,
    }
}

pub fn selected_text(diff: &FileDiff, is_split: bool, selection: &TextSelection) -> String {
    let lines = diff.lines.iter().enumerate().filter(|(_, l)| side_shows(l, is_split, selection.after));
    let pieces: Vec<&str> =
        lines.filter_map(|(ix, l)| Some(&l.display_text()[selection.range_in(ix, l.display_text().len())?])).collect();
    pieces.join("\n")
}

fn all_text(diff: &FileDiff, is_split: bool, after: bool) -> Option<TextSelection> {
    let shown = |(_, l): &(usize, &DiffLine)| side_shows(l, is_split, after);
    let first = diff.lines.iter().enumerate().find(shown)?.0;
    let (last, line) = diff.lines.iter().enumerate().rev().find(shown)?;
    Some(TextSelection {
        after,
        anchor: TextPlace { line: first, at: 0 },
        head: TextPlace { line: last, at: line.display_text().len() },
    })
}

/// The word, run of spaces, or character at a byte of `text`.
fn word_at(text: &str, at: usize) -> Range<usize> {
    #[derive(PartialEq)]
    enum Kind {
        Word,
        Space,
        Other,
    }
    let kind = |c: char| match c {
        ' ' | '\t' => Kind::Space,
        '_' => Kind::Word,
        c if c.is_alphanumeric() => Kind::Word,
        _ => Kind::Other,
    };
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let Some(ix) = chars.iter().rposition(|(i, _)| *i <= at) else { return 0..0 };
    let own = kind(chars[ix].1);
    let (mut from, mut to) = (ix, ix + 1);
    if own != Kind::Other {
        while from > 0 && kind(chars[from - 1].1) == own {
            from -= 1;
        }
        while to < chars.len() && kind(chars[to].1) == own {
            to += 1;
        }
    }
    chars[from].0..chars.get(to).map_or(text.len(), |(i, _)| *i)
}

/// What a point of the table is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Text { after: bool, place: TextPlace },
    /// A changed line's numbers.
    Gutter { after: bool, line: usize },
    /// Numbers with nothing to choose.
    Numbers { line: usize },
    Handle { line: usize },
    Hunk,
    None,
}

/// A drag that began on the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffDrag {
    Text { place: DiffPlace, after: bool },
    /// Down the numbers, by the lines of git's diff.
    Gutter { after: bool, from: usize, to: usize, include: bool },
}

impl DiffDrag {
    /// Whether a drag down the numbers would include a line; None for one
    /// it isn't over.
    pub fn includes(&self, line: usize) -> Option<bool> {
        match *self {
            DiffDrag::Gutter { from, to, include, .. } => (from.min(to)..=from.max(to)).contains(&line).then_some(include),
            DiffDrag::Text { .. } => None,
        }
    }
}

impl TableGeometry {
    /// The byte of a line's text nearest `x` in its visual line `part`.
    fn offset_at(&self, text: &str, after: bool, part: usize, x: f32, scroll_x: f32) -> usize {
        let column = (x - self.text_start(after) + scroll_x) / self.char_width;
        Laid::new(text, self.key.tab, self.per_line(after)).nearest(text, part, column)
    }

    fn hit(&self, diff: &FileDiff, rows: &RowSet, row: usize, x: f32, scroll_x: f32) -> Hit {
        let (before, after, part) = match rows.rows.get(row) {
            Some(Row::Lines { before, after, part }) => (*before, *after, *part),
            Some(Row::Hunk(_)) => return Hit::Hunk,
            _ => return Hit::None,
        };
        if self.is_on_handle(x) {
            let changed = [before, after].into_iter().flatten().find(|ix| diff.lines[*ix].is_change());
            return changed.map_or(Hit::None, |line| Hit::Handle { line });
        }
        let is_after = self.is_after(x);
        let Some(line) = (if is_after { after } else { before }) else { return Hit::None };
        if self.is_on_numbers(x) {
            return if self.is_staged && diff.lines[line].is_change() { Hit::Gutter { after: is_after, line } } else { Hit::Numbers { line } };
        }
        let at = self.offset_at(diff.lines[line].display_text(), is_after, part, x, scroll_x);
        Hit::Text { after: is_after, place: TextPlace { line, at } }
    }

    /// The place in a side's text nearest a row: its own, else the end of
    /// the text above it, else the start of the text below.
    fn nearest_place(&self, diff: &FileDiff, rows: &RowSet, row: usize, after: bool, x: f32, scroll_x: f32) -> Option<TextPlace> {
        let on_side = |row: &Row| match row {
            Row::Lines { before, after: on_after, part } => (if after { *on_after } else { *before }).map(|line| (line, *part)),
            _ => None,
        };
        if let Some((line, part)) = rows.rows.get(row).and_then(on_side) {
            return Some(TextPlace { line, at: self.offset_at(diff.lines[line].display_text(), after, part, x, scroll_x) });
        }
        let row = row.min(rows.rows.len());
        if let Some((line, _)) = rows.rows[..row].iter().rev().find_map(on_side) {
            return Some(TextPlace { line, at: diff.lines[line].display_text().len() });
        }
        rows.rows[row..].iter().find_map(on_side).map(|(line, _)| TextPlace { line, at: 0 })
    }
}

impl MainWindow {
    /// What the shown table is made of: its diff, rows, and sizes.
    fn table_of(&self, place: DiffPlace) -> Option<(Rc<FileDiff>, Rc<RowSet>, TableGeometry)> {
        let pane = self.diff_pane(place);
        Some((pane.shown_lines()?, pane.laid_rows()?, pane.geometry()?))
    }

    /// The table's pointer and keys.
    pub(crate) fn diff_input(&self, table: Stateful<gpui::Div>, place: DiffPlace, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let steps = |step: isize, extends: bool| move |this: &mut Self, cx: &mut Context<Self>| this.move_diff_cursor(place, step, extends, cx);
        let (up, down, more_up, more_down) = (steps(-1, false), steps(1, false), steps(-1, true), steps(1, true));
        table
            .key_context(CONTEXT)
            .track_focus(&self.diff_focus)
            .on_action(cx.listener(move |this, _: &CopyText, _, cx| this.copy_diff_text(place, cx)))
            .on_action(cx.listener(move |this, _: &SelectAllText, _, cx| this.select_all_diff_text(place, cx)))
            .on_action(cx.listener(move |this, _: &LineUp, _, cx| up(this, cx)))
            .on_action(cx.listener(move |this, _: &LineDown, _, cx| down(this, cx)))
            .on_action(cx.listener(move |this, _: &ExtendUp, _, cx| more_up(this, cx)))
            .on_action(cx.listener(move |this, _: &ExtendDown, _, cx| more_down(this, cx)))
            .on_action(cx.listener(move |this, _: &HunkUp, _, cx| this.move_to_hunk(place, false, cx)))
            .on_action(cx.listener(move |this, _: &HunkDown, _, cx| this.move_to_hunk(place, true, cx)))
            .on_action(cx.listener(move |this, _: &ToggleRows, _, cx| this.toggle_cursor_rows(place, cx)))
            .on_action(cx.listener(move |this, _: &ToggleBlock, _, cx| this.toggle_cursor_block(place, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, event, window, cx| this.diff_pressed(place, event, window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, _, cx| this.open_diff_menu(place, event.position, cx)))
    }

    /// The row and the x a point of the window is at in a table.
    fn diff_point(&self, place: DiffPlace, position: Point<Pixels>) -> (f32, isize) {
        let pane = self.diff_pane(place);
        let (left, top) = pane.origin();
        let line_height = crate::detail::line_height(&self.theme);
        let row = ((f32::from(position.y) - top + pane.scroll_y()) / line_height).floor() as isize;
        (f32::from(position.x) - left, row)
    }

    fn diff_hit(&self, place: DiffPlace, position: Point<Pixels>) -> Hit {
        let Some((diff, rows, geometry)) = self.table_of(place) else { return Hit::None };
        let (x, row) = self.diff_point(place, position);
        usize::try_from(row).map_or(Hit::None, |row| geometry.hit(&diff, &rows, row, x, self.diff_pane(place).scroll_x()))
    }

    fn diff_pressed(&mut self, place: DiffPlace, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let hit = self.diff_hit(place, event.position);
        let Some((diff, ..)) = self.table_of(place) else { return };
        window.focus(&self.diff_focus, cx);
        match hit {
            Hit::Text { after, place: at } => {
                let text = diff.lines[at.line].display_text();
                let on_line = |range: Range<usize>| TextSelection {
                    after,
                    anchor: TextPlace { line: at.line, at: range.start },
                    head: TextPlace { line: at.line, at: range.end },
                };
                let pane = self.diff_pane_mut(place);
                let selection = match event.click_count {
                    0 | 1 => match pane.selection.filter(|s| event.modifiers.shift && s.after == after) {
                        Some(selection) => TextSelection { head: at, ..selection },
                        None => TextSelection { after, anchor: at, head: at },
                    },
                    2 => on_line(word_at(text, at.at)),
                    _ => on_line(0..text.len()),
                };
                pane.selection = Some(selection);
                pane.cursor = Some((at.line, at.line));
                pane.shows_cursor = false;
                self.diff_drag = Some(DiffDrag::Text { place, after });
            }
            Hit::Numbers { line } => self.set_diff_cursor(place, line, false),
            Hit::Gutter { .. } if self.hides_changes_whitespace(place) => self.show_whitespace_hint(event.position, cx),
            Hit::Gutter { after, line } => {
                if let (Some(line), true) = (self.diff_pane(place).origin_of(line), self.can_choose_lines()) {
                    let include = !self.includes_line(line);
                    self.diff_drag = Some(DiffDrag::Gutter { after, from: line, to: line, include });
                }
            }
            Hit::Handle { .. } if self.hides_changes_whitespace(place) => self.show_whitespace_hint(event.position, cx),
            Hit::Handle { line } => self.toggle_block_of(place, line, cx),
            Hit::Hunk | Hit::None => self.diff_pane_mut(place).selection = None,
        }
        cx.notify();
    }

    /// The pointer moved during a drag.
    pub(crate) fn diff_dragged(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        match self.diff_drag {
            Some(DiffDrag::Text { place, after }) => {
                let Some((diff, rows, geometry)) = self.table_of(place) else { return };
                let line_height = crate::detail::line_height(&self.theme);
                let (_, top) = self.diff_pane(place).origin();
                let y = f32::from(position.y) - top;
                if y < 0. || y > self.diff_pane(place).height() {
                    self.diff_pane(place).scroll_by(if y < 0. { -line_height } else { line_height }, rows.rows.len() as f32 * line_height);
                }
                let (x, row) = self.diff_point(place, position);
                let pane = self.diff_pane_mut(place);
                let head = geometry.nearest_place(&diff, &rows, row.max(0) as usize, after, x, pane.scroll_x());
                if let (Some(selection), Some(head)) = (&mut pane.selection, head) {
                    selection.head = head;
                }
            }
            Some(DiffDrag::Gutter { from, to, include, after }) => {
                let place = DiffPlace::Changes;
                let Some((diff, rows, geometry)) = self.table_of(place) else { return };
                let (x, row) = self.diff_point(place, position);
                let after = if geometry.key.is_split { geometry.is_after(x) } else { after };
                let row = (row.max(0) as usize).min(rows.rows.len().saturating_sub(1));
                let Some(Row::Lines { before, after: on_after, .. }) = rows.rows.get(row) else { return };
                let line = if after { *on_after } else { *before };
                let line = line.filter(|ix| diff.lines[*ix].is_change()).and_then(|ix| self.diff_pane(place).origin_of(ix));
                if line.is_none_or(|line| line == to) {
                    return;
                }
                self.diff_drag = Some(DiffDrag::Gutter { after, from, to: line.unwrap_or(to), include });
            }
            None => return,
        }
        cx.notify();
    }

    pub(crate) fn finish_diff_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(DiffDrag::Gutter { from, to, include, .. }) = self.diff_drag.take() {
            self.include_lines(from.min(to)..=from.max(to), include, cx);
        }
        cx.notify();
    }

    fn toggle_block_of(&mut self, place: DiffPlace, line: usize, cx: &mut Context<Self>) {
        let Some(diff) = self.diff_pane(place).shown_lines() else { return };
        let block = block_ranges(&diff).remove(&line).unwrap_or_default();
        let lines = self.diff_pane(place).origins_of(&block);
        self.toggle_lines(lines, cx);
    }

    // MARK: The cursor

    /// Puts the cursor on a line's row and shows it.
    fn set_diff_cursor(&mut self, place: DiffPlace, line: usize, extends: bool) {
        let Some((_, rows, _)) = self.table_of(place) else { return };
        let Some(pair) = rows.pair_of(line) else { return };
        let line_height = crate::detail::line_height(&self.theme);
        let pane = self.diff_pane_mut(place);
        let line = rows.primary(pair);
        pane.selection = None;
        pane.cursor = Some((pane.cursor.filter(|_| extends).map_or(line, |(anchor, _)| anchor), line));
        pane.shows_cursor = true;
        pane.show_row(rows.first[pair], line_height);
    }

    fn move_diff_cursor(&mut self, place: DiffPlace, step: isize, extends: bool, cx: &mut Context<Self>) {
        let Some((_, rows, _)) = self.table_of(place) else { return };
        let next = match self.diff_pane(place).cursor.and_then(|(_, head)| rows.pair_of(head)) {
            Some(pair) => pair.checked_add_signed(step),
            None if step > 0 => Some(0),
            None => rows.pairs.len().checked_sub(1),
        };
        if let Some(next) = next.filter(|n| *n < rows.pairs.len()) {
            self.set_diff_cursor(place, rows.primary(next), extends);
            cx.notify();
        }
    }

    fn move_to_hunk(&mut self, place: DiffPlace, forward: bool, cx: &mut Context<Self>) {
        let Some((diff, rows, _)) = self.table_of(place) else { return };
        let current = self.diff_pane(place).cursor.map(|(_, head)| head);
        let hunks = || diff.lines.iter().enumerate().filter(|(_, l)| l.kind == DiffLineKind::Hunk).map(|(ix, _)| ix);
        let target = if forward {
            hunks().find(|h| current.is_none_or(|c| *h > c))
        } else {
            hunks().filter(|h| current.is_none_or(|c| h + 1 < c)).last()
        };
        let Some(target) = target else { return };
        let line = (0..rows.pairs.len()).map(|p| rows.primary(p)).find(|l| *l > target);
        if let Some(line) = line.or_else(|| rows.pairs.len().checked_sub(1).map(|p| rows.primary(p))) {
            self.set_diff_cursor(place, line, false);
            // The hunk's header shows too.
            if let Some(row) = rows.rows.iter().position(|r| *r == Row::Hunk(target)) {
                let line_height = crate::detail::line_height(&self.theme);
                self.diff_pane(place).show_row(row, line_height);
            }
            cx.notify();
        }
    }

    /// The rows the cursor covers.
    fn cursor_pairs(&self, place: DiffPlace, rows: &RowSet) -> Option<std::ops::RangeInclusive<usize>> {
        let pane = self.diff_pane(place);
        let (anchor, head) = pane.cursor.filter(|_| pane.shows_cursor)?;
        let (a, b) = (rows.pair_of(anchor)?, rows.pair_of(head)?);
        Some(a.min(b)..=a.max(b))
    }

    /// The menu of the cursor's line, at its text.
    pub(crate) fn open_diff_cursor_menu(&mut self, place: DiffPlace, cx: &mut Context<Self>) {
        let Some((_, rows, geometry)) = self.table_of(place) else { return };
        let Some(pairs) = self.cursor_pairs(place, &rows) else { return };
        let pane = self.diff_pane(place);
        let (left, top) = pane.origin();
        let y = (*pairs.end() as f32 + 0.5) * crate::detail::line_height(&self.theme) - pane.scroll_y();
        let position = gpui::point(px(left + geometry.text_start(false) + 1.), px(top + y.clamp(0., pane.height())));
        self.open_diff_menu(place, position, cx);
    }

    /// The lines whose rows the cursor covers.
    pub(crate) fn cursor_lines(&self, place: DiffPlace, rows: &RowSet) -> Vec<usize> {
        self.cursor_pairs(place, rows).map(|pairs| pairs.map(|p| rows.primary(p)).collect()).unwrap_or_default()
    }

    /// Whether lines can't be chosen because whitespace changes are hidden.
    fn hides_changes_whitespace(&self, place: DiffPlace) -> bool {
        place == DiffPlace::Changes && self.store.diff.hides_whitespace_in_changes
    }

    /// The hint beside the line cursor, for a key that would choose lines.
    fn hint_at_cursor(&mut self, place: DiffPlace, cx: &mut Context<Self>) -> bool {
        if !self.hides_changes_whitespace(place) {
            return false;
        }
        let pane = self.diff_pane(place);
        let (left, top) = pane.origin();
        let row = pane.cursor.map_or(0, |(_, head)| head) as f32;
        let y = top + (row + 0.5) * crate::detail::line_height(&self.theme) - pane.scroll_y();
        self.show_whitespace_hint(gpui::point(px(left + 60.), px(y)), cx);
        true
    }

    fn toggle_cursor_rows(&mut self, place: DiffPlace, cx: &mut Context<Self>) {
        let Some((diff, rows, geometry)) = self.table_of(place) else { return };
        if self.hint_at_cursor(place, cx) {
            return;
        }
        let Some(pairs) = self.cursor_pairs(place, &rows).filter(|_| geometry.is_staged) else { return };
        let covered: Vec<usize> = pairs.flat_map(|p| [rows.pairs[p].0, rows.pairs[p].1]).flatten().filter(|ix| diff.lines[*ix].is_change()).collect();
        let (Some(first), Some(last)) = (covered.iter().min(), covered.iter().max()) else { return };
        let between: Vec<usize> = (*first..=*last).filter(|ix| diff.lines[*ix].is_change()).collect();
        self.toggle_lines(self.diff_pane(place).origins_of(&between), cx);
    }

    fn toggle_cursor_block(&mut self, place: DiffPlace, cx: &mut Context<Self>) {
        if self.repo.whitespace_hint.is_some() {
            return self.show_whitespace(cx);
        }
        if self.hint_at_cursor(place, cx) {
            return;
        }
        let Some((diff, rows, geometry)) = self.table_of(place) else { return };
        let pane = self.diff_pane(place);
        let Some(pair) = pane.cursor.filter(|_| pane.shows_cursor && geometry.is_staged).and_then(|(_, head)| rows.pair_of(head)) else { return };
        let (before, after) = rows.pairs[pair];
        if let Some(line) = [before, after].into_iter().flatten().find(|ix| diff.lines[*ix].is_change()) {
            self.toggle_block_of(place, line, cx);
        }
    }

    // MARK: Copying

    fn copied_text(&self, place: DiffPlace) -> Option<String> {
        let (diff, rows, geometry) = self.table_of(place)?;
        if let Some(selection) = self.diff_pane(place).selection.filter(|s| !s.is_empty()) {
            return Some(selected_text(&diff, geometry.key.is_split, &selection));
        }
        let mut lines: Vec<&str> = Vec::new();
        for pair in self.cursor_pairs(place, &rows)? {
            let (before, after) = rows.pairs[pair];
            lines.extend([before, after.filter(|_| after != before)].into_iter().flatten().map(|ix| diff.lines[ix].display_text()));
        }
        Some(lines.join("\n"))
    }

    pub(crate) fn copy_diff_text(&mut self, place: DiffPlace, cx: &mut Context<Self>) {
        if let Some(text) = self.copied_text(place) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(crate) fn select_all_diff_text(&mut self, place: DiffPlace, cx: &mut Context<Self>) {
        let Some((diff, _, geometry)) = self.table_of(place) else { return };
        let pane = self.diff_pane_mut(place);
        let after = geometry.key.is_split && pane.selection.is_some_and(|s| s.after);
        pane.selection = all_text(&diff, geometry.key.is_split, after);
        pane.shows_cursor = false;
        self.pending_focus = Some(self.diff_focus.clone());
        cx.notify();
    }

    // MARK: Menus

    /// Expand Whole File, or Collapse Expanded Lines once expanded.
    pub(crate) fn expansion_entry(&self, place: DiffPlace) -> Option<MenuEntry> {
        let pane = self.diff_pane(place);
        if pane.is_expanded {
            return Some(MenuEntry::item("Collapse Expanded Lines", MenuAction::CollapseDiff(place)));
        }
        let can = pane.expandable.as_ref()?.can_expand_whole();
        let (label, action) = ("Expand Whole File", MenuAction::ExpandDiff(place));
        Some(if can { MenuEntry::item(label, action) } else { MenuEntry::disabled(label, action) })
    }

    fn open_diff_menu(&mut self, place: DiffPlace, position: Point<Pixels>, cx: &mut Context<Self>) {
        let is_staged = self.table_of(place).is_some_and(|(_, _, g)| g.is_staged);
        let discard = |this: &Self, lines: Vec<usize>| {
            let lines = this.diff_pane(place).origins_of(&lines);
            let path = this.repo.changes.selected.clone().filter(|_| this.can_choose_lines() && !lines.is_empty())?;
            let title = if lines.len() == 1 { "Discard Line…".to_string() } else { format!("Discard {} Lines…", lines.len()) };
            Some(vec![MenuEntry::item(title, MenuAction::DiscardLines { path, lines })])
        };
        let entries = match self.diff_hit(place, position) {
            Hit::Gutter { line, .. } => discard(self, vec![line]),
            Hit::Handle { line } => {
                let block = self.diff_pane(place).shown_lines().and_then(|diff| block_ranges(&diff).remove(&line));
                discard(self, block.unwrap_or_default())
            }
            Hit::Numbers { .. } if is_staged => None,
            Hit::Hunk => self.expansion_entry(place).map(|e| vec![e]),
            _ => {
                let copy = ("Copy", MenuAction::CopyDiff(place));
                let mut entries = vec![
                    if self.copied_text(place).is_some() { MenuEntry::item(copy.0, copy.1) } else { MenuEntry::disabled(copy.0, copy.1) },
                    MenuEntry::item("Select All", MenuAction::SelectDiff(place)),
                ];
                if let Some(entry) = self.expansion_entry(place) {
                    entries.extend([MenuEntry::Separator, entry]);
                }
                Some(entries)
            }
        };
        if let Some(entries) = entries {
            self.open_menu(position, entries, cx);
        }
    }

    /// Expands the lines next to a hunk of the shown diff.
    pub(crate) fn expand_hunk(&mut self, place: DiffPlace, hunk: usize, direction: Direction, cx: &mut Context<Self>) {
        self.change_expansion(place, |e| e.expand(hunk, direction, EXPANSION_STEP), cx);
    }
}

/// Scrolling, for what moves the table without the pointer.
pub fn clamped_scroll(y: f32, content: f32, shown: f32) -> f32 {
    y.clamp(0., (content - shown).max(0.))
}

/// A scroll offset as GPUI has it, which is negative.
pub fn offset_of(y: f32) -> Point<Pixels> {
    gpui::point(px(0.), px(-y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff_view::{lay_rows, RowsKey};
    use espalier_git::changes::parse_unified_diff;

    fn sample() -> FileDiff {
        parse_unified_diff("@@ -1,4 +1,4 @@\n one\n-two\n+second line\n three\n@@ -9 +9 @@\n nine\n")
    }

    fn selection(after: bool, from: (usize, usize), to: (usize, usize)) -> TextSelection {
        TextSelection { after, anchor: TextPlace { line: from.0, at: from.1 }, head: TextPlace { line: to.0, at: to.1 } }
    }

    #[test]
    fn copies_one_side_without_headers() {
        let diff = sample();
        assert_eq!(selected_text(&diff, false, &selection(false, (1, 1), (6, 2))), "ne\ntwo\nsecond line\nthree\nni");
        assert_eq!(selected_text(&diff, true, &selection(false, (1, 1), (4, 2))), "ne\ntwo\nth");
        // Backward, on the new side.
        assert_eq!(selected_text(&diff, true, &selection(true, (4, 2), (3, 7))), "line\nth");
    }

    #[test]
    fn words_are_runs_of_a_kind() {
        let text = "let größe_2 =  a.b";
        let word = |at| &text[word_at(text, at)];
        assert_eq!(word(5), "größe_2");
        assert_eq!(word(3), " ");
        assert_eq!(word(15), "  ");
        assert_eq!(word(text.len()), "b");
        assert_eq!(word(text.len() - 2), ".");
        assert_eq!(word_at("", 0), 0..0);
    }

    fn geometry(is_split: bool, is_staged: bool) -> TableGeometry {
        let key = RowsKey { is_split, tab: 4, before: 80, after: 80 };
        TableGeometry { key, char_width: 10., number_width: 40., halves: if is_split { (400., 392.) } else { (792., 0.) }, is_staged }
    }

    #[test]
    fn points_hit_the_parts_of_a_row() {
        let diff = sample();
        let (unified, split) = (geometry(false, true), geometry(true, true));
        let rows = RowSet::new(lay_rows(&diff, unified.key));
        let hit = |row, x| unified.hit(&diff, &rows, row, x, 0.);
        assert_eq!(hit(0, 300.), Hit::Hunk);
        assert_eq!(hit(2, 4.), Hit::Handle { line: 2 });
        assert_eq!(hit(1, 4.), Hit::None);
        assert_eq!(hit(2, 50.), Hit::Gutter { after: false, line: 2 });
        assert_eq!(hit(1, 50.), Hit::Numbers { line: 1 });
        assert_eq!(hit(3, unified.text_start(false) + 21.), Hit::Text { after: false, place: TextPlace { line: 3, at: 2 } });
        assert_eq!(hit(3, 790.), Hit::Text { after: false, place: TextPlace { line: 3, at: 11 } });
        let rows = RowSet::new(lay_rows(&diff, split.key));
        let hit = |row, x| split.hit(&diff, &rows, row, x, 0.);
        assert_eq!(hit(2, 390.), Hit::Gutter { after: false, line: 2 });
        assert_eq!(hit(2, 404.), Hit::Handle { line: 2 });
        assert_eq!(hit(2, 420.), Hit::Gutter { after: true, line: 3 });
        assert_eq!(hit(2, split.text_start(true)), Hit::Text { after: true, place: TextPlace { line: 3, at: 0 } });
    }

    #[test]
    fn a_drag_past_the_text_takes_the_nearest() {
        let diff = sample();
        let split = geometry(true, false);
        let rows = RowSet::new(lay_rows(&diff, split.key));
        let near = |row| split.nearest_place(&diff, &rows, row, false, 0., 0.);
        assert_eq!(near(0), Some(TextPlace { line: 1, at: 0 }));
        assert_eq!(near(4), Some(TextPlace { line: 4, at: 5 }));
        assert_eq!(near(99), Some(TextPlace { line: 6, at: 4 }));
    }
}
