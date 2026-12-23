// A file's diff, in Changes, a commit, and a stash (Diff/DiffContainer.swift
// and Diff/Text): unified or split, its lines wrapped or scrolled sideways,
// colored by syntax once the files' whole text is read, with what changed
// inside a line in a stronger tint; or an image's versions, a submodule's
// move, or a message. In Changes the lines take the staging gutter: the
// handle, the numbers on their band, and each hunk's checkbox.
//
// The table's rows are visual lines, all one height, so a wrapped line is
// several rows.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;

use espalier_git::{AppFileStatusKind, DiffContent, DiffLineKind, DiffSource, ExecOptions, FileDiff, GitRuntime, LineSelection};
use espalier_syntax::{LineTokens, TokenStyle};
use espalier_theme::{metrics, Dynamic, Theme};
use gpui::{
    canvas, div, prelude::*, px, uniform_list, AnyElement, Context, Div, HighlightStyle, Hsla, MouseButton, StyledText, UniformListScrollHandle, Window,
};
use serde::{Deserialize, Serialize};

use crate::changes::{block_ranges, checkbox_sized, hunk_ranges, Check, INCLUDED, INCLUDED_NUMBER_CELL};
use crate::detail::{split_path, tint, code_size, line_height, HEADER_PADDING, HEADER_TILE_SIZE};
use crate::diff_images::{ImageDiffType, Images};
use crate::diff_text::{changed_ranges, columns, Laid};
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::style::{hsla, mono, sans, ThemeExt};
use crate::views::MainWindow;

/// The table's fixed sizes (DiffTableMetrics).
const HANDLE_WIDTH: f32 = 8.0;
pub(crate) const NUMBER_PADDING: f32 = 8.0;
pub(crate) const NUMBER_SCALE: f32 = 11.0 / 11.5;
const TEXT_INSET: f32 = 4.0;
const TRAILING_INSET: f32 = 8.0;
const HUNK_CHECKBOX: f32 = 14.0;
const CHANGE_RADIUS: f32 = 3.0;
const MIN_COLUMNS: usize = 8;
const MIN_DIGITS: usize = 3;
const EXCLUDED_TEXT_OPACITY: f32 = 0.4;
/// Line tints, light and dark, before the theme's strength (DiffColors).
const ADDED_LINE: (f32, f32) = (0.075, 0.08);
const DELETED_LINE: (f32, f32) = (0.065, 0.08);
const ADDED_CHANGE: (f32, f32) = (0.20, 0.20);
const DELETED_CHANGE: (f32, f32) = (0.18, 0.18);
const EXCLUDED_ADDED_LINE: (f32, f32) = (0.03, 0.04);
const EXCLUDED_DELETED_LINE: (f32, f32) = (0.025, 0.04);
const CHANGED_NUMBER: f32 = 0.7;
const WARNING_TINT: (f32, f32) = (0.07, 0.07);
/// A pane's message (CenteredMessageMetrics).
const MESSAGE_BOX: f32 = 52.0;
const MESSAGE_SYMBOL_SCALE: f32 = 0.44;
const MESSAGE_WIDTH: f32 = 620.0;
/// PlaceTiles.radiusRatio.
const MESSAGE_RADIUS_RATIO: f32 = 0.31;

/// How diffs show, in every repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiffPreferences {
    pub is_split: bool,
    pub wraps_lines: bool,
    pub hides_whitespace_in_changes: bool,
    pub hides_whitespace_in_history: bool,
    #[serde(default)]
    pub hides_whitespace_in_pull_requests: bool,
    pub image_type: ImageDiffType,
    pub tab_size: usize,
}

impl Default for DiffPreferences {
    fn default() -> Self {
        Self {
            is_split: false,
            wraps_lines: true,
            hides_whitespace_in_changes: false,
            hides_whitespace_in_history: false,
            hides_whitespace_in_pull_requests: false,
            image_type: ImageDiffType::TwoUp,
            tab_size: 4,
        }
    }
}

/// Which place's diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffPlace {
    Changes,
    /// Everything on the branch, for reading.
    AllWork,
    History,
    Stash,
    PullRequest,
    /// Preview Pull Request.
    Preview,
    /// What a resolution would make of a conflicted file.
    Resolution,
}

/// What's drawn on the lines once their files are read, by line index.
#[derive(Default)]
struct Marks {
    tokens: HashMap<usize, LineTokens>,
    changed: HashMap<usize, Range<usize>>,
}

/// A visual line of the table: a diff line on each side (unified: always
/// before), and which of its visual lines this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Hunk(usize),
    Lines { before: Option<usize>, after: Option<usize>, part: usize },
    NoNewline { before: bool, after: bool },
}

/// What the rows were laid out for.
#[derive(Clone, Copy, PartialEq, Eq)]
struct RowsKey {
    is_split: bool,
    tab: usize,
    before: usize,
    after: usize,
}

pub struct DiffPane {
    pub value: Option<Result<Rc<FileDiff>, String>>,
    source: Option<DiffSource>,
    generation: u64,
    is_read: bool,
    marks: Rc<Marks>,
    shows_large: bool,
    /// The table's size when last drawn.
    size: Rc<Cell<(f32, f32)>>,
    rows: RefCell<Option<(RowsKey, Rc<Vec<Row>>)>>,
    scroll: UniformListScrollHandle,
    scroll_x: f32,
    pub(crate) images: Option<Rc<Images>>,
    /// The swipe and onion skin sliders.
    pub(crate) sliders: (f32, f32),
}

impl Default for DiffPane {
    fn default() -> Self {
        Self {
            value: None,
            source: None,
            generation: 0,
            is_read: true,
            marks: Rc::default(),
            shows_large: false,
            size: Rc::new(Cell::new((600., 500.))),
            rows: RefCell::default(),
            scroll: UniformListScrollHandle::new(),
            scroll_x: 0.,
            images: None,
            sliders: (0., 0.01),
        }
    }
}

