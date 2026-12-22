// The Changes place (Changes/ChangesScreen.swift): on the left the
// Changes column, its header ("3 files changed" with the include-all
// checkbox and "All in the commit"), the changed files with their
// checkboxes, and the composer (the message card and the Commit pillow);
// on the right the selected file's diff, whose changed lines the commit
// includes or leaves out one by one, by block, or by hunk.

use std::collections::HashMap;
use std::rc::Rc;

use espalier_git::{
    commit_files, get_working_directory_diff, AppFileStatusKind, DiffLineKind, ExecOptions, FileDiff, FileToCommit, LineSelection,
    SelectionKind, WorkingDirectoryFile,
};
use espalier_theme::{Color, Dynamic, Theme};
use gpui::{
    canvas, div, point, prelude::*, px, uniform_list, AnyElement, Bounds, Context, Div, Entity, Focusable, PathBuilder, Pixels, Window,
};

use crate::detail::{
    split_path, tint, ADDED_LINE, CHANGED_NUMBER, DELETED_LINE, DIFF_CODE_SIZE, DIFF_LINE_HEIGHT, GUTTER_NUMBER_PADDING,
    GUTTER_NUMBER_SCALE, GUTTER_TEXT_INSET, HEADER_HEIGHT, HEADER_PADDING, HEADER_TILE_SIZE,
};
use crate::icons::{icon, Icon};
use crate::style::{hsla, mono, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::MainWindow;

// MARK: - Metrics

/// The header (ChangesHeader): its padding and the space above the pill.
const HEADER_VERTICAL_PADDING: f32 = 9.0;
const HEADER_PILL_SPACING: f32 = 3.0;
const HEADER_MIN_HEIGHT: f32 = 46.0;
/// Roomy file rows (FileRowMetrics): 38 high, inset 8, padded 8, the
/// checkbox, badge, and name 10 apart.
pub(crate) const ROW_HEIGHT: f32 = 38.0;
pub(crate) const ROW_INSET: f32 = 8.0;
pub(crate) const ROW_PADDING: f32 = 8.0;
const ROW_SPACING: f32 = 10.0;
const LABEL_SPACING: f32 = 6.0;
const COUNTS_SPACING: f32 = 8.0;
const PILL_SPACING: f32 = 4.0;
const PILL_PADDING: f32 = 6.0;
const PILL_HEIGHT: f32 = 18.0;
/// The row's status tile (Metrics.StatusTile).
const ROW_TILE: f32 = 20.0;
/// The key checkbox (Metrics.Checkbox).
const CHECKBOX: f32 = 18.0;
const CHECKBOX_RADIUS: f32 = 6.0;
const CHECKBOX_RIM: f32 = 1.5;
const CHECKBOX_LIP: f32 = 1.5;
const CHECKBOX_MARK: f32 = 2.25;
const CHECKBOX_TITLE_SPACING: f32 = 8.0;
/// The composer (Metrics.Composer, Metrics.NoteCard).
const COMPOSER_PADDING: f32 = 14.0;
const NOTE_CARD_RADIUS: f32 = 18.0;
const NOTE_CARD_PADDING: f32 = 11.0;
const SUMMARY_TOP: f32 = 12.0;
const SUMMARY_BOTTOM: f32 = 2.0;
const DESCRIPTION_PADDING: f32 = 4.0;
const COMPOSER_AVATAR: f32 = 20.0;
const INSET_SMALL: f32 = 8.0;
/// The pillow (Metrics.PillowButtons, Metrics.CommitButton).
const PILLOW_HEIGHT: f32 = 44.0;
const PILLOW_RADIUS: f32 = 15.0;
const PILLOW_PADDING: f32 = 16.0;
const BRANCH_PILL_PADDING: f32 = 9.0;
const BRANCH_PILL_OPACITY: f32 = 0.2;
/// The diff's staging gutter (DiffTableMetrics, DiffColors).
const HANDLE_WIDTH: f32 = 8.0;
const EXCLUDED_TEXT_OPACITY: f32 = 0.4;
const EXCLUDED_ADDED_LINE: (f32, f32) = (0.03, 0.04);
const EXCLUDED_DELETED_LINE: (f32, f32) = (0.025, 0.04);
/// The blue that marks included lines, the same in every palette.
const INCLUDED: Dynamic = Dynamic::fixed(0x3D5BD9, 0x8FA2FF);
const INCLUDED_NUMBER_CELL: (f32, f32) = (0.18, 0.26);

// MARK: - State

/// How much of a file the commit includes.
#[derive(Clone, Debug)]
pub(crate) enum Inclusion {
    All,
    None,
    /// The chosen lines of the diff they were chosen in.
    Lines(Rc<FileDiff>, LineSelection),
}

/// A checkbox's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Check {
    On,
    Off,
    Mixed,
}

pub(crate) struct ChangesState {
    /// Each file's inclusion, by path; a file not here is included whole.
    pub inclusion: HashMap<String, Inclusion>,
    pub selected: Option<String>,
    pub diff: Option<Result<Rc<FileDiff>, String>>,
    pub summary: Entity<TextField>,
    pub description: Entity<TextField>,
    pub committing: bool,
    pub error: Option<String>,
    /// HEAD's SHA while amending it.
    pub amending: Option<String>,
    /// The message set aside when amending started, put back when it stops.
    pub set_aside: Option<(String, String)>,
}

impl ChangesState {
    /// Starts afresh for another repository.
    pub fn reset(&mut self, cx: &mut Context<MainWindow>) {
        self.inclusion.clear();
        self.selected = None;
        self.diff = None;
        self.committing = false;
        self.error = None;
        self.amending = None;
        self.set_aside = None;
        self.summary.update(cx, |f, cx| f.set_text("", cx));
        self.description.update(cx, |f, cx| f.set_text("", cx));
    }

