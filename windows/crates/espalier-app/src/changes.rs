// The Changes place (Changes/ChangesScreen.swift): on the left the
// Changes column, its header ("3 files changed" with the include-all
// checkbox and "All in the commit"), the changed files with their
// checkboxes, and the composer (the message card and the Commit pillow);
// on the right the selected file's diff, whose changed lines the commit
// includes or leaves out one by one, by block, or by hunk.

use crate::motion::Washed;
use std::collections::HashMap;
use std::rc::Rc;

use crate::selecting::Rows;

use espalier_git::{
    commit_files, oversized_files, CommitOptions, AppFileStatusKind, DiffLineKind, DiffSource, ExecOptions, FileDiff, FileToCommit, LineSelection,
    SelectionKind, WorkingDirectoryFile,
};
use espalier_theme::{Color, Dynamic, Theme};
use gpui::{
    canvas, div, point, prelude::*, px, uniform_list, AnyElement, Bounds, Context, Div, Entity, Focusable, PathBuilder, Pixels, Window,
};

use crate::detail::{
    split_path, tint,
};
use crate::diff_view::{DiffPlace, Staging};
use crate::icons::{icon, Icon};
use crate::style::{hsla, mono, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::MainWindow;

// MARK: - Metrics

/// The header (ChangesHeader): its padding and the space above the pill.
const HEADER_VERTICAL_PADDING: f32 = 9.0;
const HEADER_PILL_SPACING: f32 = 3.0;
/// Roomy file rows (FileRowMetrics): 38 high, inset 8, padded 8, the
/// checkbox, badge, and name 10 apart.
pub(crate) const ROW_PADDING: f32 = 8.0;
const LABEL_SPACING: f32 = 6.0;
const COUNTS_SPACING: f32 = 8.0;
const PILL_SPACING: f32 = 4.0;
const PILL_PADDING: f32 = 6.0;
const PILL_HEIGHT: f32 = 18.0;
/// The row's status tile (Metrics.StatusTile).
pub(crate) const ROW_TILE: f32 = 20.0;
/// The key checkbox (Metrics.Checkbox).
const CHECKBOX: f32 = 18.0;
/// Frost's flat checkbox, and its mark's width.
const FLAT_CHECKBOX: f32 = 15.0;
const FLAT_MARK: f32 = 1.75;
const CHECKBOX_RADIUS: f32 = 6.0;
const CHECKBOX_RIM: f32 = 1.5;
const CHECKBOX_LIP: f32 = 1.5;
const CHECKBOX_MARK: f32 = 2.25;
const CHECKBOX_TITLE_SPACING: f32 = 8.0;
/// The composer (Metrics.Composer, Metrics.NoteCard).
const COMPOSER_PADDING: f32 = 14.0;
const NOTE_CARD_RADIUS: f32 = 18.0;
pub(crate) const NOTE_CARD_PADDING: f32 = 11.0;
const SUMMARY_TOP: f32 = 12.0;
const SUMMARY_BOTTOM: f32 = 2.0;
const DESCRIPTION_PADDING: f32 = 4.0;
const FOOTER_HEIGHT: f32 = 34.0;
const FOOTER_PADDING: f32 = 4.0;
const INSET_SMALL: f32 = 8.0;
/// The pillow (Metrics.PillowButtons, Metrics.CommitButton).
const PILLOW_HEIGHT: f32 = 44.0;
/// Frost's Commit button, a capsule.
const CAPSULE_HEIGHT: f32 = 34.0;
const PILLOW_RADIUS: f32 = 15.0;
const PILLOW_PADDING: f32 = 16.0;
const BRANCH_PILL_PADDING: f32 = 9.0;
const BRANCH_PILL_OPACITY: f32 = 0.2;
/// The blue that marks included lines, the same in every palette.
pub(crate) const INCLUDED: Dynamic = Dynamic::fixed(0x3D5BD9, 0x8FA2FF);
pub(crate) const INCLUDED_NUMBER_CELL: (f32, f32) = (0.18, 0.26);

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

/// The Options menu's toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitOption {
    PushAfterCommitting,
    SkipHooks,
    SignOff,
    AllowEmpty,
}

/// What's asked before a commit, in order. A question already answered
/// isn't asked again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CommitGate {
    Start,
    CoAuthors,
    Filter,
    LargeFiles,
}

/// A part of the composer's card.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComposerField {
    Summary,
    Description,
}

/// A message set aside while amending.
#[derive(Clone, Default)]
pub(crate) struct Draft {
    summary: String,
    description: String,
    co_authors: (bool, Vec<crate::co_authors::CoAuthor>),
}

/// The commit's label among the operations; the composer shows it.
pub(crate) const COMMITTING: &str = "Committing";

/// Files over this don't go on GitHub without Git LFS.
const LARGE_FILE: u64 = 100 * 1024 * 1024;

pub(crate) struct ChangesState {
    /// Options for the next commits. Allowing an empty one is for one
    /// commit.
    pub options: CommitOptions,
    pub co_authors: crate::co_authors::CoAuthors,
    pub completions: crate::completions::Completions,
    /// The field being typed in, while the window is active.
    pub focused: Option<ComposerField>,
    /// The filter's options that are on.
    pub filter: Vec<crate::searching::FilterOption>,
    /// Each file's inclusion, by path; a file not here is included whole.
    pub inclusion: HashMap<String, Inclusion>,
    /// Submodules with nothing the repository could commit: only changes
    /// inside them that aren't.
    pub uncommittable: std::collections::HashSet<String>,
    pub selected: Option<String>,
    /// The selected files' paths while there are several, and where a
    /// range of them starts.
    pub chosen: std::collections::BTreeSet<String>,
    pub anchor: Option<String>,
    pub diff: crate::diff_view::DiffPane,
    pub summary: Entity<TextField>,
    pub description: Entity<TextField>,
    pub committing: bool,
    pub error: Option<String>,
    /// HEAD's SHA while amending it.
    pub amending: Option<String>,
    /// The message set aside when amending started, put back when it stops.
    pub set_aside: Option<Draft>,
}

impl ChangesState {
    pub(crate) fn focused_field(&self, window: &Window, cx: &gpui::App) -> Option<ComposerField> {
        if self.committing {
            return None;
        }
        let has = |field: &Entity<TextField>| field.focus_handle(cx).is_focused(window);
        if has(&self.summary) {
            Some(ComposerField::Summary)
        } else {
            has(&self.description).then_some(ComposerField::Description)
        }
    }

    /// Whether a commit message is typed.
    pub fn has_message(&self, cx: &gpui::App) -> bool {
        self.amending.is_none() && [&self.summary, &self.description].iter().any(|f| !f.read(cx).text().trim().is_empty())
    }

    /// Whether the composer holds anything that was typed or chosen for the
    /// next commit.
    pub fn has_draft(&self, cx: &gpui::App) -> bool {
        self.has_message(cx) || self.set_aside.is_some() || !self.co_authors.authors.is_empty()
    }

    /// What's typed in the composer.
    pub fn draft(&self, cx: &gpui::App) -> Draft {
        Draft {
            summary: self.summary.read(cx).text().to_string(),
            description: self.description.read(cx).text().to_string(),
            co_authors: (self.co_authors.shown, self.co_authors.authors.clone()),
        }
    }

    pub fn put_back(&mut self, draft: Draft, cx: &mut Context<MainWindow>) {
        self.summary.update(cx, |f, cx| f.set_text(&draft.summary, cx));
        self.description.update(cx, |f, cx| f.set_text(&draft.description, cx));
        (self.co_authors.shown, self.co_authors.authors) = draft.co_authors;
    }

    fn set_read_only(&self, read_only: bool, cx: &mut Context<MainWindow>) {
        for field in [&self.summary, &self.description, &self.co_authors.field] {
            field.update(cx, |f, cx| f.set_read_only(read_only, cx));
        }
    }