impl DiffPane {
    pub fn clear(&mut self) {
        self.replace(None, None);
    }

    /// Shows `source`'s diff. The same diff again keeps its colors, and the
    /// same file's its place.
    pub fn show(&mut self, source: DiffSource, value: Result<FileDiff, String>) {
        let is_same_file = self.source.as_ref().is_some_and(|s| match (s, &source) {
            (DiffSource::Working(a), DiffSource::Working(b)) => a.path == b.path,
            (DiffSource::Since { file: a, .. }, DiffSource::Since { file: b, .. }) => a.path == b.path,
            (DiffSource::Resolution { path: a, .. }, DiffSource::Resolution { path: b, .. }) => a == b,
            (a, b) => a == b,
        });
        if is_same_file && matches!((&self.value, &value), (Some(Ok(old)), Ok(new)) if **old == *new) {
            self.source = Some(source);
            return;
        }
        let shows_large = is_same_file && self.shows_large;
        let scroll = self.scroll.clone();
        self.replace(Some(source), Some(value.map(Rc::new)));
        self.shows_large = shows_large;
        if is_same_file {
            self.scroll = scroll;
        }
    }

    pub(crate) fn measured(&self) -> Rc<Cell<(f32, f32)>> {
        self.size.clone()
    }

    fn replace(&mut self, source: Option<DiffSource>, value: Option<Result<Rc<FileDiff>, String>>) {
        let (generation, size) = (self.generation + 1, self.size.clone());
        *self = Self { is_read: value.is_none(), value, source, generation, size, ..Default::default() };
    }
}

// MARK: - Reading the files

/// Colors and changed ranges for a text diff's lines.
fn read_marks(diff: &FileDiff, source: &DiffSource, runtime: &GitRuntime, path: &std::path::Path) -> Marks {
    let mut marks = Marks::default();
    for (old, new) in pairs(diff) {
        if let Some((a, b)) = changed_ranges(diff.lines[old].display_text(), diff.lines[new].display_text()) {
            marks.changed.insert(old, a);
            marks.changed.insert(new, b);
        }
    }
    marks.changed.retain(|_, r| r.start < r.end);

    // Context lines are colored from the new file only when nothing was
    // deleted, so one file is enough where it can be.
    let any = |kind| diff.lines.iter().any(|l| l.kind == kind);
    let uses_new = any(DiffLineKind::Add) && !any(DiffLineKind::Delete);
    let (mut old_lines, mut new_lines) = (HashMap::new(), HashMap::new());
    for (ix, line) in diff.lines.iter().enumerate() {
        match (line.kind, line.old_number, line.new_number) {
            (DiffLineKind::Hunk, ..) => {}
            (DiffLineKind::Context, _, Some(n)) if uses_new => drop(new_lines.insert(n as usize - 1, ix)),
            (DiffLineKind::Add, _, Some(n)) => drop(new_lines.insert(n as usize - 1, ix)),
            (_, Some(n), _) => drop(old_lines.insert(n as usize - 1, ix)),
            _ => {}
        }
    }
    if espalier_syntax::grammar_for_path(source.path()).is_none() {
        return marks;
    }
    let (old, new) = source.texts(runtime, path, espalier_syntax::MAX_CONTENT_LENGTH);
    for (text, wanted) in [(old, old_lines), (new, new_lines)] {
        let Some(text) = text.filter(|_| !wanted.is_empty()) else { continue };
        let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
        // A line that isn't the file's (it changed meanwhile) isn't colored.
        let numbers: BTreeSet<usize> =
            wanted.iter().filter(|(n, ix)| lines.get(**n) == Some(&diff.lines[**ix].display_text())).map(|(n, _)| *n).collect();
        for (number, tokens) in espalier_syntax::highlight(&lines, source.path(), &numbers) {
            marks.tokens.insert(wanted[&number], tokens);
        }
    }
    marks
}

/// The deleted and added lines that stand for each other: in order, in runs
/// with as many of one as of the other.
fn pairs(diff: &FileDiff) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for (deleted, added) in runs(diff) {
        if deleted.len() == added.len() {
            pairs.extend(deleted.into_iter().zip(added));
        }
    }
    pairs
}

/// Each run of changed lines: its deleted ones and its added ones.
fn runs(diff: &FileDiff) -> Vec<(Vec<usize>, Vec<usize>)> {
    let mut runs = Vec::new();
    let mut run = (Vec::new(), Vec::new());
    for (ix, line) in diff.lines.iter().enumerate() {
        match line.kind {
            DiffLineKind::Delete => run.0.push(ix),
            DiffLineKind::Add => run.1.push(ix),
            _ if run.0.is_empty() && run.1.is_empty() => {}
            _ => runs.push(std::mem::take(&mut run)),
        }
    }
    if !run.0.is_empty() || !run.1.is_empty() {
        runs.push(run);
    }
    runs
}

// MARK: - Rows