    pub fn new(theme: &Theme, cx: &mut Context<MainWindow>) -> Self {
        let d = &theme.definition;
        let fonts = d.fonts;
        let font = |weight: f32| gpui::Font {
            family: fonts.text_family.into(),
            weight: gpui::FontWeight(weight),
            ..gpui::font(fonts.text_family)
        };
        let selection = theme.col(d.palette.accent.at_alpha(d.text_selection_alpha.0, d.text_selection_alpha.1));
        let summary_look = FieldLook {
            font: font(700.),
            size: px(15.0 * fonts.text_scale),
            line_height: px(22.),
            color: theme.col(d.text),
            placeholder: theme.col(d.text3),
            caret: theme.col(d.palette.accent),
            selection,
        };
        let description_look = FieldLook {
            font: font(400.),
            size: px(13.0 * fonts.text_scale),
            line_height: px(18.),
            color: theme.col(d.text2),
            placeholder: theme.col(d.text3),
            caret: theme.col(d.palette.accent),
            selection,
        };
        let summary = cx.new(|cx| TextField::new(cx, DEFAULT_PLACEHOLDER, false, summary_look));
        let description = cx.new(|cx| TextField::new(cx, "Add more detail (optional)", true, description_look));
        cx.subscribe(&summary, |this, _, event, cx| this.on_field_event(event, true, cx)).detach();
        cx.subscribe(&description, |this, _, event, cx| this.on_field_event(event, false, cx)).detach();
        Self { inclusion: HashMap::new(), selected: None, diff: None, summary, description, committing: false,
            amending: None,
            set_aside: None, error: None }
    }

    pub fn inclusion(&self, path: &str) -> &Inclusion {
        self.inclusion.get(path).unwrap_or(&Inclusion::All)
    }

    pub fn check(&self, path: &str) -> Check {
        match self.inclusion(path) {
            Inclusion::All => Check::On,
            Inclusion::None => Check::Off,
            Inclusion::Lines(..) => Check::Mixed,
        }
    }
}

/// The summary's placeholder when it isn't filled in for one file.
const DEFAULT_PLACEHOLDER: &str = "What did you change?";

/// The summary filled in for a single file (CommitGates.placeholderSummary).
fn placeholder_summary(file: &WorkingDirectoryFile) -> String {
    let name = split_path(&file.path).0;
    match file.status.kind() {
        AppFileStatusKind::New | AppFileStatusKind::Untracked => format!("Create {name}"),
        AppFileStatusKind::Deleted => format!("Delete {name}"),
        _ => format!("Update {name}"),
    }
}

/// "3 files changed", or "No changes".
fn header_title(count: usize) -> String {
    match count {
        0 => "No changes".into(),
        1 => "1 file changed".into(),
        n => format!("{n} files changed"),
    }
}

/// "All in the commit", "2 in the commit", "None in the commit"; for one
/// file, "In the commit" or "Not in the commit".
fn included_label(count: usize, total: usize) -> String {
    if total == 1 {
        return if count == 1 { "In the commit".into() } else { "Not in the commit".into() };
    }
    match count {
        0 => "None in the commit".into(),
        n if n == total => "All in the commit".into(),
        n => format!("{n} in the commit"),
    }
}

// MARK: - Intents

impl MainWindow {
    fn changed_files(&self) -> Vec<WorkingDirectoryFile> {
        self.snapshot.as_ref().map(|s| s.status.files.clone()).unwrap_or_default()
    }