    /// The looks of the summary's and the description's fields.
    fn field_looks(theme: &Theme) -> (FieldLook, FieldLook) {
        let d = &theme.definition;
        let fonts = d.fonts;
        let font = |weight: f32| gpui::Font {
            family: fonts.text_family.into(),
            weight: gpui::FontWeight(weight),
            ..gpui::font(fonts.text_family)
        };
        let selection = theme.col(d.palette.accent.at_alpha(d.text_selection_alpha.0, d.text_selection_alpha.1));
        let summary_look = FieldLook {
            font: font(if d.is_frost() { 600. } else { 700. }),
            size: px(if d.is_frost() { 13. } else { 15. } * fonts.text_scale),
            line_height: px(22.),
            color: theme.col(d.text),
            placeholder: theme.col(d.text3),
            caret: theme.col(d.palette.accent),
            selection,
        };
        let description_look = FieldLook {
            font: font(crate::style::drawn_weight(theme, 400)),
            size: px(13.0 * fonts.text_scale),
            line_height: px(18.),
            color: theme.col(d.text2),
            placeholder: theme.col(d.text3),
            caret: theme.col(d.palette.accent),
            selection,
        };
        (summary_look, description_look)
    }

    /// Draws the composer's fields in another theme.
    pub fn restyle(&mut self, theme: &Theme, cx: &mut Context<MainWindow>) {
        let (summary, description) = Self::field_looks(theme);
        self.summary.update(cx, |field, cx| field.set_look(summary, cx));
        self.description.update(cx, |field, cx| field.set_look(description, cx));
        self.co_authors.restyle(theme, cx);
    }

    pub fn new(theme: &Theme, cx: &mut Context<MainWindow>) -> Self {
        let (summary_look, description_look) = Self::field_looks(theme);
        let summary = cx.new(|cx| TextField::new(cx, DEFAULT_PLACEHOLDER, false, summary_look));
        let description = cx.new(|cx| TextField::new(cx, "Add more detail (optional)", true, description_look));
        cx.subscribe(&summary, |this, _, event, cx| this.on_field_event(event, true, cx)).detach();
        cx.subscribe(&description, |this, _, event, cx| this.on_field_event(event, false, cx)).detach();
        let co_authors = crate::co_authors::CoAuthors::new(theme, cx);
        Self { options: CommitOptions::default(), co_authors, completions: Default::default(), focused: None, filter: Vec::new(), chosen: Default::default(), anchor: None, inclusion: HashMap::new(), uncommittable: Default::default(), selected: None, diff: Default::default(), summary, description, committing: false,
            amending: None,
            set_aside: None, error: None }
    }

    pub fn inclusion(&self, path: &str) -> &Inclusion {
        self.inclusion.get(path).unwrap_or(&Inclusion::All)
    }