fn lay_rows(diff: &FileDiff, key: RowsKey) -> Vec<Row> {
    let mut rows = Vec::with_capacity(diff.lines.len() + 8);
    let count = |ix: Option<usize>, per_line| ix.map_or(0, |ix| Laid::count(diff.lines[ix].display_text(), key.tab, per_line));
    let mut push = |before: Option<usize>, after: Option<usize>| {
        // Unified, a line is on the one side, whichever file it's in.
        let (before, after) = if key.is_split { (before, after) } else { (before.or(after), None) };
        for part in 0..count(before, key.before).max(count(after, key.after)) {
            rows.push(Row::Lines { before, after, part });
        }
        let ends = |ix: Option<usize>| ix.is_some_and(|ix| diff.lines[ix].no_trailing_newline);
        if ends(before) || ends(after) {
            rows.push(Row::NoNewline { before: ends(before), after: ends(after) });
        }
    };
    let mut changes = runs(diff).into_iter();
    let mut ix = 0;
    let mut hunks = Vec::new();
    while ix < diff.lines.len() {
        match diff.lines[ix].kind {
            DiffLineKind::Hunk => {
                hunks.push(ix);
                push(Some(ix), Some(ix));
                ix += 1;
            }
            DiffLineKind::Context => {
                push(Some(ix), Some(ix));
                ix += 1;
            }
            _ => {
                let Some((deleted, added)) = changes.next() else { break };
                ix += deleted.len() + added.len();
                let paired = if key.is_split { deleted.len().min(added.len()) } else { 0 };
                for i in 0..paired {
                    push(Some(deleted[i]), Some(added[i]));
                }
                for line in &deleted[paired..] {
                    push(Some(*line), None);
                }
                for line in &added[paired..] {
                    push(None, Some(*line));
                }
            }
        }
    }
    // A hunk's header is one row, cut off where it doesn't fit.
    let mut last = None;
    rows.retain_mut(|row| match *row {
        Row::Lines { before: Some(ix), .. } if hunks.binary_search(&ix).is_ok() => {
            *row = Row::Hunk(ix);
            last.replace(ix) != Some(ix)
        }
        _ => true,
    });
    rows
}

/// What the table draws rows with.
struct Table {
    theme: Theme,
    diff: Rc<FileDiff>,
    marks: Rc<Marks>,
    key: RowsKey,
    wraps: bool,
    char_width: f32,
    number_width: f32,
    /// The old half's width, and the new one's where it's split.
    halves: (f32, f32),
    scroll_x: f32,
    staging: Option<Staging>,
}

/// The lines the commit includes, and what a click on them takes.
pub struct Staging {
    pub path: String,
    pub selection: LineSelection,
    /// Lines can be chosen now.
    pub is_enabled: bool,
}

impl Table {
    fn token_color(&self, style: TokenStyle) -> Hsla {
        let s = &self.theme.definition.syntax;
        self.theme.col(match style {
            TokenStyle::Keyword => s.keyword,
            TokenStyle::String => s.string,
            TokenStyle::Comment => s.comment,
            TokenStyle::Number => s.number,
            TokenStyle::Type => s.type_name,
            TokenStyle::Function => s.function,
            TokenStyle::OperatorOrPunctuation => s.operator_or_punctuation,
        })
    }

    fn change_tint(&self, color: Dynamic, (light, dark): (f32, f32)) -> Hsla {
        let (l, d) = self.theme.definition.diff_line_strength;
        tint(&self.theme, color, (light * l, dark * d))
    }

    /// Whether the commit includes a changed line; None where lines can't
    /// be chosen.
    fn included(&self, ix: usize) -> Option<bool> {
        self.staging.as_ref().filter(|_| self.diff.lines[ix].is_change()).map(|s| s.selection.is_selected(ix))
    }

    /// A visual line's text, colored, over what changed in it.
    fn text(&self, ix: usize, part: usize, per_line: usize) -> Option<Div> {
        let line = &self.diff.lines[ix];
        let laid = Laid::new(line.display_text(), self.key.tab, per_line);
        let shown = laid.parts.get(part)?;
        let text = &laid.text[shown.range.clone()];
        let is_excluded = self.included(ix) == Some(false);
        let colors: Vec<(Range<usize>, HighlightStyle)> = self
            .marks
            .tokens
            .get(&ix)
            .into_iter()
            .flatten()
            .filter_map(|(range, style)| Some((laid.within(range, part)?, self.token_color(*style).into())))
            .collect();
        let indent = shown.indent as f32 * self.char_width;
        let change = self.marks.changed.get(&ix).filter(|_| !is_excluded).and_then(|r| laid.within(r, part)).map(|range| {
            let d = &self.theme.definition;
            let color = if line.kind == DiffLineKind::Add {
                self.change_tint(d.add, ADDED_CHANGE)
            } else {
                self.change_tint(d.delete, DELETED_CHANGE)
            };
            let start = columns(&text[..range.start], self.key.tab) as f32;
            let wide = columns(&text[range], self.key.tab) as f32;
            div()
                .absolute()
                .top_0()
                .h_full()
                .left(px(indent + start * self.char_width))
                .w(px(wide * self.char_width))
                .rounded(px(CHANGE_RADIUS))
                .bg(color)
        });
        Some(
            div()
                .relative()
                .h_full()
                .flex()
                .items_center()
                .left(px(-self.scroll_x))
                .children(change)
                .child(
                    div()
                        .relative()
                        .pl(px(indent))
                        .when(is_excluded, |d| d.opacity(EXCLUDED_TEXT_OPACITY))
                        .child(StyledText::new(text.to_string()).with_highlights(colors)),
                ),
        )
    }

    fn number_color(&self, kind: DiffLineKind) -> Hsla {
        let d = &self.theme.definition;
        match kind {
            // Frost's changed lines' numbers are the context's gray.
            _ if d.is_frost() => self.theme.col(d.text3),
            DiffLineKind::Add => tint(&self.theme, d.add, (CHANGED_NUMBER, CHANGED_NUMBER)),
            DiffLineKind::Delete => tint(&self.theme, d.delete, (CHANGED_NUMBER, CHANGED_NUMBER)),
            _ => self.theme.col(d.text3),
        }
    }

    fn number(&self, number: Option<u32>, color: Hsla) -> Div {
        mono(div(), &self.theme, code_size(&self.theme) * NUMBER_SCALE, 400)
            .w(px(self.number_width))
            .h_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end()
            .px(px(NUMBER_PADDING))
            .text_color(color)
            .children(number.map(|n| n.to_string()))
    }