    fn on_field_event(&mut self, event: &FieldEvent, is_summary: bool, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Changed => cx.notify(),
            FieldEvent::Next if is_summary => {
                let handle = self.changes.description.read(cx).focus_handle(cx);
                self.pending_focus = Some(handle);
                cx.notify();
            }
            FieldEvent::Submit => self.commit(cx),
            _ => {}
        }
    }

    /// Selects a changed file and loads its diff.
    pub(crate) fn select_change(&mut self, path: &str, cx: &mut Context<Self>) {
        self.changes.selected = Some(path.to_string());
        self.load_change_diff();
        cx.notify();
    }

    fn load_change_diff(&mut self) {
        let files = self.changed_files();
        let (Some(_), Some(path)) = (&self.runtime, self.changes.selected.clone()) else {
            self.changes.diff = None;
            self.conflicts.text = None;
            return;
        };
        let Some(file) = files.iter().find(|f| f.path == path) else {
            self.changes.diff = None;
            return;
        };
        let file = file.clone();
        self.load_conflict_text(&file);
        let Some(runtime) = &self.runtime else { return };
        self.changes.diff = Some(
            get_working_directory_diff(runtime, &self.path, &file, &ExecOptions::default())
                .map(Rc::new)
                .map_err(|e| e.to_string()),
        );
    }

    /// After a refresh: drops what's no longer changed, keeps chosen lines
    /// whose diff is the same, and loads the selected file's diff again.
    pub(crate) fn reconcile_changes(&mut self) {
        let files = self.changed_files();
        self.changes.inclusion.retain(|path, _| files.iter().any(|f| &f.path == path));
        if self.changes.selected.as_ref().is_none_or(|p| !files.iter().any(|f| &f.path == p)) {
            self.changes.selected = files.first().map(|f| f.path.clone());
        }
        self.load_change_diff();
        // Lines chosen in a diff that changed are chosen again by their
        // text in the new one.
        if let (Some(path), Some(Ok(diff))) = (self.changes.selected.clone(), self.changes.diff.clone()) {
            if let Some(Inclusion::Lines(old, selection)) = self.changes.inclusion.get(&path).cloned() {
                if *old != *diff {
                    let carried = carry(&old, &selection, &diff);
                    self.set_lines(&path, &diff, carried);
                }
            }
        }
    }

    fn toggle_file(&mut self, path: &str, cx: &mut Context<Self>) {
        let next = match self.changes.check(path) {
            Check::On => Inclusion::None,
            Check::Off | Check::Mixed => Inclusion::All,
        };
        self.changes.inclusion.insert(path.to_string(), next);
        cx.notify();
    }

    fn toggle_all(&mut self, cx: &mut Context<Self>) {
        let files = self.changed_files();
        let all_on = files.iter().all(|f| self.changes.check(&f.path) == Check::On);
        for f in files {
            self.changes.inclusion.insert(f.path, if all_on { Inclusion::None } else { Inclusion::All });
        }
        cx.notify();
    }

    /// The selected file's line selection in `diff`.
    fn selection_in(&self, path: &str, diff: &Rc<FileDiff>) -> LineSelection {
        match self.changes.inclusion(path) {
            Inclusion::All => LineSelection::all(),
            Inclusion::None => LineSelection::none(),
            Inclusion::Lines(old, selection) if old == diff => selection.clone(),
            Inclusion::Lines(old, selection) => carry(old, selection, diff),
        }
    }

    fn set_lines(&mut self, path: &str, diff: &Rc<FileDiff>, selection: LineSelection) {
        let inclusion = match selection.kind(diff) {
            SelectionKind::All => Inclusion::All,
            SelectionKind::None => Inclusion::None,
            SelectionKind::Partial => Inclusion::Lines(diff.clone(), selection),
        };
        self.changes.inclusion.insert(path.to_string(), inclusion);
    }

    /// Includes or leaves out `lines` of the selected file: all of them if
    /// any is left out, else none.
    fn toggle_lines(&mut self, lines: Vec<usize>, cx: &mut Context<Self>) {
        let (Some(path), Some(Ok(diff))) = (self.changes.selected.clone(), self.changes.diff.clone()) else { return };
        if self.changes.committing {
            return;
        }
        let mut selection = self.selection_in(&path, &diff);
        let include = lines.iter().any(|i| !selection.is_selected(*i));
        for line in lines {
            selection.set(line, include);
        }
        self.set_lines(&path, &diff, selection);
        cx.notify();
    }

    /// The files the commit includes and the summary it would take when
    /// none is typed.
    fn composer_facts(&self, cx: &Context<Self>) -> (Vec<WorkingDirectoryFile>, Option<String>, String) {
        let included: Vec<WorkingDirectoryFile> =
            self.changed_files().into_iter().filter(|f| self.changes.check(&f.path) != Check::Off).collect();
        let placeholder = (included.len() == 1).then(|| placeholder_summary(&included[0]));
        let summary = self.changes.summary.read(cx).text().trim().to_string();
        (included, placeholder, summary)
    }

    /// Commits the included files and lines with the composer's message.
    pub(crate) fn commit(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.as_ref().is_ok_and(|s| s.in_progress.is_some()) {
            self.continue_operation(cx);
            return;
        }
        if let Some(path) = self.unresolved_file() {
            self.changes.error = Some(format!("Resolve the conflicts in {path} first."));
            cx.notify();
            return;
        }
        let (included, placeholder, summary) = self.composer_facts(cx);
        let summary = if summary.is_empty() { placeholder.unwrap_or_default() } else { summary };
        let amend = self.changes.amending.is_some();
        if (included.is_empty() && !amend) || summary.is_empty() || self.changes.committing {
            return;
        }
        let Some(runtime) = self.runtime.clone() else { return };
        let description = self.changes.description.read(cx).text().trim_end().to_string();
        let message = if description.trim().is_empty() { summary } else { format!("{summary}\n\n{description}") };
        let files: Vec<FileToCommit> = included
            .into_iter()
            .map(|file| {
                let lines = match self.changes.inclusion(&file.path) {
                    Inclusion::Lines(diff, selection) => Some(((**diff).clone(), selection.clone())),
                    _ => None,
                };
                FileToCommit { file, lines }
            })
            .collect();
        let path = self.path.clone();
        if amend {
            self.begin_rewrite();
        }
        self.changes.committing = true;
        self.changes.error = None;
        for field in [&self.changes.summary, &self.changes.description] {
            field.update(cx, |f, cx| f.set_read_only(true, cx));
        }
        cx.notify();
        let task = cx.background_executor().spawn(async move { commit_files(&runtime, &path, &message, &files, amend, &ExecOptions::default()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.changes.committing = false;
                for field in [&this.changes.summary, &this.changes.description] {
                    field.update(cx, |f, cx| f.set_read_only(false, cx));
                }
                match result {
                    Ok(_) => {
                        this.changes.inclusion.clear();
                        this.changes.amending = None;
                        this.changes.set_aside = None;
                        for field in [&this.changes.summary, &this.changes.description] {
                            field.update(cx, |f, cx| f.set_text("", cx));
                        }
                        this.reload();
                        this.finish_rewrite();
                    }
                    Err(error) => {
                        this.rewrite = None;
                        this.changes.error = Some(error.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// A selection carried to a new diff of the same file: a changed line is
/// chosen if the line with its kind and text, at the same occurrence, was.
/// Lines new to the diff take the old selection's default.
fn carry(old: &FileDiff, selection: &LineSelection, new: &FileDiff) -> LineSelection {
    let key = |diff: &FileDiff| -> Vec<Option<(DiffLineKind, String, usize)>> {
        let mut seen: HashMap<(DiffLineKind, String), usize> = HashMap::new();
        diff.lines
            .iter()
            .map(|l| {
                l.is_change().then(|| {
                    let n = seen.entry((l.kind, l.text.clone())).or_insert(0);
                    *n += 1;
                    (l.kind, l.text.clone(), *n)
                })
            })
            .collect()
    };
    let old_keys = key(old);
    let chosen: HashMap<(DiffLineKind, String, usize), bool> =
        old_keys.into_iter().enumerate().filter_map(|(i, k)| k.map(|k| (k, selection.is_selected(i)))).collect();
    let default = chosen.values().filter(|v| **v).count() * 2 >= chosen.len().max(1);
    let mut carried = if default { LineSelection::all() } else { LineSelection::none() };
    for (i, k) in key(new).into_iter().enumerate() {
        if let Some(k) = k {
            carried.set(i, chosen.get(&k).copied().unwrap_or(default));
        }
    }
    carried
}

// MARK: - Drawing

impl MainWindow {
    pub(crate) fn changes_place(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .gap(px(crate::views::CARD_GAP))
            .pl(px(crate::views::AFTER_SIDEBAR))
            .pr(px(crate::views::WINDOW_EDGE))
            .pb(px(crate::views::WINDOW_EDGE))
            .child(self.changes_column(window, cx))
            .child(self.changes_diff_card(cx))
    }

    fn changes_column(&self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let files = self.changed_files();
        let included = files.iter().filter(|f| self.changes.check(&f.path) != Check::Off).count();
        let all = if files.is_empty() {
            Check::Off
        } else if files.iter().all(|f| self.changes.check(&f.path) == Check::On) {
            Check::On
        } else if included == 0 {
            Check::Off
        } else {
            Check::Mixed
        };

        // The header: the include-all checkbox and the title, the filter
        // at the end, and under them what's in the commit.
        let mut header = div()
            .min_h(px(HEADER_MIN_HEIGHT))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(HEADER_PILL_SPACING))
            .pl(px(ROW_INSET + ROW_PADDING))
            .pr(px(INSET_SMALL))
            .py(px(HEADER_VERTICAL_PADDING));
        let title_row = div()
            .flex()
            .items_center()
            .gap(px(CHECKBOX_TITLE_SPACING))
            .child(
                checkbox(&t, all, !files.is_empty() && !self.changes.committing)
                    .id("include-all")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_all(cx))),
            )
            .child(sans(div().flex_1().min_w_0().truncate(), &t, 15.0, 700).child(header_title(files.len())))
            .child(div().p(px(4.)).child(icon(Icon::Filter, 15., t.col(t.definition.text2))));
        header = header.child(title_row);
        if !files.is_empty() {
            let color = if included > 0 { t.definition.palette.accent } else { t.definition.text3 };
            header = header.child(div().pl(px(CHECKBOX + CHECKBOX_TITLE_SPACING)).flex().child(tinted_pill(&t, &included_label(included, files.len()), color)));
        }

        let rows = files.len();
        let list = uniform_list(
            "changes-files",
            rows,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let files = this.changed_files();
                range.filter_map(|ix| files.get(ix).map(|f| this.file_row(f, cx))).collect()
            }),
        )
        .flex_1();

        div()
            .w(px(crate::views::changes_column_width()))
            .flex_shrink_0()
            .h_full()
            .child(
                self.card()
                    .size_full()
                    .children(self.operation_panel(cx))
                    .child(header)
                    .child(if files.is_empty() { self.no_changes().into_any_element() } else { list.into_any_element() })
                    .children(self.stashed_changes_row(cx))
                    .child(match self.operation_slot(cx) {
                        Some(slot) => slot,
                        None => self.composer(cx).into_any_element(),
                    }),
            )
    }

    fn no_changes(&self) -> Div {
        let t = self.theme;
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .child(sans(div(), &t, 15.0, 700).child("No Local Changes"))
            .child(sans(div(), &t, 12.0, 400).text_color(t.col(t.definition.text2)).child("There are no uncommitted changes."))
    }

    /// A changed file's row: its checkbox, status tile, name and folder,
    /// and its line counts as pills; the butter highlight when selected.
    fn file_row(&self, file: &WorkingDirectoryFile, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let selected = self.changes.selected.as_deref() == Some(file.path.as_str());
        let (name, dir) = split_path(&file.path);
        let check = self.changes.check(&file.path);
        let toggle_path = file.path.clone();
        let select_path = file.path.clone();
        let mut row = div()
            .id(gpui::ElementId::Name(format!("change-{}", file.path).into()))
            .h(px(ROW_HEIGHT))
            .w_full()
            .px(px(ROW_PADDING))
            .flex()
            .items_center()
            .rounded(px(t.definition.radii.row))
            .child(
                checkbox(&t, check, !self.changes.committing)
                    .id(gpui::ElementId::Name(format!("check-{}", file.path).into()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_file(&toggle_path, cx);
                    })),
            )
            .child(div().w(px(ROW_SPACING)))
            .child(self.status_tile(file.status.kind(), ROW_TILE))
            .child(div().w(px(ROW_SPACING)))
            .child(sans(div().flex_shrink_0().max_w(px(220.)).truncate(), &t, 13.0, 600).child(name.to_string()));
        if let Some(old) = &file.old_path {
            row = row.child(
                sans(div().ml(px(LABEL_SPACING)).min_w_0().truncate(), &t, 12.0, 400)
                    .text_color(t.col(t.definition.text3))
                    .child(format!("← {}", split_path(old).0)),
            );
        }
        if !dir.is_empty() {
            row = row.child(
                sans(div().ml(px(LABEL_SPACING)).min_w_0().truncate(), &t, 12.0, 400)
                    .text_color(t.col(t.definition.text3))
                    .child(dir.to_string()),
            );
        }
        row = row.child(div().flex_1().min_w(px(COUNTS_SPACING)));
        let conflict = self.file_conflict(file);
        if let Some(conflict) = &conflict {
            row = row.child(self.conflict_status(conflict));
        } else if let Some((added, deleted)) = self.snapshot.as_ref().ok().and_then(|s| s.line_counts.get(&file.path)).copied() {
            row = row.child(self.row_count_pills(added, deleted));
        }
        let conflict_entries = conflict.is_some().then(|| self.conflict_menu(file));
        row = if selected {
            row.bg(t.col(t.definition.selection))
        } else {
            row.hover(|s| s.bg(t.col(t.definition.hover)))
        };
        let menu_path = file.path.clone();
        let row = row.on_click(cx.listener(move |this, _, _, cx| this.select_change(&select_path, cx))).on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                use crate::menu::{MenuAction, MenuEntry};
                let full = this.path.join(menu_path.replace('/', "\\"));
                if let Some(entries) = conflict_entries.clone() {
                    this.open_menu(event.position, entries, cx);
                    return;
                }
                let entries = vec![
                    MenuEntry::item("Discard Changes…", MenuAction::DiscardFiles(vec![menu_path.clone()])),
                    MenuEntry::item("Discard All Changes…", MenuAction::DiscardAll),
                    MenuEntry::Separator,
                    MenuEntry::item("Copy File Path", MenuAction::Copy(full.display().to_string())),
                    MenuEntry::item("Copy Relative File Path", MenuAction::Copy(menu_path.replace('/', "\\"))),
                    MenuEntry::Separator,
                    MenuEntry::item("Show in Explorer", MenuAction::ShowInExplorer(full)),
                ];
                this.open_menu(event.position, entries, cx);
            }),
        );
        div().w_full().px(px(ROW_INSET)).child(row).into_any_element()
    }

    /// The row's "+12" and "−4" pills, removed lines last.
    pub(crate) fn row_count_pills(&self, added: u32, deleted: u32) -> Div {
        let t = self.theme;
        let pill = |text: String, color: Dynamic| {
            mono(div(), &t, 11.0, 600)
                .h(px(PILL_HEIGHT))
                .px(px(PILL_PADDING))
                .flex()
                .items_center()
                .rounded_full()
                .bg(tint(&t, color, (0.14, 0.2)))
                .text_color(t.col(color))
                .child(text)
        };
        let mut pills = div().flex_shrink_0().flex().gap(px(PILL_SPACING));
        if added > 0 {
            pills = pills.child(pill(format!("+{added}"), t.definition.add));
        }
        if deleted > 0 {
            pills = pills.child(pill(format!("−{deleted}"), t.definition.delete));
        }
        pills
    }

    /// The composer: the note card (summary, description, and the author)
    /// and the Commit pillow under it, with an error under that.
    fn composer(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let (included, placeholder, summary) = self.composer_facts(cx);
        self.changes
            .summary
            .update(cx, |f, cx| f.set_placeholder(placeholder.clone().unwrap_or_else(|| DEFAULT_PLACEHOLDER.into()), cx));
        let (author_name, author_email) = self
            .snapshot
            .as_ref()
            .ok()
            .and_then(|s| s.author.clone())
            .unwrap_or_default();
        let card = div()
            .rounded(px(NOTE_CARD_RADIUS))
            .bg(t.col(t.definition.background))
            .border_1()
            .border_color(t.col(t.definition.raised_ring))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(INSET_SMALL))
                    .px(px(NOTE_CARD_PADDING))
                    .pt(px(SUMMARY_TOP))
                    .pb(px(SUMMARY_BOTTOM))
                    .child(div().flex_1().min_w_0().child(self.changes.summary.clone()))
                    .child(self.avatar(&author_name, &author_email, COMPOSER_AVATAR)),
            )
            .child(div().px(px(NOTE_CARD_PADDING)).py(px(DESCRIPTION_PADDING)).pb(px(NOTE_CARD_PADDING)).child(self.changes.description.clone()));

        let branch = self.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone());
        let amending = self.changes.amending.is_some();
        let merging = self.snapshot.as_ref().is_ok_and(|s| matches!(s.in_progress, Some(espalier_git::InProgress::Merge { .. })));
        let enabled = if merging {
            self.unresolved_file().is_none() && !summary.is_empty() && self.busy.is_none()
        } else {
            (!included.is_empty() || amending) && (!summary.is_empty() || placeholder.is_some()) && !self.changes.committing
        };
        let lead = if merging {
            if self.busy.as_deref() == Some("Committing merge") { "Committing Merge".to_string() } else { "Commit Merge".to_string() }
        } else if amending {
            if self.changes.committing { "Amending Last Commit".to_string() } else { "Amend Last Commit".to_string() }
        } else if self.changes.committing {
            "Committing".to_string()
        } else if included.is_empty() {
            "Commit".to_string()
        } else {
            format!("Commit {} {}", included.len(), if included.len() == 1 { "File" } else { "Files" })
        };
        let mut column = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(INSET_SMALL))
            .px(px(COMPOSER_PADDING))
            .pb(px(COMPOSER_PADDING))
            .pt(px(4.))
            .when(!merging, |c| c.children(self.last_commit_row(cx)).children(self.amend_banner(cx)))
            .child(card)
            .child(
                self.pillow(lead, if amending || merging { None } else { branch }, self.changes.committing, enabled)
                    .id("commit")
                    .on_click(cx.listener(|this, _, _, cx| this.commit(cx)))
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                            let can_amend = this.snapshot.as_ref().is_ok_and(|s| s.status.current_tip.is_some());
                            let label = if this.changes.amending.is_some() { "Stop Amending" } else { "Amend Last Commit" };
                            let item = if can_amend {
                                crate::menu::MenuEntry::item(label, crate::menu::MenuAction::ToggleAmend)
                            } else {
                                crate::menu::MenuEntry::disabled(label, crate::menu::MenuAction::ToggleAmend)
                            };
                            this.open_menu(event.position, vec![item], cx);
                        }),
                    ),
            );
        if let Some(error) = &self.changes.error {
            column = column.child(sans(div(), &t, 12.0, 500).text_color(t.col(t.definition.delete)).child(error.clone()));
        }
        column
    }

    /// The Commit pillow: 44 high in the prominent fill on a lip a shade
    /// deeper, "Commit 3 Files to" and the branch's pill, and the shortcut.
    pub(crate) fn pillow(&self, lead: String, branch: Option<String>, working: bool, enabled: bool) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let fill = t.c(d.palette.prominent);
        let lip = fill.blended(if t.appearance == espalier_theme::Appearance::Dark { 0.45 } else { 0.3 }, Color::hex(0x000000));
        let text = t.col(d.palette.prominent_text);
        let mut label = div().min_w_0().flex().items_center().gap(px(6.)).child(div().flex_shrink_0().child(lead.clone() + if working { "…" } else { "" }));
        if let (Some(branch), false) = (branch, working) {
            label = label.child(div().flex_shrink_0().child("to")).child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(BRANCH_PILL_PADDING))
                    .py(px(3.))
                    .rounded_full()
                    .bg(text.opacity(BRANCH_PILL_OPACITY))
                    .child(icon(Icon::Branch, 11., text))
                    .child(div().min_w_0().truncate().child(branch)),
            );
        }
        let shortcut = || sans(div().flex_shrink_0(), &t, 10.0, 500).text_color(text.opacity(0.7));
        let face = div()
            .h(px(PILLOW_HEIGHT))
            .px(px(PILLOW_PADDING))
            .rounded(px(PILLOW_RADIUS))
            .bg(hsla(fill))
            .flex()
            .items_center()
            .gap(px(INSET_SMALL))
            .text_color(text)
            .child(div().flex_1().min_w_0().overflow_hidden().flex().justify_center().child(label))
            .child(shortcut().child("Ctrl+↩"));
        let face = sans(face, &t, 13.0, d.prominent_button_weight);
        let lip_height = d.control_lip * 1.5;
        let pillow = div()
            .pb(px(lip_height))
            .rounded(px(PILLOW_RADIUS))
            .bg(hsla(lip))
            .child(face);
        if enabled || working {
            pillow.cursor_pointer()
        } else {
            pillow.opacity(0.45)
        }
    }

    // MARK: The diff

    fn changes_diff_card(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let card = self.card().flex_1().min_w_0();
        let files = self.changed_files();
        let Some(file) = self.changes.selected.as_ref().and_then(|p| files.iter().find(|f| &f.path == p)) else {
            return card;
        };
        let (name, dir) = split_path(&file.path);
        let counts = self.snapshot.as_ref().ok().and_then(|s| s.line_counts.get(&file.path)).copied().unwrap_or((0, 0));
        let header = div()
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(HEADER_PADDING))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(self.status_tile(file.status.kind(), HEADER_TILE_SIZE))
            .child(sans(div().flex_shrink_0(), &t, 15.0, 700).child(name.to_string()))
            .child(sans(div().min_w_0().truncate(), &t, 13.0, 400).text_color(t.col(t.definition.text3)).child(dir.to_string()))
            .child(div().flex_1())
            .child(match self.resolve_capsule(file, cx) {
                Some(capsule) => capsule,
                None => self.count_pills(counts.0, counts.1).into_any_element(),
            })
            .child(icon(Icon::OpenExternally, 15., t.col(t.definition.text2)))
            .child(icon(Icon::More, 15., t.col(t.definition.text2)));
        let path = file.path.clone();
        let blocks = self.conflict_blocks(&path, cx);
        let body: AnyElement = match &self.changes.diff {
            _ if blocks.is_some() => blocks.unwrap(),
            Some(Ok(diff)) if diff.is_binary => {
                div().flex_1().flex().items_center().justify_center().text_color(t.col(t.definition.text2)).child("Binary File").into_any_element()
            }
            Some(Ok(diff)) => self.staging_diff(&file.path, diff.clone(), cx).into_any_element(),
            Some(Err(e)) => div().p(px(HEADER_PADDING)).text_color(t.col(t.definition.text2)).child(e.clone()).into_any_element(),
            None => div().into_any_element(),
        };
        card.child(header).child(body)
    }

    /// The diff with its staging gutter: the handle down the left edge
    /// (the blue beside included lines, `line2` beside those left out),
    /// included lines' numbers on a blue band, left-out lines faded, and
    /// each hunk's checkbox before its "@@" line.
    fn staging_diff(&self, path: &str, diff: Rc<FileDiff>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let (strength_l, strength_d) = t.definition.diff_line_strength;
        let added_band = tint(&t, t.definition.add, (ADDED_LINE.0 * strength_l, ADDED_LINE.1 * strength_d));
        let deleted_band = tint(&t, t.definition.delete, (DELETED_LINE.0 * strength_l, DELETED_LINE.1 * strength_d));
        let excluded_added = tint(&t, t.definition.add, (EXCLUDED_ADDED_LINE.0 * strength_l, EXCLUDED_ADDED_LINE.1 * strength_d));
        let excluded_deleted = tint(&t, t.definition.delete, (EXCLUDED_DELETED_LINE.0 * strength_l, EXCLUDED_DELETED_LINE.1 * strength_d));
        let added_number = tint(&t, t.definition.add, (CHANGED_NUMBER, CHANGED_NUMBER));
        let deleted_number = tint(&t, t.definition.delete, (CHANGED_NUMBER, CHANGED_NUMBER));
        let included_handle = t.col(INCLUDED);
        let excluded_handle = t.col(t.definition.line2);
        let number_cell = {
            let cell = t.c(INCLUDED.at_alpha(INCLUDED_NUMBER_CELL.0, INCLUDED_NUMBER_CELL.1));
            hsla(cell.over(t.c(t.definition.background)))
        };
        let digits = diff.lines.iter().filter_map(|l| l.old_number.max(l.new_number)).max().unwrap_or(0).to_string().len().max(2) as f32;
        let number_width = digits * DIFF_CODE_SIZE * GUTTER_NUMBER_SCALE * 0.62 + GUTTER_NUMBER_PADDING * 2.0;
        let selection = self.selection_in(path, &diff);
        let hunks = hunk_ranges(&diff);
        let blocks = block_ranges(&diff);
        let interactive = !self.changes.committing;
        let menu_path = path.to_string();

        uniform_list(
            "staging-diff",
            diff.lines.len(),
            cx.processor(move |_this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|ix| {
                        let line = &diff.lines[ix];
                        if line.kind == DiffLineKind::Hunk {
                            // The hunk's checkbox, then git's header line.
                            let changes: Vec<usize> = hunks.get(&ix).cloned().unwrap_or_default();
                            let on = changes.iter().filter(|i| selection.is_selected(**i)).count();
                            let state = if on == 0 { Check::Off } else if on == changes.len() { Check::On } else { Check::Mixed };
                            let row = mono(div(), &t, DIFF_CODE_SIZE, 400)
                                .id(("hunk", ix))
                                .h(px(DIFF_LINE_HEIGHT))
                                .w_full()
                                .flex()
                                .items_center()
                                .bg(t.col(t.definition.hunk))
                                .text_color(t.col(t.definition.text2))
                                .whitespace_nowrap()
                                .child(div().w(px(HANDLE_WIDTH + number_width * 2.0 + GUTTER_TEXT_INSET)).flex_shrink_0())
                                .child(checkbox_sized(&t, state, interactive, 14.))
                                .child(div().w(px(GUTTER_TEXT_INSET * 2.)))
                                .child(line.display_text().to_string());
                            return row
                                .on_click(cx.listener(move |this, _, _, cx| this.toggle_lines(changes.clone(), cx)))
                                .into_any_element();
                        }
                        let included = line.is_change() && selection.is_selected(ix);
                        let (band, number_color, marker) = match line.kind {
                            DiffLineKind::Add => (Some(if included { added_band } else { excluded_added }), added_number, "+"),
                            DiffLineKind::Delete => (Some(if included { deleted_band } else { excluded_deleted }), deleted_number, "−"),
                            _ => (None, t.col(t.definition.text3), ""),
                        };
                        let number = |n: Option<u32>| {
                            mono(div(), &t, DIFF_CODE_SIZE * GUTTER_NUMBER_SCALE, 400)
                                .w(px(number_width))
                                .h_full()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_end()
                                .px(px(GUTTER_NUMBER_PADDING))
                                .text_color(number_color)
                                .children(n.map(|n| n.to_string()))
                        };
                        // The handle, and the numbers on their band.
                        let handle = div()
                            .id(("handle", ix))
                            .w(px(HANDLE_WIDTH))
                            .h_full()
                            .flex_shrink_0()
                            .when(line.is_change(), |h| h.bg(if included { included_handle } else { excluded_handle }).cursor_pointer());
                        let mut numbers = div()
                            .id(("numbers", ix))
                            .h_full()
                            .flex()
                            .flex_shrink_0()
                            .child(number(line.old_number))
                            .child(number(line.new_number));
                        if line.is_change() && interactive {
                            numbers = numbers.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.toggle_lines(vec![ix], cx)));
                        }
                        let numbers = if included { numbers.bg(number_cell) } else { numbers };
                        let handle = if line.is_change() && interactive {
                            let block: Vec<usize> = blocks.get(&ix).cloned().unwrap_or_else(|| vec![ix]);
                            handle.on_click(cx.listener(move |this, _, _, cx| this.toggle_lines(block.clone(), cx)))
                        } else {
                            handle
                        };
                        let text = div()
                            .pl(px(GUTTER_TEXT_INSET))
                            .child(line.display_text().replace('\t', "    "))
                            .when(line.is_change() && !included, |d| d.opacity(EXCLUDED_TEXT_OPACITY));
                        let mut row = mono(div(), &t, DIFF_CODE_SIZE, 400)
                            .h(px(DIFF_LINE_HEIGHT))
                            .w_full()
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .child(handle)
                            .child(numbers)
                            .child(div().w(px(12.)).flex_shrink_0().text_color(number_color).child(marker))
                            .child(text);
                        if let Some(band) = band {
                            row = row.bg(band);
                        }
                        if line.is_change() && interactive {
                            let block: Vec<usize> = blocks.get(&ix).cloned().unwrap_or_else(|| vec![ix]);
                            let menu_path = menu_path.clone();
                            row = row.on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                    use crate::menu::{MenuAction, MenuEntry};
                                    let mut entries = vec![MenuEntry::item("Discard Line…", MenuAction::DiscardLines { path: menu_path.clone(), lines: vec![ix] })];
                                    if block.len() > 1 {
                                        entries.push(MenuEntry::item(
                                            format!("Discard {} Lines…", block.len()),
                                            MenuAction::DiscardLines { path: menu_path.clone(), lines: block.clone() },
                                        ));
                                    }
                                    this.open_menu(event.position, entries, cx);
                                }),
                            );
                        }
                        row.into_any_element()
                    })
                    .collect()
            }),
        )
        .flex_1()
    }
}