    pub fn check(&self, path: &str) -> Check {
        if self.uncommittable.contains(path) {
            return Check::Off;
        }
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

/// What of a submodule's change its repository can commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubmoduleChange {
    /// Its new commit.
    Commit,
    /// Its new commit, but not what's uncommitted inside it.
    Partly,
    /// Nothing: it's all uncommitted inside.
    Inside,
}

fn submodule_change(file: &WorkingDirectoryFile) -> Option<SubmoduleChange> {
    let status = file.submodule()?;
    let kind = file.status.kind();
    Some(if kind == AppFileStatusKind::Modified && !status.commit_changed {
        SubmoduleChange::Inside
    } else if (status.commit_changed || kind == AppFileStatusKind::New) && (status.modified_changes || status.untracked_changes) {
        SubmoduleChange::Partly
    } else {
        SubmoduleChange::Commit
    })
}

/// "3 files changed", or "No changes".
pub(crate) fn header_title(shown: usize, count: usize) -> String {
    let number = crate::formatting::count;
    match count {
        n if shown != n => format!("{} of {} {} changed", number(shown), number(n), if n == 1 { "file" } else { "files" }),
        0 => "No changes".into(),
        1 => "1 file changed".into(),
        n => format!("{} files changed", number(n)),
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
    pub(crate) fn changed_files(&self) -> Vec<WorkingDirectoryFile> {
        self.repo.snapshot.as_ref().map(|s| s.status.files.clone()).unwrap_or_default()
    }

    fn on_field_event(&mut self, event: &FieldEvent, is_summary: bool, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Changed => {
                self.message_typed(is_summary, cx);
                cx.notify();
            }
            FieldEvent::Key(key) => self.completions_key(*key, cx),
            FieldEvent::Next if is_summary => {
                let handle = self.repo.changes.description.read(cx).focus_handle(cx);
                self.pending_focus = Some(handle);
                cx.notify();
            }
            FieldEvent::Submit => self.commit(cx),
            _ => {}
        }
    }

    /// Selects a changed file and loads its diff.
    pub(crate) fn select_change(&mut self, path: &str, cx: &mut Context<Self>) {
        self.repo.changes.selected = Some(path.to_string());
        self.repo.changes.chosen.clear();
        self.repo.changes.anchor = None;
        self.load_change_diff();
        cx.notify();
    }

    /// The selected rows of the changed files.
    fn change_rows(&self, files: &[WorkingDirectoryFile]) -> Rows {
        let at = |path: &String| files.iter().position(|f| f.path == *path);
        let Some(lead) = self.repo.changes.selected.as_ref().and_then(at) else { return Rows::default() };
        let anchor = self.repo.changes.anchor.as_ref().and_then(at).unwrap_or(lead);
        Rows { chosen: self.repo.changes.chosen.iter().filter_map(at).chain([lead]).collect(), lead, anchor }
    }

    /// The selected files' paths, as the list has them.
    pub(crate) fn chosen_changes(&self) -> Vec<String> {
        let files = self.visible_files();
        self.change_rows(&files).chosen.iter().map(|ix| files[*ix].path.clone()).collect()
    }

    fn choose_changes(&mut self, rows: &Rows, cx: &mut Context<Self>) {
        let files = self.visible_files();
        let path = |ix: usize| files.get(ix).map(|f| f.path.clone());
        let Some(lead) = path(rows.lead) else { return };
        if self.repo.changes.selected.as_ref() != Some(&lead) {
            self.repo.changes.selected = Some(lead);
            self.load_change_diff();
        }
        self.repo.changes.anchor = path(rows.anchor);
        self.repo.changes.chosen = if rows.chosen.len() > 1 { rows.chosen.iter().filter_map(|ix| path(*ix)).collect() } else { Default::default() };
        cx.notify();
    }

    /// A key pressed in the list of changed files.
    fn changes_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let (key, modifiers) = (event.keystroke.key.as_str(), crate::selecting::held(event.keystroke.modifiers));
        let files = self.visible_files();
        let chosen = self.chosen_changes();
        if key == "space" && !modifiers.modified() {
            let include = chosen.iter().any(|p| self.repo.changes.check(p) != Check::On);
            self.include_files(&chosen, include, cx);
        } else if key == "enter" && !modifiers.modified() {
            let path = chosen.first().map(|p| self.full_path(p)).filter(|p| p.exists());
            if let (Some(path), Some(editor)) = (path, self.editor()) {
                self.report_opening(Some(crate::integrations::open_in_editor(&editor, &path)));
            }
        } else if key == "c" && modifiers.control && !modifiers.shift && !modifiers.alt {
            if !chosen.is_empty() {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(self.full_paths(&chosen)));
            }
        } else if let Some(rows) = self.change_rows(&files).moved(key, modifiers, files.len(), true) {
            self.choose_changes(&rows, cx);
            self.changes_scroll.scroll_to_item(rows.lead, gpui::ScrollStrategy::Nearest);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    pub(crate) fn full_path(&self, path: &str) -> std::path::PathBuf {
        self.repo.path.join(path.replace('/', "\\"))
    }

    /// Paths on disk, one per line.
    pub(crate) fn full_paths(&self, paths: &[String]) -> String {
        paths.iter().map(|p| self.full_path(p).display().to_string()).collect::<Vec<_>>().join("\n")
    }

    fn is_in_rebase(&self) -> bool {
        self.repo.snapshot.as_ref().is_ok_and(|s| matches!(s.in_progress, Some(espalier_git::InProgress::Rebase { .. })))
    }

    /// Whether files can be discarded: while a rebase waits on conflicts,
    /// only untracked ones, which it leaves alone.
    pub(crate) fn can_discard(&self, paths: &[String]) -> bool {
        let files = self.changed_files();
        let untracked = |p: &String| files.iter().any(|f| f.path == *p && f.status.kind() == AppFileStatusKind::Untracked);
        !paths.is_empty() && !self.repo.changes.committing && (!self.is_in_rebase() || paths.iter().all(untracked))
    }

    /// "Discard Changes" or "Discard 3 Selected Changes", with an ellipsis
    /// when it asks first.
    pub(crate) fn discard_title(&self, files: usize) -> String {
        let title = if files > 1 { format!("Discard {} Selected Changes", crate::formatting::count(files)) } else { "Discard Changes".into() };
        if files > 1 || self.store.preferences.confirm.discard { format!("{title}…") } else { title }
    }

    /// Puts files in the commit whole, or leaves them out.
    pub(crate) fn include_files(&mut self, paths: &[String], include: bool, cx: &mut Context<Self>) {
        if self.repo.changes.committing || self.is_in_rebase() {
            return;
        }
        for path in paths.iter().filter(|p| !self.repo.changes.uncommittable.contains(*p)) {
            self.repo.changes.inclusion.insert(path.clone(), if include { Inclusion::All } else { Inclusion::None });
        }
        cx.notify();
    }

    pub(crate) fn load_change_diff(&mut self) {
        let files = self.changed_files();
        let (Some(_), Some(path)) = (&self.runtime, self.repo.changes.selected.clone()) else {
            self.repo.changes.diff.clear();
            self.repo.conflicts.text = None;
            return;
        };
        let Some(file) = files.iter().find(|f| f.path == path) else {
            self.repo.changes.diff.clear();
            return;
        };
        let file = file.clone();
        self.load_conflict_text(&file);
        self.load_diff(DiffPlace::Changes, DiffSource::Working(file));
    }

    /// After a refresh: drops what's no longer changed, keeps chosen lines
    /// whose diff is the same, and loads the selected file's diff again.
    pub(crate) fn reconcile_changes(&mut self) {
        let files = self.changed_files();
        self.repo.changes.uncommittable = files.iter().filter(|f| submodule_change(f) == Some(SubmoduleChange::Inside)).map(|f| f.path.clone()).collect();
        self.repo.changes.inclusion.retain(|path, _| files.iter().any(|f| &f.path == path));
        self.repo.changes.chosen.retain(|path| files.iter().any(|f| &f.path == path));
        if self.repo.changes.selected.as_ref().is_none_or(|p| !files.iter().any(|f| &f.path == p)) {
            self.repo.changes.selected = files.first().map(|f| f.path.clone());
        }
        self.load_change_diff();
    }

    /// Chooses the lines chosen in the selected file's older diff in the one
    /// just read.
    pub(crate) fn carry_chosen_lines(&mut self) {
        // The commit running has its lines already.
        if self.repo.changes.committing {
            return;
        }
        if self.store.diff.hides_whitespace_in_changes {
            // Lines are chosen in the whole diff, not this one.
            return;
        }
        // Lines chosen in a diff that changed are chosen again by their
        // text in the new one.
        if let (Some(path), Some(Ok(diff))) = (self.repo.changes.selected.clone(), self.repo.changes.diff.value.clone()) {
            if let Some(Inclusion::Lines(old, selection)) = self.repo.changes.inclusion.get(&path).cloned() {
                if *old != *diff {
                    let carried = carry(&old, &selection, &diff);
                    self.set_lines(&path, &diff, carried);
                }
            }
        }
    }

    fn toggle_file(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.repo.changes.uncommittable.contains(path) || self.is_in_rebase() {
            return;
        }
        let next = match self.repo.changes.check(path) {
            Check::On => Inclusion::None,
            Check::Off | Check::Mixed => Inclusion::All,
        };
        self.repo.changes.inclusion.insert(path.to_string(), next);
        cx.notify();
    }

    fn toggle_all(&mut self, cx: &mut Context<Self>) {
        if self.is_in_rebase() {
            return;
        }
        let mut files = self.visible_files();
        files.retain(|f| !self.repo.changes.uncommittable.contains(&f.path));
        let all_on = files.iter().all(|f| self.repo.changes.check(&f.path) == Check::On);
        for f in files {
            self.repo.changes.inclusion.insert(f.path, if all_on { Inclusion::None } else { Inclusion::All });
        }
        cx.notify();
    }

    /// The selected file's line selection in `diff`.
    fn selection_in(&self, path: &str, diff: &Rc<FileDiff>) -> LineSelection {
        match self.repo.changes.inclusion(path) {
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
        self.repo.changes.inclusion.insert(path.to_string(), inclusion);
    }

    /// Includes or leaves out `lines` of the selected file: all of them if
    /// any is left out, else none.
    pub(crate) fn toggle_lines(&mut self, lines: Vec<usize>, cx: &mut Context<Self>) {
        let (Some(path), Some(Ok(diff))) = (self.repo.changes.selected.clone(), self.repo.changes.diff.value.clone()) else { return };
        if self.repo.changes.committing || self.store.diff.hides_whitespace_in_changes {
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

    /// Whether lines of the selected file can be chosen now.
    pub(crate) fn can_choose_lines(&self) -> bool {
        !self.repo.changes.committing && !self.store.diff.hides_whitespace_in_changes
    }

    /// Whether the commit takes a line of git's diff of the selected file.
    pub(crate) fn includes_line(&self, line: usize) -> bool {
        match (&self.repo.changes.selected, &self.repo.changes.diff.value) {
            (Some(path), Some(Ok(diff))) => self.selection_in(path, diff).is_selected(line),
            _ => false,
        }
    }

    /// Includes or leaves out the changed lines in a range of git's diff.
    pub(crate) fn include_lines(&mut self, lines: std::ops::RangeInclusive<usize>, include: bool, cx: &mut Context<Self>) {
        let (Some(path), Some(Ok(diff))) = (self.repo.changes.selected.clone(), self.repo.changes.diff.value.clone()) else { return };
        if !self.can_choose_lines() {
            return;
        }
        let mut selection = self.selection_in(&path, &diff);
        for line in lines.filter(|ix| diff.lines.get(*ix).is_some_and(|l| l.is_change())) {
            selection.set(line, include);
        }
        self.set_lines(&path, &diff, selection);
        cx.notify();
    }

    /// The files the commit includes and the summary it would take when
    /// none is typed.
    pub(crate) fn composer_facts(&self, cx: &Context<Self>) -> (Vec<WorkingDirectoryFile>, Option<String>, String) {
        let included: Vec<WorkingDirectoryFile> =
            self.changed_files().into_iter().filter(|f| self.repo.changes.check(&f.path) != Check::Off).collect();
        let placeholder = (included.len() == 1).then(|| placeholder_summary(&included[0]));
        let summary = self.repo.changes.summary.read(cx).text().trim().to_string();
        (included, placeholder, summary)
    }

    /// The included files, with their lines where only some are.
    pub(crate) fn files_to_commit(&self) -> Vec<FileToCommit> {
        self.changed_files()
            .into_iter()
            .filter(|f| self.repo.changes.check(&f.path) != Check::Off)
            .map(|file| {
                let lines = match self.repo.changes.inclusion(&file.path) {
                    Inclusion::Lines(diff, selection) => Some(((**diff).clone(), selection.clone())),
                    _ => None,
                };
                FileToCommit { file, lines }
            })
            .collect()
    }

    /// Commits the included files and lines with the composer's message,
    /// asking first about what may not be meant.
    pub(crate) fn commit(&mut self, cx: &mut Context<Self>) {
        self.finish_co_author(cx);
        self.commit_after(CommitGate::Start, cx);
    }

    /// Commits once the questions after `answered` are answered too.
    pub(crate) fn commit_after(&mut self, answered: CommitGate, cx: &mut Context<Self>) {
        use crate::discarding::Confirmed;
        if self.is_assisted() {
            if self.assisted_disabled_reason(self.composer_facts(cx).0.len()).is_some() {
                return;
            }
        } else if !self.can_commit(cx) {
            return self.commit_now(cx);
        }
        if let Some(refusal) = self.rule_refusal(cx) {
            self.repo.changes.error = Some(refusal);
            cx.notify();
            return;
        }
        let question = |title: &str, message: String, action| crate::branches::Question {
            title: title.into(),
            message,
            button: "Commit Anyway".into(),
            action,
        };
        let list = |names: &[String]| names.iter().map(|n| format!("• {n}")).collect::<Vec<_>>().join("\n");
        if answered < CommitGate::CoAuthors && self.takes_co_authors() {
            let unknown = self.repo.changes.co_authors.unknown();
            if !unknown.is_empty() {
                let message = if unknown.len() > 10 {
                    format!("{} users weren't found and won't be added as co-authors.", unknown.len())
                } else {
                    format!("These users weren't found and won't be added as co-authors:\n{}", list(&unknown.iter().map(|l| format!("@{l}")).collect::<Vec<_>>()))
                };
                return self.ask(question("Commit Without Unknown Co-Authors?", message, Confirmed::CommitUnknownCoAuthors), cx);
            }
        }
        if answered < CommitGate::Filter && self.hidden_included_files() > 0 {
            let message = "A filter is hiding some of the changes that will be committed.".into();
            return self.ask(question("Commit Filtered Changes?", message, Confirmed::CommitFiltered), cx);
        }
        let included = self.composer_facts(cx).0;
        let paths: Vec<String> = included.iter().map(|f| f.path.clone()).collect();
        let runtime = self.runtime.as_ref().filter(|_| answered < CommitGate::LargeFiles);
        let large = runtime.map(|rt| oversized_files(rt, &self.repo.path, &paths, LARGE_FILE, &ExecOptions::default())).unwrap_or_default();
        if !large.is_empty() {
            let message = format!(
                "These files are larger than 100 MB:\n{}\n\nIf you commit them, you won't be able to push this repository to GitHub.com. Leave them out of the commit, or store large files with Git LFS.",
                list(&large)
            );
            return self.ask(question("Commit Large Files?", message, Confirmed::CommitLargeFiles), cx);
        }
        let conflicted = if self.is_assisted() || self.repo.snapshot.as_ref().is_ok_and(|s| s.in_progress.is_some()) { Vec::new() } else { self.unresolved_among(&included) };
        if !conflicted.is_empty() {
            let message = format!("These files still have unresolved conflicts:\n{}", list(&conflicted));
            return self.ask(question("Commit Conflicted Files?", message, Confirmed::CommitConflictedFiles), cx);
        }
        self.commit_now(cx);
    }

    pub(crate) fn toggle_commit_option(&mut self, option: CommitOption, cx: &mut Context<Self>) {
        let options = &mut self.repo.changes.options;
        match option {
            CommitOption::SkipHooks => options.skip_hooks = !options.skip_hooks,
            CommitOption::SignOff => options.sign_off = !options.sign_off,
            CommitOption::AllowEmpty => options.allow_empty = !options.allow_empty,
            CommitOption::PushAfterCommitting => {
                if let Some(record) = self.store.record_mut(&self.repo.path) {
                    record.pushes_after_committing = !record.pushes_after_committing;
                    self.store.save();
                }
            }
        }
        cx.notify();
    }

    /// Whether this repository's commits are pushed once made. An amend
    /// never is, nor a commit outside a branch or in a merge.
    pub(crate) fn pushes_after_commit(&self) -> bool {
        self.store.record(&self.repo.path).is_some_and(|r| r.pushes_after_committing)
            && self.repo.changes.amending.is_none()
            && self.repo.snapshot.as_ref().is_ok_and(|s| s.in_progress.is_none() && s.status.current_branch.is_some())
    }

    /// What Commit and Push will do, under the button.
    fn push_caption(&self, files: usize) -> Option<String> {
        let snapshot = self.repo.snapshot.as_ref().ok()?;
        let branch = snapshot.status.current_branch.as_ref()?;
        let upstream = snapshot.status.current_upstream_branch.as_deref();
        let remote = upstream.map(|u| espalier_git::split_upstream(u, &snapshot.remotes).0).or_else(|| snapshot.remotes.first().cloned())?;
        let commits = match files {
            0 => "Commits".to_string(),
            1 => "Commits 1 file".to_string(),
            n => format!("Commits {n} files"),
        };
        Some(match &snapshot.status.ahead_behind {
            None => format!("{commits}, then publishes {branch} to {remote}"),
            Some(counts) => {
                let count = counts.0 + 1;
                format!("{commits}, then pushes {count} {} to {remote}", if count == 1 { "commit" } else { "commits" })
            }
        })
    }

    /// The Options menu, from its button in the composer's footer.
    fn commit_options_menu(&self) -> Vec<crate::menu::MenuEntry> {
        use crate::menu::{MenuAction, MenuEntry};
        let options = &self.repo.changes.options;
        let is_amending = self.repo.changes.amending.is_some();
        let toggle = |label: &str, is_on, option| MenuEntry::choice(label, "", is_on, MenuAction::ToggleCommitOption(option));
        let can_amend = self.can_amend();
        let pushes = self.store.record(&self.repo.path).is_some_and(|r| r.pushes_after_committing);
        let mut entries = vec![
            if can_amend {
                MenuEntry::choice("Amend Last Commit", "", is_amending, MenuAction::ToggleAmend)
            } else {
                MenuEntry::disabled("Amend Last Commit", MenuAction::ToggleAmend)
            },
            if is_amending {
                MenuEntry::disabled("Push After Committing", MenuAction::ToggleCommitOption(CommitOption::PushAfterCommitting))
            } else {
                toggle("Push After Committing", pushes, CommitOption::PushAfterCommitting)
            },
            MenuEntry::Separator,
            toggle("Bypass Commit Hooks", options.skip_hooks, CommitOption::SkipHooks),
            toggle("Add Signed-off-by Trailer", options.sign_off, CommitOption::SignOff),
            toggle("Allow Empty Commit", options.allow_empty, CommitOption::AllowEmpty),
        ];
        if self.is_assisted() {
            entries.remove(0);
        }
        entries
    }

    /// The footer's co-authors and options buttons.
    fn footer_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let is_enabled = !self.repo.changes.committing && !self.ai.is_generating();
        let button = |id: &'static str, symbol: Icon, is_on: bool, help: &str| {
            let color = if is_on { d.palette.accent } else { d.text2 };
            div()
                .id(id)
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(d.radii.small))
                .child(icon(symbol, 15., t.col(color)))
                .when(self.menu.is_none(), |b| b.tooltip(crate::tooltip::tooltip(&t, help.to_string())))
                .map(|b| if is_enabled { b.cursor_pointer().button_wash(t.col(d.hover)) } else { b.opacity(0.4) })
        };
        let mut buttons = Vec::new();
        if self.takes_co_authors() {
            let shown = self.repo.changes.co_authors.shown;
            let help = if shown { "Remove Co-Authors" } else { "Add Co-Authors" };
            buttons.push(
                button("co-authors", Icon::CoAuthors, shown, help)
                    .when(is_enabled, |b| b.on_click(cx.listener(|this, _, _, cx| this.toggle_co_authors(cx))))
                    .into_any_element(),
            );
        }
        let options = &self.repo.changes.options;
        let is_default = *options == CommitOptions::default()
            && self.repo.changes.amending.is_none()
            && !self.store.record(&self.repo.path).is_some_and(|r| r.pushes_after_committing);
        buttons.push(
            button("commit-options", Icon::More, !is_default, "Commit Options")
                .when(is_enabled, |b| {
                    b.on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                        let entries = this.commit_options_menu();
                        this.open_menu(event.position(), entries, cx);
                    }))
                })
                .into_any_element(),
        );
        buttons
    }

    /// Whether there's something to commit and a summary for it.
    fn can_commit(&self, cx: &Context<Self>) -> bool {
        let (included, placeholder, summary) = self.composer_facts(cx);
        let has_summary = !summary.is_empty() || placeholder.is_some_and(|p| !p.is_empty());
        (!included.is_empty() || self.repo.changes.amending.is_some() || self.repo.changes.options.allow_empty) && has_summary && !self.repo.changes.committing && !self.ai.is_generating()
    }

    pub(crate) fn commit_now(&mut self, cx: &mut Context<Self>) {
        if self.repo.snapshot.as_ref().is_ok_and(|s| s.in_progress.is_some()) {
            self.continue_operation(cx);
            return;
        }
        if let Some(path) = self.unresolved_file().filter(|_| self.is_assisted()) {
            self.repo.changes.error = Some(format!("Resolve the conflicts in {path} first."));
            cx.notify();
            return;
        }
        if self.is_assisted() {
            return self.commit_assisted(cx);
        }
        let (included, placeholder, summary) = self.composer_facts(cx);
        let summary = if summary.is_empty() { placeholder.unwrap_or_default() } else { summary };
        let amend = self.repo.changes.amending.clone();
        if (included.is_empty() && amend.is_none() && !self.repo.changes.options.allow_empty) || summary.is_empty() || self.repo.changes.committing || self.repo.busy.is_some() || self.ai.is_generating() {
            return;
        }
        let Some(runtime) = self.runtime.clone() else { return };
        let description = self.repo.changes.description.read(cx).text().trim_end().to_string();
        let message = if description.trim().is_empty() { summary } else { format!("{summary}\n\n{description}") };
        let files = self.files_to_commit();
        let path = self.repo.path.clone();
        if amend.is_some() {
            self.begin_rewrite();
        }
        self.repo.changes.committing = true;
        // Nothing else starts in the repository until the commit is made.
        self.repo.busy = Some(COMMITTING.into());
        self.take_hook_abort();
        self.repo.changes.error = None;
        self.repo.changes.set_read_only(true, cx);
        let trailers = if self.takes_co_authors() { self.repo.changes.co_authors.trailers() } else { Vec::new() };
        let how = CommitOptions { amend, trailers, ..self.repo.changes.options.clone() };
        let pushes = self.pushes_after_commit();
        cx.notify();
        let task = self.locked(path.clone(), cx, {
            let path = path.clone();
            move || commit_files(&runtime, &path, &message, &files, &how, &ExecOptions::default())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.in_repository(&path, cx, |this, cx| this.commit_ended(result, pushes, cx));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Clears the composer after a commit, reads the repository again, and
    /// pushes when that's on.
    fn commit_ended(&mut self, result: Result<String, espalier_git::GitError>, pushes: bool, cx: &mut Context<Self>) {
        let label = self.repo.busy.take();
        self.repo.changes.set_read_only(false, cx);
        if let Err(error) = result {
            self.repo.changes.committing = false;
            self.repo.rewrite = None;
            if !self.take_hook_abort() {
                self.fail(&error, None);
            }
            // A hook may have changed files.
            return self.refresh(cx);
        }
        self.repo.changes.inclusion.clear();
        self.repo.changes.amending = None;
        self.repo.changes.options.allow_empty = false;
        self.clear_search(cx);
        // What was typed before amending comes back.
        let next = self.repo.changes.set_aside.take().unwrap_or_else(|| Draft { co_authors: self.repo.changes.draft(cx).co_authors, ..Default::default() });
        self.repo.changes.put_back(next, cx);
        self.settle(label, cx, move |this, cx| {
            this.repo.changes.committing = false;
            if pushes {
                this.push_commits(cx);
            }
        });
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
        let (column, diff) = if self.shows_all_work() {
            (self.all_work_column(cx), self.all_work_diff_card(cx))
        } else {
            (self.changes_column(window, cx), self.changes_diff_card(cx))
        };
        let panel = self.operation_panel(cx);
        self.panes_below(panel, vec![column, diff])
    }

    fn changes_column(&self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let total = self.changed_files().len();
        let files = self.visible_files();
        let included = files.iter().filter(|f| self.repo.changes.check(&f.path) != Check::Off).count();
        let all = if files.is_empty() {
            Check::Off
        } else if files.iter().all(|f| self.repo.changes.check(&f.path) == Check::On) {
            Check::On
        } else if included == 0 {
            Check::Off
        } else {
            Check::Mixed
        };

        // The header: the include-all checkbox and the title, the filter
        // at the end, and under them what's in the commit.
        let mut header = div()
            .min_h(px(t.definition.pane_header_height()))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(HEADER_PILL_SPACING))
            .when(t.definition.is_frost(), |h| h.border_b_1().border_color(t.col(t.definition.line)))
            .pl(px(row_inset(&t) + ROW_PADDING))
            .pr(px(INSET_SMALL))
            .py(px(HEADER_VERTICAL_PADDING));
        let (title_size, title_weight) = if t.definition.is_frost() { (13., 600) } else { (15., 700) };
        let title_row = div()
            .flex()
            .items_center()
            .gap(px(CHECKBOX_TITLE_SPACING))
            .child(
                checkbox(&t, all, !files.is_empty() && !self.repo.changes.committing && !self.is_in_rebase())
                    .id("include-all")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_all(cx))),
            )
            .child(div().flex_1().min_w_0().child(crate::motion::rolling("changes-title", header_title(files.len(), total), move |title| sans(div().w_full().truncate(), &t, title_size, title_weight).child(title.to_string()))))
            .child(self.filter_button(cx));
        header = header.child(title_row);
        let header = header.id("changes-header").on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                use crate::menu::{MenuAction, MenuEntry};
                if !this.repo.changes.committing && !this.is_in_rebase() {
                    let item = if this.changed_files().is_empty() { MenuEntry::disabled } else { MenuEntry::item };
                    this.open_menu(event.position, vec![item("Discard All Changes…", MenuAction::DiscardAll), item("Stash All Changes", MenuAction::StashAll)], cx);
                }
            }),
        );
        let mut header = header;
        if !files.is_empty() {
            let color = if included > 0 { t.definition.palette.accent } else { t.definition.text3 };
            let label = included_label(included, files.len());
            header = header.child(div().pl(px(checkbox_side(&t) + CHECKBOX_TITLE_SPACING)).flex().child(crate::motion::rolling("included", label, move |label| {
                if t.definition.is_frost() {
                    sans(div(), &t, 12., 500).text_color(t.col(color)).child(label.to_string())
                } else {
                    tinted_pill(&t, label, color)
                }
            })));
        }

        let rows = files.len();
        self.follow_rows("changes-files", &self.repo.search.text, files.iter().map(|f| f.path.as_str()));
        let height = row_height(&t);
        let list = uniform_list(
            "changes-files",
            rows,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let files = this.visible_files();
                range.filter_map(|ix| files.get(ix).map(|f| this.moving_row("changes-files", &f.path, ix, height, this.file_row(f, cx)))).collect()
            }),
        )
        .track_scroll(&self.changes_scroll)
        .flex_1();
        let list = div()
            .id("changes-list")
            .track_focus(&self.lists.changes)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| this.changes_key(event, cx)))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(list);

        div()
            .w(px(crate::views::changes_column_width()))
            .flex_shrink_0()
            .h_full()
            .child(
                self.card()
                    .size_full()
                    .child(header)
                    .child(if total == 0 {
                        div().flex_1().into_any_element()
                    } else if files.is_empty() {
                        self.no_matching_changes(cx).into_any_element()
                    } else {
                        list.into_any_element()
                    })
                    .child(crate::motion::bar("hidden-note", self.hidden_files_note(cx)))
                    .child(crate::motion::bar("stashed-changes-bar", self.stashed_changes_row(cx)))
                    // The panel over the place continues the other operations.
                    .children(matches!(self.operation(), None | Some(espalier_git::InProgress::Merge { .. })).then(|| self.composer(cx))),
            )
    }

    /// A changed file's row: its checkbox, status tile, name and folder,
    /// and its line counts as pills; the butter highlight when selected.
    fn file_row(&self, file: &WorkingDirectoryFile, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let selected = self.repo.changes.selected.as_deref() == Some(file.path.as_str()) || self.repo.changes.chosen.contains(&file.path);
        let (name, dir) = split_path(&file.path);
        let submodule = submodule_change(file);
        let check = match self.repo.changes.check(&file.path) {
            Check::On if submodule == Some(SubmoduleChange::Partly) => Check::Mixed,
            check => check,
        };
        let can_toggle = !self.repo.changes.committing && !self.is_in_rebase() && submodule != Some(SubmoduleChange::Inside);
        let help = match submodule {
            Some(SubmoduleChange::Inside) => Some("This submodule has uncommitted changes, so its change can't be committed here."),
            Some(SubmoduleChange::Partly) => {
                Some("Only changes committed inside the submodule are added to this repository. Commit its other modified or untracked changes in the submodule first.")
            }
            _ => None,
        };
        let toggle_path = file.path.clone();
        let select_path = file.path.clone();
        let mut row = div()
            .id(gpui::ElementId::Name(format!("change-{}", file.path).into()))
            .h(px(row_height(&t)))
            .w_full()
            .px(px(ROW_PADDING))
            .flex()
            .items_center()
            .rounded(px(t.definition.radii.row))
            .child(
                checkbox(&t, check, can_toggle)
                    .id(gpui::ElementId::Name(format!("check-{}", file.path).into()))
                    .when_some(help, |b, help| b.tooltip(crate::tooltip::tooltip(&t, help)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_file(&toggle_path, cx);
                    })),
            )
            .child(div().w(px(row_spacing(&t))))
            .child(self.status_tile(file.status.kind(), ROW_TILE))
            .child(div().w(px(row_spacing(&t))))
            .child(sans(div().flex_shrink_0().max_w(px(220.)).truncate(), &t, 13.0, row_name_weight(&t)).child(name.to_string()));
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
        } else if let Some((added, deleted)) = self.repo.snapshot.as_ref().ok().and_then(|s| s.line_counts.get(&file.path)).copied() {
            row = row.child(self.row_count_pills(added, deleted));
        }
        row = if selected {
            row.bg(t.col(t.definition.selection))
        } else {
            row.row_wash(t.col(t.definition.hover))
        };
        let menu_path = file.path.clone();
        let row = row.on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
            if event.click_count() == 2 {
                return this.open_committed_file(&select_path);
            }
            let files = this.visible_files();
            if let Some(ix) = files.iter().position(|f| f.path == select_path) {
                let rows = this.change_rows(&files).clicked(ix, crate::selecting::held(event.modifiers()));
                this.choose_changes(&rows, cx);
            }
        })).on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                this.open_change_menu(&menu_path, event.position, cx);
            }),
        );
        div().w_full().px(px(row_inset(&t))).child(row).into_any_element()
    }

    /// A changed file's menu, or the selection's when the file is in it.
    pub(crate) fn open_change_menu(&mut self, path: &str, position: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        use crate::menu::{MenuAction, MenuEntry};
        // The selection the clicked file is in, or that file.
        let mut chosen = self.chosen_changes();
        if !chosen.iter().any(|p| p == path) {
            self.select_change(path, cx);
            chosen = vec![path.to_string()];
        }
        if self.repo.changes.committing {
            return;
        }
        if chosen.len() > 1 && !self.is_in_rebase() {
            let entries = self.several_files_menu(chosen);
            self.open_menu(position, entries, cx);
            return;
        }
        let menu_path = chosen[0].clone();
        let full = self.full_path(&menu_path);
        if let Some(entries) = self.conflict_entries(&menu_path) {
            self.open_menu(position, entries, cx);
            return;
        }
        let mut entries = Vec::new();
        if self.can_discard(&chosen) {
            entries.push(MenuEntry::item(self.discard_title(1), MenuAction::DiscardFiles(chosen)));
            entries.push(MenuEntry::Separator);
        }
        entries.extend(self.ignore_entries(&menu_path));
        entries.extend([
            MenuEntry::item("Copy File Path", MenuAction::Copy(full.display().to_string())),
            MenuEntry::item("Copy Relative File Path", MenuAction::Copy(menu_path.replace('/', "\\"))),
            MenuEntry::Separator,
        ]);
        entries.extend(self.opening_entries(full));
        self.open_menu(position, entries, cx);
    }

    /// Show in Explorer, Open in the editor and Open with Default App,
    /// disabled for a deleted file.
    pub(crate) fn opening_entries(&self, full: std::path::PathBuf) -> Vec<crate::menu::MenuEntry> {
        use crate::menu::{MenuAction, MenuEntry};
        let exists = full.exists();
        let item = |label: String, action| if exists { MenuEntry::item(label, action) } else { MenuEntry::disabled(label, action) };
        let mut entries = vec![item("Show in Explorer".into(), MenuAction::ShowInExplorer(full.clone()))];
        if let Some(editor) = self.editor() {
            entries.push(item(format!("Open in {}", editor.name), MenuAction::OpenInEditor(full.clone())));
        }
        entries.push(item("Open with Default App".into(), MenuAction::OpenFile(full)));
        entries
    }

    /// The menu of several selected files.
    fn several_files_menu(&self, chosen: Vec<String>) -> Vec<crate::menu::MenuEntry> {
        use crate::menu::{MenuAction, MenuEntry};
        let relative = chosen.iter().map(|p| p.replace('/', "\\")).collect::<Vec<_>>().join("\n");
        let mut entries = vec![MenuEntry::item(self.discard_title(chosen.len()), MenuAction::DiscardFiles(chosen.clone())), MenuEntry::Separator];
        entries.extend(self.ignore_entries_for(&chosen));
        entries.extend([
            MenuEntry::item("Include Selected Files", MenuAction::Include { paths: chosen.clone(), include: true }),
            MenuEntry::item("Exclude Selected Files", MenuAction::Include { paths: chosen.clone(), include: false }),
            MenuEntry::Separator,
            MenuEntry::item("Copy Paths", MenuAction::Copy(self.full_paths(&chosen))),
            MenuEntry::item("Copy Relative Paths", MenuAction::Copy(relative)),
            MenuEntry::Separator,
        ]);
        entries.extend(self.opening_entries(self.full_path(&chosen[0])));
        entries
    }

    /// What the diff's side shows while several files are selected.
    fn several_files(&self, chosen: &[String], cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let can_include = !self.repo.changes.committing && !self.is_in_rebase();
        let can_discard = self.can_discard(chosen);
        let button = |id: &'static str, label: &str, glyph: Icon, enabled: bool| {
            self.quiet_button(id, "").when(!enabled, |b| b.opacity(0.45)).child(div().flex().items_center().gap(px(6.)).child(icon(glyph, 12., t.col(d.text2))).child(label.to_string()))
        };
        let [include, exclude] = [true, false].map(|include| {
            let paths = chosen.to_vec();
            cx.listener(move |this, _: &gpui::ClickEvent, _, cx| this.include_files(&paths, include, cx))
        });
        let paths = chosen.to_vec();
        let discard = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| this.request_discard_files(paths.clone(), cx));
        div().size_full().flex().items_center().justify_center().child(
            div()
                .w(px(440.))
                .flex()
                .flex_col()
                .items_center()
                .child(icon(Icon::Copy, 44., t.col(d.text3)))
                .child(sans(div(), &t, 20., 700).pt(px(14.)).child(format!("{} Files Selected", crate::formatting::count(chosen.len()))))
                .child(
                    sans(div(), &t, espalier_theme::text_style::BODY, 400)
                        .pt(px(INSET_SMALL))
                        .text_center()
                        .text_color(t.col(d.text2))
                        .child("Include them in the commit, leave them out, or discard their changes."),
                )
                .child(
                    div()
                        .pt(px(18.))
                        .flex()
                        .gap(px(INSET_SMALL))
                        .child(button("include-files", "Include", Icon::Check, can_include).on_click(include))
                        .child(button("exclude-files", "Exclude", Icon::Minimize, can_include).on_click(exclude))
                        .child(button("discard-files", "Discard Changes…", Icon::Remove, can_discard).on_click(discard)),
                ),
        )
    }

    /// The row's "+12" and "−4" pills, removed lines last.
    pub(crate) fn row_count_pills(&self, added: u32, deleted: u32) -> Div {
        let t = self.theme;
        if t.definition.is_frost() {
            return self.line_counts(Some(added), Some(deleted));
        }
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
        self.repo.changes
            .summary
            .update(cx, |f, cx| f.set_placeholder(placeholder.clone().unwrap_or_else(|| DEFAULT_PLACEHOLDER.into()), cx));
        let is_split = t.definition.is_frost();
        // The author sits in the footer, or by the summary without one.
        let author = self.author_button(cx);
        // In Assisted the model writes every message.
        let assisted = self.is_assisted();
        let sparkle = if assisted { None } else { self.sparkle(cx) };
        // A merge's commit takes no options.
        let has_footer = self.repo.snapshot.as_ref().is_ok_and(|s| s.in_progress.is_none());
        let buttons = if has_footer { self.footer_buttons(cx) } else { Vec::new() };
        let (beside, footer) = if has_footer { (None, Some(author)) } else { (Some(author), None) };
        let message = if assisted {
            self.assisted_card_content(cx)
        } else {
            let focused = self.repo.changes.focused;
            let written = self.written_message(cx);
            let sweep = self.ai.is_generating().then(|| crate::motion::shimmer(t.col(t.definition.background).opacity(0.7)));
            let fields = div()
                .relative()
                .child(
                    div()
                        .relative()
                        .children((focused == Some(ComposerField::Summary)).then(|| crate::protection::focus_wash(&t, true)))
                        .flex()
                        .items_center()
                        .gap(px(INSET_SMALL))
                        .px(px(NOTE_CARD_PADDING))
                        .pt(px(if is_split { 9. } else { SUMMARY_TOP }))
                        .pb(px(if is_split { 8. } else { SUMMARY_BOTTOM }))
                        .child(crate::motion::revealed("summary-reveal", written.clone(), 4., div().flex_1().min_w_0().child(self.repo.changes.summary.clone())))
                        .children(self.message_rules_hint(cx))
                        .when(self.store.preferences.warns_of_long_summaries && self.repo.changes.summary.read(cx).text().encode_utf16().count() > 50, |row| {
                            row.child(
                                div()
                                    .id("summary-length")
                                    .flex_shrink_0()
                                    .child(icon(Icon::Hint, 15., t.col(t.definition.text2)))
                                    .tooltip(crate::tooltip::tooltip(&t, "Great commit summaries are under 50 characters. Put more detail in the description.")),
                            )
                        })
                        .children(beside),
                )
                .children(is_split.then(|| div().mx(px(NOTE_CARD_PADDING)).h(px(1.)).bg(t.col(t.definition.line))))
                .child(
                    div()
                        .relative()
                        .px(px(NOTE_CARD_PADDING))
                        .py(px(DESCRIPTION_PADDING))
                        .when(!has_footer, |d| d.pb(px(NOTE_CARD_PADDING)))
                        .children((focused == Some(ComposerField::Description)).then(|| crate::protection::focus_wash(&t, false)))
                        .child(crate::motion::revealed("description-reveal", written, 0., div().child(self.repo.changes.description.clone()))),
                )
                .children(sweep)
                .children(self.completions_list(cx));
            self.sized_message_fields(fields, cx)
        };
        let card = div()
            .rounded(px(if is_split { t.definition.radii.card } else { NOTE_CARD_RADIUS }))
            .bg(t.col(t.definition.background))
            .border_1()
            .border_color(t.col(t.definition.raised_ring))
            .relative()
            .flex()
            .flex_col()
            .child(message)
            // The field's ring, which settles onto the card's edge.
            .child({
                let focused = self.repo.changes.focused.is_some();
                let radius = if is_split { t.definition.radii.card } else { NOTE_CARD_RADIUS };
                let color = hsla(t.c(t.definition.palette.accent.at_alpha(0.55, 0.55)));
                crate::motion::tween("composer-ring", if focused { 1. } else { 0. }, if focused { crate::motion::ARRIVE } else { crate::motion::FOCUS_OUT }, move |at| {
                    let out = 1. + if focused { 4. * (1. - at) } else { 0. };
                    div().absolute().inset(px(-out)).rounded(px(radius + out - 1.)).border_2().border_color(color).opacity(at)
                })
            })
            .children(self.co_authors_row(cx).map(|row| {
                div()
                    .px(px(NOTE_CARD_PADDING))
                    .py(px(4.))
                    .when(is_split, |r| r.border_t_1().border_color(t.col(t.definition.line)))
                    .child(row)
            }))
            .children(footer.map(|author| {
                div()
                    .h(px(FOOTER_HEIGHT))
                    .pl(px(FOOTER_PADDING))
                    .pr(px(NOTE_CARD_PADDING))
                    .flex()
                    .items_center()
                    .when(is_split, |f| f.border_t_1().border_color(t.col(t.definition.line)))
                    .children(sparkle)
                    .children(buttons)
                    .child(div().flex_1())
                    .child(author)
            }));

        let branch = self.repo.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone());
        let amending = self.repo.changes.amending.is_some();
        let merging = self.repo.snapshot.as_ref().is_ok_and(|s| matches!(s.in_progress, Some(espalier_git::InProgress::Merge { .. })));
        let enabled = (!included.is_empty() || amending || self.repo.changes.options.allow_empty)
            && (!summary.is_empty() || placeholder.is_some())
            && !self.repo.changes.committing
            && !self.ai.is_generating();
        let pushes = self.pushes_after_commit() && !assisted;
        let blocked = if assisted { self.assisted_disabled_reason(included.len()) } else { None };
        let enabled = if assisted { blocked.is_none() && !self.repo.changes.committing && self.repo.busy.is_none() } else { enabled };
        let (assisted_lead, trail) = if assisted { self.assisted_button(included.len()) } else { Default::default() };
        let lead = if assisted {
            assisted_lead
        } else if amending {
            if self.repo.changes.committing { "Amending Last Commit".to_string() } else { "Amend Last Commit".to_string() }
        } else if self.ai.is_generating() {
            "Generating Commit Details".to_string()
        } else if pushes {
            if self.repo.changes.committing { "Committing".to_string() } else { "Commit and Push".to_string() }
        } else {
            let verb = if self.repo.changes.committing { "Committing" } else { "Commit" };
            match included.len() {
                0 => verb.to_string(),
                1 => format!("{verb} 1 File"),
                n => format!("{verb} {n} Files"),
            }
        };
        let help = if assisted {
            blocked
        } else if enabled || self.repo.changes.committing || self.ai.is_generating() {
            None
        } else if summary.is_empty() && placeholder.is_none() {
            Some("Enter a summary to commit")
        } else if self.changed_files().is_empty() {
            Some("There are no changes to commit.")
        } else {
            Some("Select one or more files to commit")
        };
        let hides_branch = amending || pushes || self.ai.is_generating() || (assisted && self.repo.changes.committing);
        let caption = (pushes && (!included.is_empty() || self.repo.changes.options.allow_empty)).then(|| self.push_caption(included.len())).flatten();
        let mut column = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(INSET_SMALL))
            .px(px(COMPOSER_PADDING))
            .pb(px(COMPOSER_PADDING))
            .pt(px(if is_split { 12. } else { 8. }))
            .when(is_split, |c| c.border_t_1().border_color(t.col(t.definition.line)))
            .children(self.commit_mode_switch(cx))
            .when(!merging, |c| c.child(crate::motion::bar("amend-banner", self.amend_banner(cx)).gap(INSET_SMALL)))
            .child(card)
            .child(crate::motion::bar("generation-failure", if assisted { None } else { self.generation_failure(cx) }).gap(INSET_SMALL))
            .child(crate::motion::bar("commit-warning", self.commit_warning_banner(cx)).gap(INSET_SMALL))
            .child(crate::motion::bar("hook-line", self.hook_line(cx)).gap(INSET_SMALL))
            // The panel over the place has a merge's Commit Merge.
            .children((!merging).then(|| {
                self.pillow(lead, if hides_branch { None } else { branch }, trail, self.repo.changes.committing || self.ai.is_generating(), enabled)
                    .id("commit")
                    .on_click(cx.listener(|this, _, _, cx| this.commit(cx)))
                    .when_some(help, |b, help| b.tooltip(crate::tooltip::tooltip(&t, help)))
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                            let can_amend = this.repo.snapshot.as_ref().is_ok_and(|s| s.status.current_tip.is_some());
                            let label = if this.repo.changes.amending.is_some() { "Stop Amending" } else { "Amend Last Commit" };
                            let item = if can_amend {
                                crate::menu::MenuEntry::item(label, crate::menu::MenuAction::ToggleAmend)
                            } else {
                                crate::menu::MenuEntry::disabled(label, crate::menu::MenuAction::ToggleAmend)
                            };
                            this.open_menu(event.position, vec![item], cx);
                        }),
                    )
            }));
        if let Some(caption) = caption {
            let line = sans(div(), &t, 11., 400).id("push-caption").w_full().text_center().truncate().text_color(t.col(t.definition.text3));
            column = column.child(line.tooltip(crate::tooltip::tooltip(&t, caption.clone())).child(caption));
        }
        // The last commit, with its Undo, under the button.
        let last = self.last_commit_row(cx).filter(|_| !merging).map(|row| {
            let rule = is_split.then(|| div().mx(px(-COMPOSER_PADDING)).h(px(1.)).mb(px(INSET_SMALL)).bg(t.col(t.definition.line)));
            div().flex().flex_col().children(rule).child(row)
        });
        column = column.child(crate::motion::bar("last-commit", last).gap(INSET_SMALL));
        if let Some(error) = &self.repo.changes.error {
            column = column.child(sans(div(), &t, 12.0, 500).text_color(t.col(t.definition.delete)).child(error.clone()));
        }
        column
    }

    /// The Commit pillow: 44 high in the prominent fill on a lip a shade
    /// deeper, "Commit 3 Files to" and the branch's pill, and the shortcut.
    /// `trail` goes after the branch: "with AI".
    fn pillow(&self, lead: String, branch: Option<String>, trail: &'static str, working: bool, enabled: bool) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let fill = t.c(d.palette.prominent);
        let lip = fill.blended(if t.appearance == espalier_theme::Appearance::Dark { 0.45 } else { 0.3 }, Color::hex(0x000000));
        let text = t.col(d.palette.prominent_text);
        let mut label = div().min_w_0().flex().items_center().gap(px(6.)).child(crate::motion::rolling("commit-title", lead.clone() + if working && branch.is_none() { "…" } else { "" }, |title| div().flex_shrink_0().child(title.to_string())));
        let is_capsule = d.is_frost();
        if let (Some(branch), true) = (&branch, is_capsule) {
            label = label.child(div().flex_shrink_0().child("to")).child(sans(div(), &t, 13., 700).min_w_0().truncate().child(if working { format!("{branch}…") } else { branch.clone() }));
        } else if let Some(branch) = branch {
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
        let label = label.when(!trail.is_empty(), |l| l.child(div().flex_shrink_0().child(trail)));
        let shortcut = || sans(div().flex_shrink_0(), &t, 10.0, 500).text_color(text.opacity(0.7));
        let radius = if is_capsule { CAPSULE_HEIGHT / 2. } else { PILLOW_RADIUS };
        let height = if is_capsule { CAPSULE_HEIGHT } else { PILLOW_HEIGHT };
        let spinner = working.then(|| self.spinner_in(14., text));
        let face = div()
            .h(px(height))
            .overflow_hidden()
            .px(px(PILLOW_PADDING))
            .rounded(px(radius))
            .bg(hsla(fill))
            // The shortcut leaves the title its room: where both don't fit
            // it wraps, out of sight.
            .flex()
            .flex_wrap()
            .gap_x(px(INSET_SMALL))
            .text_color(text)
            .child(div().h(px(height)).flex_auto().min_w_0().overflow_hidden().flex().items_center().justify_center().gap(px(INSET_SMALL)).children(spinner).child(label))
            .children((!working).then(|| shortcut().h(px(height)).flex().items_center().child("Ctrl+↩")));
        let face = sans(face, &t, 13.0, d.prominent_button_weight);
        let lip_height = d.control_lip * 1.5;
        let pillow = div()
            .pb(px(lip_height))
            .rounded(px(radius))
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
        let card = self.card().flex_1().min_w_0();
        let chosen = self.chosen_changes();
        if chosen.len() > 1 {
            return card.child(self.several_files(&chosen, cx));
        }
        let files = self.changed_files();
        if files.is_empty() && self.operation().is_none() {
            return card.child(self.no_changes_suggestions(cx));
        }
        let Some(file) = self.repo.changes.selected.as_ref().and_then(|p| files.iter().find(|f| &f.path == p)) else {
            return card;
        };
        let counts = self.repo.snapshot.as_ref().ok().and_then(|s| s.line_counts.get(&file.path)).copied().unwrap_or((0, 0));
        let accessory = match self.resolve_capsule(file, cx) {
            Some(capsule) => capsule,
            None => self.count_pills(counts.0, counts.1).into_any_element(),
        };
        let full = self.repo.path.join(&file.path);
        let open = full.exists().then_some(full);
        let header = self.diff_header(DiffPlace::Changes, (&file.path, file.old_path.as_deref(), file.status.kind()), accessory, open, cx);
        if let Some(blocks) = self.conflict_blocks(&file.path, cx) {
            return card.child(header).child(blocks);
        }
        let staging = match &self.repo.changes.diff.value {
            Some(Ok(diff)) if file.status.kind() != AppFileStatusKind::Conflicted => Some(Staging {
                selection: self.selection_in(&file.path, diff),
                is_enabled: self.can_choose_lines(),
            }),
            _ => None,
        };
        card.child(header).child(self.diff_body(DiffPlace::Changes, staging, cx))
    }
}