    /// One side of a row: numbers, marker, and text; the old half of a
    /// split diff that takes the staging handle is turned around, its
    /// number against the handle in the middle.
    fn half(&self, row: usize, line: Option<usize>, part: usize, is_after: bool, cx: &mut Context<MainWindow>) -> Div {
        let d = &self.theme.definition;
        let is_split = self.key.is_split;
        let (width, per_line) = if is_after { (self.halves.1, self.key.after) } else { (self.halves.0, self.key.before) };
        let half = div().w(px(width)).h_full().flex_shrink_0().flex().items_center().overflow_hidden();
        let Some(ix) = line else { return half };
        let line = &self.diff.lines[ix];
        let included = self.included(ix);
        let band = match line.kind {
            DiffLineKind::Add if included == Some(false) => Some(self.change_tint(d.add, EXCLUDED_ADDED_LINE)),
            DiffLineKind::Add => Some(self.change_tint(d.add, ADDED_LINE)),
            DiffLineKind::Delete if included == Some(false) => Some(self.change_tint(d.delete, EXCLUDED_DELETED_LINE)),
            DiffLineKind::Delete => Some(self.change_tint(d.delete, DELETED_LINE)),
            _ => None,
        };
        let color = self.number_color(line.kind);
        let first = |n: Option<u32>| n.filter(|_| part == 0);
        let mut numbers = div().id((if is_after { "numbers-after" } else { "numbers" }, row)).h_full().flex().flex_shrink_0();
        if !is_split || !is_after {
            numbers = numbers.child(self.number(first(line.old_number), color));
        }
        if !is_split || is_after {
            numbers = numbers.child(self.number(first(line.new_number), color));
        }
        if included == Some(true) {
            let cell = self.theme.c(INCLUDED.at_alpha(INCLUDED_NUMBER_CELL.0, INCLUDED_NUMBER_CELL.1));
            numbers = numbers.bg(hsla(cell.over(self.theme.c(d.background))));
        }
        if included.is_some() && self.staging.as_ref().is_some_and(|s| s.is_enabled) {
            numbers = numbers.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.toggle_lines(vec![ix], cx)));
        }
        let (marker, marker_color) = match line.kind {
            DiffLineKind::Add if part == 0 => ("+", d.add),
            DiffLineKind::Delete if part == 0 => ("−", d.delete),
            _ => ("", d.text3),
        };
        let marker = div().w(px(self.char_width + TEXT_INSET)).flex_shrink_0().text_color(self.theme.col(marker_color)).child(marker);
        let text = div().flex_1().min_w_0().h_full().overflow_hidden().children(self.text(ix, part, per_line));
        let half = half.when_some(band, |h, band| h.bg(band));
        if is_split && !is_after && self.staging.is_some() {
            half.pl(px(NUMBER_PADDING)).child(marker).child(text).child(div().w(px(TRAILING_INSET)).flex_shrink_0()).child(numbers)
        } else {
            half.child(numbers).child(marker).child(text).child(div().w(px(TRAILING_INSET)).flex_shrink_0())
        }
    }

    /// The bar beside changed lines: the blue for those the commit
    /// includes, split in two where a row's sides differ.
    fn handle(&self, row: usize, lines: &[usize], block: Vec<usize>, cx: &mut Context<MainWindow>) -> gpui::Stateful<Div> {
        let bar = div().id(("handle", row)).w(px(HANDLE_WIDTH)).h_full().flex_shrink_0().flex();
        let states: Vec<bool> = lines.iter().filter_map(|ix| self.included(*ix)).collect();
        let (Some(first), Some(last)) = (states.first(), states.last()) else { return bar };
        let color = |on: bool| self.theme.col(if on { INCLUDED } else { self.theme.definition.line2 });
        let bar = bar.child(div().flex_1().h_full().bg(color(*first))).child(div().flex_1().h_full().bg(color(*last)));
        if self.staging.as_ref().is_some_and(|s| s.is_enabled) {
            bar.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.toggle_lines(block.clone(), cx)))
        } else {
            bar
        }
    }

    /// Git's "@@" line: at the code's left edge, or after the hunk's
    /// checkbox.
    fn hunk(&self, ix: usize, changes: &[usize], cx: &mut Context<MainWindow>) -> AnyElement {
        let d = &self.theme.definition;
        let numbers = if self.key.is_split { 1. } else { 2. };
        let start = if self.staging.is_some() && !self.key.is_split { HANDLE_WIDTH } else { 0. };
        let gutter = start + numbers * self.number_width;
        let row = mono(div(), &self.theme, code_size(&self.theme), 400)
            .id(("hunk", ix))
            .h(px(line_height(&self.theme)))
            .w_full()
            .flex()
            .items_center()
            .bg(self.theme.col(d.hunk))
            .text_color(self.theme.col(d.text2))
            .whitespace_nowrap()
            .overflow_hidden();
        let header = div().child(self.diff.lines[ix].display_text().replace('\t', " "));
        let Some(staging) = &self.staging else {
            return row.pl(px(gutter + self.char_width + TEXT_INSET)).child(header).into_any_element();
        };
        let on = changes.iter().filter(|i| staging.selection.is_selected(**i)).count();
        let state = if on == 0 {
            Check::Off
        } else if on == changes.len() {
            Check::On
        } else {
            Check::Mixed
        };
        let changes = changes.to_vec();
        row.pl(px(gutter + TEXT_INSET))
            .child(checkbox_sized(&self.theme, state, staging.is_enabled, HUNK_CHECKBOX))
            .child(div().w(px(TEXT_INSET * 2.)).flex_shrink_0())
            .child(header)
            .when(staging.is_enabled, |r| r.on_click(cx.listener(move |this, _, _, cx| this.toggle_lines(changes.clone(), cx))))
            .into_any_element()
    }

    /// "No newline at end of file" under the line without one.
    fn no_newline(&self, (before, after): (bool, bool)) -> AnyElement {
        let color = self.theme.col(self.theme.definition.text3);
        let note = |shown: bool, width: f32, numbers: f32| {
            div().w(px(width)).flex_shrink_0().h_full().flex().items_center().overflow_hidden().when(shown, |d| {
                d.pl(px(numbers * self.number_width))
                    .child(div().w(px(self.char_width + TEXT_INSET)).flex_shrink_0().child(icon(Icon::NoNewline, 8., color)))
                    .child("No newline at end of file")
            })
        };
        let row = mono(div(), &self.theme, code_size(&self.theme), 400).h(px(line_height(&self.theme))).w_full().flex().text_color(color).whitespace_nowrap();
        let handle = || self.staging.is_some().then(|| div().w(px(HANDLE_WIDTH)).flex_shrink_0());
        if self.key.is_split {
            row.child(note(before, self.halves.0, 1.)).children(handle()).child(note(after, self.halves.1, 1.)).into_any_element()
        } else {
            row.children(handle()).child(note(before, self.halves.0, 2.)).into_any_element()
        }
    }

    fn lines(&self, row: usize, (before, after, part): (Option<usize>, Option<usize>, usize), blocks: &HashMap<usize, Vec<usize>>, cx: &mut Context<MainWindow>) -> AnyElement {
        let changed: Vec<usize> = [before, after].into_iter().flatten().filter(|ix| self.diff.lines[*ix].is_change()).collect();
        let block = changed.first().and_then(|ix| blocks.get(ix)).cloned().unwrap_or_default();
        let mut line = mono(div(), &self.theme, code_size(&self.theme), 400).h(px(line_height(&self.theme))).w_full().flex().items_center().whitespace_nowrap();
        let handle = self.staging.is_some().then(|| self.handle(row, &changed, block.clone(), cx));
        if self.key.is_split {
            let divider = || div().w(px(1.)).h_full().flex_shrink_0().bg(self.theme.col(self.theme.definition.line));
            line = line.child(self.half(row, before, part, false, cx));
            line = match handle {
                Some(handle) if !changed.is_empty() => line.child(handle),
                Some(handle) => line.child(handle.justify_center().child(divider())),
                None => line.child(divider()),
            };
            line = line.child(self.half(row, after, part, true, cx));
        } else {
            line = line.children(handle).child(self.half(row, before, part, false, cx));
        }
        if let Some(staging) = self.staging.as_ref().filter(|s| s.is_enabled && !changed.is_empty()) {
            let path = staging.path.clone();
            line = line.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let discard = |lines: &[usize]| MenuAction::DiscardLines { path: path.clone(), lines: lines.to_vec() };
                    let title = if changed.len() == 1 { "Discard Line…".to_string() } else { format!("Discard {} Lines…", changed.len()) };
                    let mut entries = vec![MenuEntry::item(title, discard(&changed))];
                    if block.len() > changed.len() {
                        entries.push(MenuEntry::item(format!("Discard {} Lines…", block.len()), discard(&block)));
                    }
                    this.open_menu(event.position, entries, cx);
                }),
            );
        }
        line.into_any_element()
    }
}