/// Each hunk's changed lines, by its header's index.
fn hunk_ranges(diff: &FileDiff) -> HashMap<usize, Vec<usize>> {
    let mut hunks = HashMap::new();
    let mut current = None;
    for (i, line) in diff.lines.iter().enumerate() {
        if line.kind == DiffLineKind::Hunk {
            current = Some(i);
            hunks.insert(i, Vec::new());
        } else if line.is_change() {
            if let Some(h) = current {
                hunks.get_mut(&h).map(|v: &mut Vec<usize>| v.push(i));
            }
        }
    }
    hunks
}

/// Each changed line's block: the run of changed lines it's in.
fn block_ranges(diff: &FileDiff) -> HashMap<usize, Vec<usize>> {
    let mut blocks = HashMap::new();
    let mut run: Vec<usize> = Vec::new();
    let flush = |run: &mut Vec<usize>, blocks: &mut HashMap<usize, Vec<usize>>| {
        for i in run.iter() {
            blocks.insert(*i, run.clone());
        }
        run.clear();
    };
    for (i, line) in diff.lines.iter().enumerate() {
        if line.is_change() {
            run.push(i);
        } else {
            flush(&mut run, &mut blocks);
        }
    }
    flush(&mut run, &mut blocks);
    blocks
}

// MARK: - Controls