/// Each hunk's changed lines, by its header's index.
pub(crate) fn hunk_ranges(diff: &FileDiff) -> HashMap<usize, Vec<usize>> {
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
pub(crate) fn block_ranges(diff: &FileDiff) -> HashMap<usize, Vec<usize>> {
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

/// A file row's height, inset, and the space between its parts: roomy, or
/// Frost's compact.
pub(crate) fn row_height(t: &Theme) -> f32 {
    if t.definition.is_frost() { 30. } else { 38. }
}

pub(crate) fn row_inset(t: &Theme) -> f32 {
    if t.definition.is_frost() { 6. } else { 8. }
}

pub(crate) fn row_spacing(t: &Theme) -> f32 {
    if t.definition.is_frost() { 9. } else { 10. }
}

pub(crate) fn row_name_weight(t: &Theme) -> espalier_theme::Weight {
    if t.definition.is_frost() { 500 } else { 600 }
}

pub(crate) fn checkbox_side(t: &Theme) -> f32 {
    if t.definition.is_frost() { FLAT_CHECKBOX } else { CHECKBOX }
}

/// The key checkbox: an empty box a rim of `line2` around the background
/// with a lip along the bottom; checked or mixed, the accent face on a lip
/// a shade deeper, with the check or the dash in the marks' color.
pub(crate) fn checkbox(t: &Theme, state: Check, enabled: bool) -> Div {
    checkbox_sized(t, state, enabled, checkbox_side(t))
}

pub(crate) fn checkbox_sized(t: &Theme, state: Check, enabled: bool, side: f32) -> Div {
    let theme = *t;
    let is_flat = t.definition.is_frost();
    let mark = crate::motion::changing("checkbox", state, crate::motion::POP, move |state, before| {
        let drawn = |state: Check, scale: f32, opacity: f32| {
            let paint = checkbox_painter(&theme, state, side * scale);
            let inset = side * (1. - scale) / 2.;
            div().absolute().top(px(inset)).left(px(inset)).size(px(side * scale)).opacity(opacity).child(canvas(|_, _, _| {}, move |bounds, _, window, _| paint(bounds, window)).size_full())
        };
        let mark = div().relative().size(px(side));
        let Some((old, at)) = before else { return mark.child(drawn(*state, 1., 1.)) };
        let faded = crate::motion::curve((at * crate::motion::POP.as_secs_f32() / crate::motion::LEAVE.as_secs_f32()).min(1.));
        let scale = if is_flat { 1. } else { crate::motion::pop(at) };
        mark.child(drawn(*old, scale, 1.)).child(drawn(*state, scale, faded))
    });
    let el = div().size(px(side)).flex_shrink_0().child(mark);
    if enabled {
        el.cursor_pointer()
    } else {
        el.opacity(0.45)
    }
}

/// Paints a checkbox `side` wide.
fn checkbox_painter(t: &Theme, state: Check, side: f32) -> impl Fn(Bounds<Pixels>, &mut Window) + 'static {
    let d = t.definition;
    let is_flat = d.is_frost();
    let scale = side / checkbox_side(t);
    let accent = t.c(d.palette.accent);
    let lip = accent.blended(if t.appearance == espalier_theme::Appearance::Dark { 0.45 } else { 0.3 }, Color::hex(0x000000));
    let (rim, face) = match state {
        Check::Off => (t.col(d.line2), t.col(d.background)),
        _ => (hsla(lip), hsla(accent)),
    };
    let marks = t.col(d.palette.marks);
    let radius = if is_flat { d.radii.small } else { CHECKBOX_RADIUS } * scale;
    // A flat box is a 1-point border, or the accent alone.
    let (rim_width, lip_height, mark_width) = if is_flat { (1., 0., FLAT_MARK) } else { (CHECKBOX_RIM, CHECKBOX_LIP, CHECKBOX_MARK) };
    move |bounds: Bounds<Pixels>, window: &mut Window| {
        let o = bounds.origin;
        let s = |v: f32| px(v * scale);
        window.paint_quad(gpui::fill(bounds, rim).corner_radii(px(radius)));
        let (inset, lip_h) = match state {
            Check::Off => (rim_width, lip_height),
            _ => (0.0, lip_height),
        };
        let face_bounds = Bounds::new(
            point(o.x + s(inset), o.y + s(inset)),
            gpui::size(px(side) - s(inset * 2.), px(side) - s(inset * 2. + lip_h)),
        );
        let face_radius = if state == Check::Off { (radius - rim_width * scale).max(1.) } else { radius };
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
        let mut builder = PathBuilder::stroke(px(mark_width * scale)).with_style(gpui::PathStyle::Stroke(gpui::StrokeOptions {
            line_width: mark_width * scale,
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