// MARK: - The view

impl MainWindow {
    pub(crate) fn diff_pane(&self, place: DiffPlace) -> &DiffPane {
        match place {
            DiffPlace::Changes => &self.changes.diff,
            DiffPlace::AllWork => &self.all_work.diff,
            DiffPlace::History => &self.diff,
            DiffPlace::Stash => &self.stash.diff,
            DiffPlace::PullRequest => &self.pull.diff,
            DiffPlace::Preview => &self.preview_diff,
            DiffPlace::Resolution => &self.ai_conflicts.diff,
        }
    }

    pub(crate) fn diff_pane_mut(&mut self, place: DiffPlace) -> &mut DiffPane {
        match place {
            DiffPlace::Changes => &mut self.changes.diff,
            DiffPlace::AllWork => &mut self.all_work.diff,
            DiffPlace::History => &mut self.diff,
            DiffPlace::Stash => &mut self.stash.diff,
            DiffPlace::PullRequest => &mut self.pull.diff,
            DiffPlace::Preview => &mut self.preview_diff,
            DiffPlace::Resolution => &mut self.ai_conflicts.diff,
        }
    }

    /// Whether a place's diffs leave whitespace changes out; None where
    /// there's no choice.
    pub(crate) fn hides_whitespace(&self, place: DiffPlace) -> Option<bool> {
        match place {
            DiffPlace::Changes | DiffPlace::AllWork => Some(self.store.diff.hides_whitespace_in_changes),
            DiffPlace::History => Some(self.store.diff.hides_whitespace_in_history),
            DiffPlace::PullRequest | DiffPlace::Preview => Some(self.store.diff.hides_whitespace_in_pull_requests),
            DiffPlace::Stash | DiffPlace::Resolution => None,
        }
    }

    /// Loads `source`'s diff into a place.
    pub(crate) fn load_diff(&mut self, place: DiffPlace, source: DiffSource) {
        let Some(runtime) = &self.runtime else { return };
        let hides = self.hides_whitespace(place).unwrap_or(false);
        let value = source.load(runtime, &self.path, &ExecOptions::default(), hides).map_err(|e| e.to_string());
        self.diff_pane_mut(place).show(source, value);
    }