/// The key checkbox: an empty box a rim of `line2` around the background
/// with a lip along the bottom; checked or mixed, the accent face on a lip
/// a shade deeper, with the check or the dash in the marks' color.
pub(crate) fn checkbox(t: &Theme, state: Check, enabled: bool) -> Div {
    checkbox_sized(t, state, enabled, CHECKBOX)
}

fn checkbox_sized(t: &Theme, state: Check, enabled: bool, side: f32) -> Div {
    let d = t.definition;
    let scale = side / CHECKBOX;
    let accent = t.c(d.palette.accent);
    let lip = accent.blended(if t.appearance == espalier_theme::Appearance::Dark { 0.45 } else { 0.3 }, Color::hex(0x000000));
    let (rim, face) = match state {
        Check::Off => (t.col(d.line2), t.col(d.background)),
        _ => (hsla(lip), hsla(accent)),
    };
    let marks = t.col(d.palette.marks);
    let radius = CHECKBOX_RADIUS * scale;
    let paint = move |bounds: Bounds<Pixels>, window: &mut Window| {
        let o = bounds.origin;
        let s = |v: f32| px(v * scale);
        window.paint_quad(gpui::fill(bounds, rim).corner_radii(px(radius)));
        let (inset, lip_h) = match state {
            Check::Off => (CHECKBOX_RIM, CHECKBOX_LIP),
            _ => (0.0, CHECKBOX_LIP),
        };
        let face_bounds = Bounds::new(
            point(o.x + s(inset), o.y + s(inset)),
            gpui::size(px(side) - s(inset * 2.), px(side) - s(inset * 2. + lip_h)),
        );
        let face_radius = if state == Check::Off { (radius - CHECKBOX_RIM * scale).max(1.) } else { radius };
        window.paint_quad(gpui::fill(face_bounds, face).corner_radii(px(face_radius)));
        let points: &[(f32, f32)] = match state {
            Check::On => &[(0.29, 0.52), (0.44, 0.67), (0.72, 0.35)],
            Check::Mixed => &[(0.3, 0.5), (0.7, 0.5)],
            Check::Off => &[],
        };
        if points.is_empty() {
            return;
        }
        let f = face_bounds;
        let at = |(x, y): (f32, f32)| point(f.origin.x + f.size.width * x, f.origin.y + f.size.height * y);
        let mut builder = PathBuilder::stroke(px(CHECKBOX_MARK * scale)).with_style(gpui::PathStyle::Stroke(gpui::StrokeOptions {
            line_width: CHECKBOX_MARK * scale,
            line_cap: gpui::LineCap::Round,
            line_join: gpui::LineJoin::Round,
            ..Default::default()
        }));
        builder.move_to(at(points[0]));
        for p in &points[1..] {
            builder.line_to(at(*p));
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, marks);
        }
    };
    let el = div()
        .size(px(side))
        .flex_shrink_0()
        .child(canvas(|_, _, _| {}, move |bounds, _, window, _| paint(bounds, window)).size_full());
    if enabled {
        el.cursor_pointer()
    } else {
        el.opacity(0.45)
    }
}