    pub(crate) fn change_diff_preferences(&mut self, change: impl FnOnce(&mut DiffPreferences), cx: &mut Context<Self>) {
        let before = self.store.diff;
        change(&mut self.store.diff);
        self.store.save();
        let after = self.store.diff;
        for (place, reloads) in [
            (DiffPlace::Changes, before.hides_whitespace_in_changes != after.hides_whitespace_in_changes),
            (DiffPlace::AllWork, before.hides_whitespace_in_changes != after.hides_whitespace_in_changes),
            (DiffPlace::History, before.hides_whitespace_in_history != after.hides_whitespace_in_history),
            (DiffPlace::PullRequest, before.hides_whitespace_in_pull_requests != after.hides_whitespace_in_pull_requests),
            (DiffPlace::Preview, before.hides_whitespace_in_pull_requests != after.hides_whitespace_in_pull_requests),
        ] {
            if let Some(source) = self.diff_pane(place).source.clone().filter(|_| reloads) {
                self.load_diff(place, source);
            }
        }
        cx.notify();
    }

    /// Starts reading the files of diffs that were just shown, off the main
    /// thread. A diff replaced meanwhile drops what was read for it.
    pub(crate) fn read_diffs(&mut self, cx: &mut Context<Self>) {
        let checker = self.theme.c(self.theme.definition.field);
        for place in [DiffPlace::Changes, DiffPlace::AllWork, DiffPlace::History, DiffPlace::Stash, DiffPlace::PullRequest, DiffPlace::Preview, DiffPlace::Resolution] {
            let Some(runtime) = self.runtime.clone() else { return };
            let path = self.path.clone();
            let svg = cx.svg_renderer();
            let pane = self.diff_pane_mut(place);
            if std::mem::replace(&mut pane.is_read, true) {
                continue;
            }
            let (Some(Ok(diff)), Some(source)) = (&pane.value, pane.source.clone()) else { continue };
            let (diff, generation) = ((**diff).clone(), pane.generation);
            let task = cx.background_executor().spawn(async move {
                match &diff.content {
                    DiffContent::Text | DiffContent::LargeText => (Some(read_marks(&diff, &source, &runtime, &path)), None),
                    DiffContent::Image { previous, current } => {
                        (None, Some(Images::read(source.path(), previous.as_deref(), current.as_deref(), checker, svg)))
                    }
                    _ => (None, None),
                }
            });
            cx.spawn(async move |this, cx| {
                let (marks, images) = task.await;
                this.update(cx, |this, cx| {
                    let pane = this.diff_pane_mut(place);
                    if pane.generation != generation {
                        return;
                    }
                    if let Some(marks) = marks {
                        pane.marks = Rc::new(marks);
                    }
                    pane.images = images.map(Rc::new);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// The width of a character of the diff's code.
    pub(crate) fn measure_code(&mut self, window: &Window) {
        let fonts = self.theme.definition.fonts;
        let size = px(code_size(&self.theme) * fonts.code_scale);
        let system = window.text_system();
        let font = system.resolve_font(&gpui::font(fonts.code_family));
        self.code_width = system.ch_advance(font, size).map_or(f32::from(size) * 0.6, f32::from);
    }

    /// The header over a diff: the file's tile, name, and folder, what
    /// follows them, and the options menu; a rename's old and new paths on
    /// a line of their own.
    pub(crate) fn diff_header(
        &self,
        place: DiffPlace,
        (path, old_path, kind): (&str, Option<&str>, AppFileStatusKind),
        accessory: AnyElement,
        open: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let (name, dir) = split_path(path);
        let shows_tile = !d.is_frost();
        let (name_size, name_weight) = if shows_tile { (15., 700) } else { (13., 500) };
        let button = |id: &'static str, image: Icon, color: Hsla| {
            div()
                .id(id)
                .size(px(metrics::control::SMALL))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .hover(move |s| s.bg(t.col(t.definition.hover)))
                .child(icon(image, 15., color))
        };
        let row = div()
            .h(px(d.pane_header_height()))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .children(shows_tile.then(|| self.status_tile(kind, HEADER_TILE_SIZE)))
            .child(sans(div().min_w_0().truncate(), &t, name_size, name_weight).child(name.to_string()))
            .child(sans(div().flex_1().min_w_0().truncate(), &t, 12.0, 400).text_color(t.col(d.text3)).child(dir.to_string()))
            .child(accessory)
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .children(open.map(|file| {
                        button("diff-open", Icon::OpenExternally, t.col(d.text2)).on_click(cx.listener(move |this, _, window, cx| {
                            this.run_menu_action(MenuAction::OpenFile(file.clone()), window, cx);
                        }))
                    }))
                    .child(button("diff-options", Icon::Ellipsis, t.col(d.text3)).on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                        this.open_diff_options(place, event.position(), cx);
                    }))),
            );
        let renamed = old_path.map(|old| {
            mono(div(), &t, 11.0, 400)
                .pl(px(if shows_tile { HEADER_TILE_SIZE + 8. } else { 0. }))
                .pb(px(8.))
                .truncate()
                .text_color(t.col(d.text3))
                .child(format!("{old} → {path}"))
        });
        div().flex().flex_col().flex_shrink_0().w_full().pl(px(if shows_tile { HEADER_PADDING } else { 12. })).pr(px(8.)).child(row).children(renamed)
    }

    fn open_diff_options(&mut self, place: DiffPlace, position: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let p = self.store.diff;
        let mut entries = vec![
            MenuEntry::choice("Unified", "", !p.is_split, MenuAction::SetSplitDiff(false)),
            MenuEntry::choice("Split", "", p.is_split, MenuAction::SetSplitDiff(true)),
            MenuEntry::Separator,
        ];
        if let Some(hides) = self.hides_whitespace(place) {
            entries.push(MenuEntry::choice("Hide Whitespace Changes", "", hides, MenuAction::ToggleHideWhitespace(place)));
        }
        entries.push(MenuEntry::choice("Wrap Lines", "", p.wraps_lines, MenuAction::ToggleWrapLines));
        self.open_menu(position, entries, cx);
    }

    /// A pane's message: a symbol on its box, a title, and what follows.
    pub(crate) fn pane_message(&self, symbol: Icon, title: &str, description: Option<&str>, action: Option<AnyElement>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p(px(16.))
            .child(
                div()
                    .size(px(MESSAGE_BOX))
                    .rounded(px(MESSAGE_BOX * MESSAGE_RADIUS_RATIO))
                    .bg(t.col(d.field))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(symbol, MESSAGE_BOX * MESSAGE_SYMBOL_SCALE, t.col(d.text2))),
            )
            .child(sans(div(), &t, 17.0, 700).mt(px(16.)).max_w(px(MESSAGE_WIDTH)).text_center().child(title.to_string()))
            .children(description.map(|text| {
                sans(div(), &t, 12.0, 400).mt(px(6.)).max_w(px(MESSAGE_WIDTH)).text_center().text_color(t.col(d.text2)).child(text.to_string())
            }))
            .children(action.map(|a| div().mt(px(20.)).child(a)))
            .into_any_element()
    }

    /// A place's diff: its lines, images, submodule, or message.
    pub(crate) fn diff_body(&self, place: DiffPlace, staging: Option<Staging>, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.diff_pane(place);
        let (Some(value), Some(source)) = (&pane.value, &pane.source) else { return div().into_any_element() };
        let diff = match value {
            Ok(diff) => diff,
            Err(error) => return self.pane_message(Icon::StatusWarning, "Couldn't Load Changes", Some(error), None),
        };
        match &diff.content {
            DiffContent::Binary => {
                let file = self.path.join(source.path());
                let open = (matches!(place, DiffPlace::Changes | DiffPlace::AllWork) && file.exists()).then(|| {
                    self.small_button("open-binary", "Open with Default App")
                        .on_click(cx.listener(move |this, _, window, cx| this.run_menu_action(MenuAction::OpenFile(file.clone()), window, cx)))
                        .into_any_element()
                });
                self.pane_message(Icon::File, "This binary file has changed", None, open)
            }
            DiffContent::Unrenderable => self.pane_message(Icon::FileSearch, "This diff is too large to show", None, None),
            DiffContent::LargeText if !pane.shows_large => {
                let show = self.small_button("show-large-diff", "Show Diff").on_click(cx.listener(move |this, _, _, cx| {
                    this.diff_pane_mut(place).shows_large = true;
                    cx.notify();
                }));
                self.pane_message(
                    Icon::FileSearch,
                    "This diff is too large to show automatically",
                    Some("You can show it anyway, but Espalier may slow down."),
                    Some(show.into_any_element()),
                )
            }
            DiffContent::Image { .. } => self.image_diff(place, source.kind(), cx),
            DiffContent::Submodule(submodule) => self.submodule_diff(submodule, !matches!(place, DiffPlace::Changes | DiffPlace::AllWork), cx),
            DiffContent::Text | DiffContent::LargeText if diff.lines.is_empty() => {
                let (symbol, title) = match source.kind() {
                    AppFileStatusKind::New | AppFileStatusKind::Untracked => (Icon::File, "The file is empty"),
                    AppFileStatusKind::Renamed if self.is_changed_rename(source) => (Icon::Rename, "The file was renamed and includes changes"),
                    AppFileStatusKind::Renamed => (Icon::Rename, "The file was renamed but not changed"),
                    _ if self.hides_whitespace(place) == Some(true) => (Icon::TextLines, "Only whitespace changes found"),
                    _ => (Icon::Equal, "No content changes found"),
                };
                self.pane_message(symbol, title, None, None)
            }
            DiffContent::Text | DiffContent::LargeText => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .children(self.diff_warnings(diff))
                .child(self.diff_table(place, diff.clone(), staging, cx))
                .into_any_element(),
        }
    }

    fn is_changed_rename(&self, source: &DiffSource) -> bool {
        match source {
            DiffSource::Working(file) => matches!(&file.status, espalier_git::FileEntry::Renamed { score, .. } if score.is_some_and(|s| s < 100)),
            DiffSource::Commit { file, .. } | DiffSource::Range { file, .. } | DiffSource::Since { file, .. } => file.added.unwrap_or(0) + file.deleted.unwrap_or(0) > 0,
            DiffSource::Resolution { .. } => false,
        }
    }