/// A tinted pill (TintedPill): the color at 16% (26% in dark) with its
/// text mixed toward the ink.
pub(crate) fn tinted_pill(t: &Theme, text: &str, color: Dynamic) -> Div {
    let fill = t.col(color.at_alpha(0.16, 0.26));
    let ink = match t.appearance {
        espalier_theme::Appearance::Light => t.c(color).blended(0.3, t.c(t.definition.text)),
        espalier_theme::Appearance::Dark => t.c(color).blended(0.3, Color::hex(0xFFFFFF)),
    };
    sans(div(), t, 11.0, 600)
        .px(px(8.))
        .py(px(2.))
        .rounded_full()
        .bg(fill)
        .text_color(hsla(ink))
        .child(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use espalier_git::changes::parse_unified_diff;

    #[test]
    fn carried_lines_keep_their_choice_by_text() {
        let old = parse_unified_diff("@@ -1,2 +1,2 @@\n-a\n+A\n-b\n+B\n");
        let mut selection = LineSelection::all();
        selection.set(3, false); // "-b"
        selection.set(4, false); // "+B"
        // The file gains a line above: the indexes move, the texts don't.
        let new = parse_unified_diff("@@ -1,2 +1,3 @@\n+new\n-a\n+A\n-b\n+B\n");
        let carried = carry(&old, &selection, &new);
        let chosen: Vec<&str> = new.lines.iter().enumerate().filter(|(i, l)| l.is_change() && carried.is_selected(*i)).map(|(_, l)| l.text.as_str()).collect();
        assert_eq!(chosen, ["new", "a", "A"]);
    }

    #[test]
    fn blocks_are_runs_of_changed_lines() {
        let diff = parse_unified_diff("@@ -1,4 +1,4 @@\n-a\n+A\n b\n-c\n");
        let blocks = block_ranges(&diff);
        assert_eq!(blocks[&1], vec![1, 2]);
        assert_eq!(blocks[&4], vec![4]);
        assert_eq!(hunk_ranges(&diff)[&0], vec![1, 2, 4]);
    }
}