    /// Warnings above the lines: characters that reorder them, and line
    /// endings git will convert.
    fn diff_warnings(&self, diff: &FileDiff) -> Option<Div> {
        let t = self.theme;
        let d = &t.definition;
        let mut warnings = Vec::new();
        if diff.has_hidden_bidi_chars {
            warnings.push("This diff contains bidirectional Unicode text that may be interpreted or compiled differently than what appears below. To review, open the file in an editor that reveals hidden Unicode characters.".to_string());
        }
        match &diff.line_endings {
            Some((from, to)) if to == "LF" => {
                warnings.push(format!("This file uses '{from}' line endings, but Git is configured to commit them as '{to}'."));
            }
            Some((from, to)) => warnings.push(format!(
                "This file uses '{from}' line endings, but Git is configured to convert them to '{to}' the next time the file is checked out."
            )),
            None => {}
        }
        (!warnings.is_empty()).then(|| {
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(12.))
                .py(px(8.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .bg(tint(&t, d.modified, WARNING_TINT))
                .border_b_1()
                .border_color(t.col(d.line))
                .children(warnings.into_iter().map(|text| {
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(div().pt(px(2.)).child(icon(Icon::StatusWarning, 12., t.col(d.modified))))
                        .child(sans(div().flex_1().min_w_0(), &t, 12.0, 400).child(text))
                }))
        })
    }

    fn diff_table(&self, place: DiffPlace, diff: Rc<FileDiff>, staging: Option<Staging>, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.diff_pane(place);
        let preferences = self.store.diff;
        let char_width = self.code_width;
        let digits = diff.lines.iter().filter_map(|l| l.old_number.max(l.new_number)).max().unwrap_or(0).to_string().len().max(MIN_DIGITS);
        let number_width = digits as f32 * char_width + NUMBER_PADDING * 2.;
        let is_split = preferences.is_split;
        let (width, _) = pane.size.get();
        let gap = if staging.is_some() { HANDLE_WIDTH } else { 1. };
        let halves = if is_split {
            let first = (width / 2.).floor() - if staging.is_some() { HANDLE_WIDTH / 2. } else { 0. };
            (first, (width - first - gap).max(0.))
        } else {
            (width - if staging.is_some() { HANDLE_WIDTH } else { 0. }, 0.)
        };
        let fixed = number_width * if is_split { 1. } else { 2. } + char_width + TEXT_INSET + TRAILING_INSET;
        let turned = if is_split && staging.is_some() { NUMBER_PADDING } else { 0. };
        let fit = |half: f32, extra: f32| (((half - fixed - extra) / char_width).floor().max(0.) as usize).max(MIN_COLUMNS);
        let wraps = preferences.wraps_lines;
        let key = RowsKey {
            is_split,
            tab: preferences.tab_size.max(1),
            before: if wraps { fit(halves.0, turned) } else { usize::MAX },
            after: if wraps { fit(halves.1, 0.) } else { usize::MAX },
        };
        let rows = {
            let mut laid = pane.rows.borrow_mut();
            match &*laid {
                Some((k, rows)) if *k == key => rows.clone(),
                _ => {
                    let rows = Rc::new(lay_rows(&diff, key));
                    *laid = Some((key, rows.clone()));
                    rows
                }
            }
        };
        let hunks = if staging.is_some() { hunk_ranges(&diff) } else { HashMap::new() };
        let blocks = if staging.is_some() { block_ranges(&diff) } else { HashMap::new() };
        let table = Table { theme: self.theme, diff: diff.clone(), marks: pane.marks.clone(), key, wraps, char_width, number_width, halves, scroll_x: pane.scroll_x, staging };
        let is_wrapped = table.wraps;
        let list = uniform_list(
            match place {
                DiffPlace::Changes => "changes-diff",
                DiffPlace::AllWork => "all-work-diff",
                DiffPlace::History => "commit-diff",
                DiffPlace::Stash => "stash-diff",
                DiffPlace::Resolution => "resolution-diff",
                DiffPlace::PullRequest => "pull-request-diff",
                DiffPlace::Preview => "preview-diff",
            },
            rows.len(),
            cx.processor(move |_, range: Range<usize>, _, cx| {
                range
                    .map(|row| match rows[row] {
                        Row::Hunk(ix) => table.hunk(ix, hunks.get(&ix).map_or(&[], Vec::as_slice), cx),
                        Row::Lines { before, after, part } => table.lines(row, (before, after, part), &blocks, cx),
                        Row::NoNewline { before, after } => table.no_newline((before, after)),
                    })
                    .collect()
            }),
        )
        .track_scroll(&pane.scroll)
        .size_full();
        let size = pane.size.clone();
        let measure = canvas(
            move |bounds, window, _| {
                let now = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                if size.replace(now) != now {
                    // Lines wrap to the new width in the next frame.
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(measure)
            .child(list)
            .when(!is_wrapped, |d| {
                d.on_scroll(cx.listener(move |this, event: &gpui::ScrollEvent, _, cx| {
                    let delta = event.delta.pixel_delta(px(line_height(&this.theme)));
                    let moved = f32::from(if event.modifiers.shift && delta.x == px(0.) { delta.y } else { delta.x });
                    if moved == 0. {
                        return;
                    }
                    let tab = this.store.diff.tab_size.max(1);
                    let longest = diff.lines.iter().filter(|l| l.kind != DiffLineKind::Hunk).map(|l| columns(l.display_text(), tab)).max().unwrap_or(0);
                    let shown = halves.0.min(if is_split { halves.1 } else { halves.0 }) - fixed;
                    let limit = ((longest + 2) as f32 * char_width - shown).max(0.);
                    let pane = this.diff_pane_mut(place);
                    pane.scroll_x = (pane.scroll_x - moved).clamp(0., limit);
                    cx.notify();
                }))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use espalier_git::changes::parse_unified_diff;

    fn key(is_split: bool, columns: usize) -> RowsKey {
        RowsKey { is_split, tab: 4, before: columns, after: columns }
    }

    fn lines(before: Option<usize>, after: Option<usize>, part: usize) -> Row {
        Row::Lines { before, after, part }
    }

    #[test]
    fn unified_rows_follow_the_diff() {
        let diff = parse_unified_diff("@@ -1,3 +1,3 @@ a long header here\n-a\n+A\n b\n\\ No newline at end of file\n");
        assert_eq!(
            lay_rows(&diff, key(false, 10)),
            [
                Row::Hunk(0),
                lines(Some(1), None, 0),
                lines(Some(2), None, 0),
                lines(Some(3), None, 0),
                Row::NoNewline { before: true, after: false },
            ]
        );
    }

    #[test]
    fn split_rows_pair_changed_lines_and_wrap_together() {
        let diff = parse_unified_diff("@@ -1,2 +1,1 @@\n-aaaaaaaaaaaa\n-b\n+A\n");
        assert_eq!(
            lay_rows(&diff, key(true, 10)),
            [Row::Hunk(0), lines(Some(1), Some(3), 0), lines(Some(1), Some(3), 1), lines(Some(2), None, 0)]
        );
    }

    #[test]
    fn only_even_runs_pair() {
        let diff = parse_unified_diff("@@ -1,9 +1,9 @@\n-a\n+A\n b\n-c\n-d\n+C\n");
        assert_eq!(pairs(&diff), [(1, 2)]);
    }
}
