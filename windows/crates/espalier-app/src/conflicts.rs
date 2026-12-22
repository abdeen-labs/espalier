// Merging, rebasing, and the conflicts they stop on: the intents, the
// operation panel across the top of Changes, the step that finishes the
// operation in the commit form's place, each conflicted file's state and
// resolution menu, and a conflicted file drawn as blocks with a Use
// <branch>'s Version button on each side. Ported in part from the Mac's
// OperationPanel, OperationSlot, ConflictFileRow and ConflictBlocks.

use std::collections::BTreeSet;
use std::rc::Rc;

use espalier_git::{
    abort_merge, abort_rebase, commit_merge, continue_rebase, is_deletion_conflict, mark_resolved, merge, merge_message, parse_conflicts, rebase,
    resolve_block_in_file, resolve_with_side, undo_resolution, BlockChoice, ConflictBlock, FileEntry, InProgress, OperationResult, Side,
    WorkingDirectoryFile,
};
use espalier_theme::Dynamic;
use gpui::{div, prelude::*, px, uniform_list, AnyElement, Context, Div, SharedString};

use crate::branches::Notice;
use crate::detail::{tint, DIFF_CODE_SIZE, DIFF_LINE_HEIGHT, GUTTER_NUMBER_PADDING, GUTTER_NUMBER_SCALE};
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::style::{hsla, mono, sans, ThemeExt};
use crate::views::{MainWindow, Place};

/// What Changes remembers through an operation: the files that were
/// conflicted, so a file resolved by taking a side still shows as
/// resolved, and the conflicted file's text being shown.
#[derive(Default)]
pub struct ConflictState {
    pub seen: BTreeSet<String>,
    /// The selected conflicted file's text, as read when it was shown.
    pub text: Option<Rc<String>>,
}

/// Where a conflicted file stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileConflict {
    /// Conflict markers left: how many conflicts.
    Markers(usize),
    /// A side deleted it: the user picks a side.
    Manual { deleted_on: Option<String> },
    /// Resolved, by editing or by taking a side (which Undo takes back).
    Resolved { undoable: bool },
}

/// The two sides' names: the current branch's, and the other one's.
pub struct SideNames {
    pub ours: Option<String>,
    pub theirs: Option<String>,
}

impl SideNames {
    pub fn name(&self, side: Side) -> String {
        match side {
            Side::Ours => self.ours.clone().unwrap_or_else(|| "Current".into()),
            Side::Theirs => self.theirs.clone().unwrap_or_else(|| "Incoming".into()),
        }
    }

    /// "Use main's Version", or "Use Current Version" without a branch.
    pub fn version_title(&self, side: Side) -> String {
        match side {
            Side::Ours => self.ours.as_ref().map(|b| format!("Use {b}'s Version")).unwrap_or_else(|| "Use Current Version".into()),
            Side::Theirs => self.theirs.as_ref().map(|b| format!("Use {b}'s Version")).unwrap_or_else(|| "Use Incoming Version".into()),
        }
    }
}

impl MainWindow {
    // MARK: State

    fn operation(&self) -> Option<InProgress> {
        self.snapshot.as_ref().ok().and_then(|s| s.in_progress.clone())
    }

    /// The sides' names: in a merge, the current branch and the branch
    /// merged; in a rebase, the branch rebased onto (git's "ours") and the
    /// branch being rebased.
    pub(crate) fn side_names(&self) -> SideNames {
        let current = self.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone());
        match self.operation() {
            Some(InProgress::Merge { theirs }) => SideNames { ours: current, theirs },
            Some(InProgress::Rebase { onto, branch, .. }) => {
                // Git keeps the base as a commit when it was given a ref: the
                // local branch at that commit names it.
                let onto = onto.map(|onto| {
                    let is_sha = onto.len() >= 7 && onto.chars().all(|c| c.is_ascii_hexdigit());
                    let named = is_sha
                        .then(|| self.snapshot.as_ref().ok()?.branches.iter().find(|b| b.tip.starts_with(&onto)).map(|b| b.name.clone()))
                        .flatten();
                    named.unwrap_or(onto)
                });
                SideNames { ours: onto, theirs: branch }
            }
            _ => SideNames { ours: current, theirs: None },
        }
    }

    /// A side's color: its branch's as the graph draws it, the theme's
    /// conflict color without one.
    fn side_color(&self, side: Side) -> Dynamic {
        let names = self.side_names();
        let d = &self.theme.definition;
        let fallback = if side == Side::Ours { d.conflict_ours } else { d.conflict_theirs };
        let name = if side == Side::Ours { names.ours } else { names.theirs };
        let snapshot = self.snapshot.as_ref().ok();
        match (name, snapshot) {
            (Some(name), Some(s)) if s.status.current_branch.as_deref() == Some(name.as_str()) => d.palette.accent,
            (Some(name), Some(s)) => s.branch_color(&name).unwrap_or(fallback),
            _ => fallback,
        }
    }

    /// Remembers the files conflicted while an operation runs; forgets
    /// them once it's over.
    pub(crate) fn reconcile_conflicts(&mut self) {
        let Ok(s) = self.snapshot.as_ref() else { return };
        let conflicted: Vec<String> = s.status.files.iter().filter(|f| espalier_git::is_conflicted(f)).map(|f| f.path.clone()).collect();
        if s.in_progress.is_none() {
            self.conflicts.seen = conflicted.into_iter().collect();
        } else {
            self.conflicts.seen.extend(conflicted);
            let files: BTreeSet<&String> = s.status.files.iter().map(|f| &f.path).collect();
            self.conflicts.seen.retain(|p| files.contains(p) || s.status.files.is_empty());
        }
    }

    /// The selected file's text, when it's conflicted and has markers.
    pub(crate) fn load_conflict_text(&mut self, file: &WorkingDirectoryFile) {
        self.conflicts.text = None;
        if !espalier_git::is_conflicted(file) {
            return;
        }
        if let Ok(bytes) = std::fs::read(self.path.join(&file.path)) {
            if let Ok(text) = String::from_utf8(bytes) {
                if parse_conflicts(&text).iter().any(|b| matches!(b, ConflictBlock::Conflict { .. })) {
                    self.conflicts.text = Some(Rc::new(text));
                }
            }
        }
    }

    pub(crate) fn file_conflict(&self, file: &WorkingDirectoryFile) -> Option<FileConflict> {
        let s = self.snapshot.as_ref().ok()?;
        if let FileEntry::Conflicted { action, .. } = &file.status {
            if is_deletion_conflict(*action) {
                use espalier_git::UnmergedEntrySummary as U;
                let names = self.side_names();
                let deleted_on = match action {
                    U::DeletedByUs | U::BothDeleted => names.ours,
                    U::DeletedByThem => names.theirs,
                    _ => None,
                };
                return Some(FileConflict::Manual { deleted_on });
            }
            let markers = s.conflict_markers.get(&file.path).copied().unwrap_or(0);
            return Some(if markers > 0 { FileConflict::Markers(markers) } else { FileConflict::Resolved { undoable: false } });
        }
        self.conflicts.seen.contains(&file.path).then_some(FileConflict::Resolved { undoable: s.in_progress.is_some() })
    }

    /// How many of the operation's conflicted files are resolved, of all.
    fn resolved_count(&self) -> (usize, usize) {
        let files = self.snapshot.as_ref().map(|s| s.status.files.clone()).unwrap_or_default();
        let states: Vec<FileConflict> = files.iter().filter_map(|f| self.file_conflict(f)).collect();
        (states.iter().filter(|s| matches!(s, FileConflict::Resolved { .. })).count(), states.len())
    }

    /// The first file still in conflict, for refusing a commit.
    pub(crate) fn unresolved_file(&self) -> Option<String> {
        let files = self.snapshot.as_ref().map(|s| s.status.files.clone()).unwrap_or_default();
        files
            .iter()
            .find(|f| matches!(self.file_conflict(f), Some(FileConflict::Markers(_) | FileConflict::Manual { .. })))
            .map(|f| f.path.clone())
    }

    // MARK: Intents

    pub(crate) fn request_merge(&mut self, branch: String, squash: bool, cx: &mut Context<Self>) {
        let Some(current) = self.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone()) else { return };
        let target = branch.clone();
        let label = if squash { "Squashing and merging" } else { "Merging" };
        self.run(
            label.into(),
            cx,
            move |rt, path, opts| merge(rt, path, &target, squash, opts),
            move |this, result| {
                let conflicted = matches!(result, Ok(OperationResult::Conflicts));
                this.finish_without_cx(
                    result,
                    if squash { format!("Squashed {branch} into {current}.") } else { format!("Merged {branch} into {current}.") },
                    format!("{current} is already up to date with {branch}."),
                );
                if conflicted {
                    // Git's message for the merge commit, or a squash's.
                    let dir = this.snapshot.as_ref().map(|s| s.git_dir.clone()).ok();
                    let message = dir.and_then(|d| {
                        merge_message(&d).or_else(|| std::fs::read_to_string(d.join("SQUASH_MSG")).ok().map(|m| first_paragraph(&m)))
                    });
                    this.pending_message = message.or_else(|| Some(format!("Merge branch '{branch}' into {current}")));
                }
            },
        );
    }

    /// The same as `finish`, from a `run` callback without a context.
    fn finish_without_cx(&mut self, result: Result<OperationResult, espalier_git::GitError>, done: String, up_to_date: String) {
        match result {
            Ok(OperationResult::Completed) => {
                self.place = Place::History;
                self.notice = Some(Notice { message: done, is_error: false });
            }
            Ok(OperationResult::AlreadyUpToDate) => self.notice = Some(Notice { message: up_to_date, is_error: false }),
            Ok(OperationResult::Conflicts) => {
                self.place = Place::Changes;
                self.notice = None;
            }
            Err(error) => self.notice = Some(Notice { message: crate::branches::describe_branch_error(&error), is_error: true }),
        }
    }

    /// Asks before rebasing onto the branch `reference` names in full: it
    /// rewrites the current branch's commits.
    pub(crate) fn request_rebase(&mut self, reference: String, onto: String, cx: &mut Context<Self>) {
        let Some(current) = self.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone()) else { return };
        let pushed = self.snapshot.as_ref().ok().and_then(|s| s.branches.iter().find(|b| b.is_current).map(|b| b.upstream.is_some())).unwrap_or(false);
        let mut message = format!("The commits on {current} that aren't on {onto} will be replayed on top of {onto}.");
        if pushed {
            message.push_str(" You'll need to force push afterward.");
        }
        self.sheet = Some(crate::branches::Sheet::Confirm {
            title: format!("Rebase {current}?"),
            message,
            button: "Rebase".into(),
            action: crate::discarding::Confirmed::Rebase { onto: reference, name: onto },
        });
        cx.notify();
    }

    pub(crate) fn start_rebase(&mut self, target: String, onto: String, cx: &mut Context<Self>) {
        let Some(current) = self.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone()) else { return };
        self.begin_rewrite();
        self.run(
            "Rebasing".into(),
            cx,
            move |rt, path, opts| rebase(rt, path, &target, opts),
            move |this, result| {
                this.finish_without_cx(result, format!("Rebased {current} onto {onto}."), format!("{current} is already up to date with {onto}."));
            },
        );
    }

    pub(crate) fn abort_operation(&mut self, cx: &mut Context<Self>) {
        let Some(operation) = self.operation() else { return };
        let name = operation.name();
        self.run(
            format!("Aborting {}", name.to_lowercase()),
            cx,
            move |rt, path, opts| match operation {
                InProgress::Rebase { .. } => abort_rebase(rt, path, opts),
                InProgress::CherryPick | InProgress::Revert => espalier_git::abort_sequencer(rt, path, opts),
                InProgress::Merge { .. } => abort_merge(rt, path, opts),
            },
            move |this, result| {
                if let Err(error) = result {
                    this.notice = Some(Notice { message: crate::branches::describe_branch_error(&error), is_error: true });
                }
                this.conflicts.seen.clear();
                this.pending_message = Some(String::new());
            },
        );
    }

    /// Commits the merge, or continues the rebase.
    pub(crate) fn continue_operation(&mut self, cx: &mut Context<Self>) {
        let Some(operation) = self.operation() else { return };
        if let Some(path) = self.unresolved_file() {
            self.changes.error = Some(format!("Resolve the conflicts in {path} first."));
            cx.notify();
            return;
        }
        match operation {
            InProgress::CherryPick | InProgress::Revert => {
                let name = operation.name();
                self.run(
                    format!("Continuing {}", name.to_lowercase()),
                    cx,
                    move |rt, path, opts| espalier_git::continue_sequencer(rt, path, opts),
                    move |this, result| this.finish_without_cx(result, format!("{name} finished."), String::new()),
                );
            }
            InProgress::Rebase { branch, onto, .. } => {
                self.run(
                    "Continuing rebase".into(),
                    cx,
                    move |rt, path, opts| continue_rebase(rt, path, opts),
                    move |this, result| {
                        let branch = branch.unwrap_or_else(|| "The branch".into());
                        let onto = onto.unwrap_or_default();
                        this.finish_without_cx(result, format!("Rebased {branch} onto {onto}."), String::new());
                    },
                );
            }
            _ => {
                let summary = self.changes.summary.read(cx).text().trim().to_string();
                let description = self.changes.description.read(cx).text().trim().to_string();
                if summary.is_empty() {
                    self.changes.error = Some("Enter a summary to commit".into());
                    cx.notify();
                    return;
                }
                let message = if description.is_empty() { summary } else { format!("{summary}\n\n{description}") };
                self.run(
                    "Committing merge".into(),
                    cx,
                    move |rt, path, opts| commit_merge(rt, path, &message, opts),
                    move |this, result| match result {
                        Ok(()) => {
                            this.conflicts.seen.clear();
                            this.pending_message = Some(String::new());
                        }
                        Err(error) => this.notice = Some(Notice { message: crate::branches::describe_branch_error(&error), is_error: true }),
                    },
                );
            }
        }
    }

    pub(crate) fn use_side(&mut self, file_path: String, side: Side, cx: &mut Context<Self>) {
        let Some(file) = self.snapshot.as_ref().ok().and_then(|s| s.status.files.iter().find(|f| f.path == file_path).cloned()) else { return };
        self.run(
            "Resolving".into(),
            cx,
            move |rt, path, opts| resolve_with_side(rt, path, &file, side, opts),
            |this, result| this.report(result),
        );
    }

    pub(crate) fn mark_file_resolved(&mut self, file_path: String, cx: &mut Context<Self>) {
        self.run(
            "Resolving".into(),
            cx,
            move |rt, path, opts| mark_resolved(rt, path, &file_path, opts),
            |this, result| this.report(result),
        );
    }

    pub(crate) fn undo_side(&mut self, file_path: String, cx: &mut Context<Self>) {
        self.run(
            "Undoing".into(),
            cx,
            move |rt, path, opts| undo_resolution(rt, path, &file_path, opts),
            |this, result| this.report(result),
        );
    }

    /// Settles one conflict of the shown file with a side, as long as the
    /// file is still the text that was shown.
    pub(crate) fn resolve_block(&mut self, file_path: String, index: usize, choice: BlockChoice, cx: &mut Context<Self>) {
        let Some(text) = self.conflicts.text.as_ref().map(|t| t.to_string()) else { return };
        self.run(
            "Resolving".into(),
            cx,
            move |_, path, _| resolve_block_in_file(path, &file_path, &text, index, choice),
            |this, result| this.report(result),
        );
    }

    fn report<T>(&mut self, result: Result<T, espalier_git::GitError>) {
        if let Err(error) = result {
            self.notice = Some(Notice { message: crate::branches::describe_branch_error(&error), is_error: true });
        }
    }

    /// The menu of a conflicted file: its sides, Mark as Resolved, Undo,
    /// and where to open it.
    pub(crate) fn conflict_menu(&self, file: &WorkingDirectoryFile) -> Vec<MenuEntry> {
        let names = self.side_names();
        let full = self.path.join(file.path.replace('/', "\\"));
        let mut entries = Vec::new();
        match self.file_conflict(file) {
            Some(FileConflict::Markers(_) | FileConflict::Manual { .. }) => {
                entries.push(MenuEntry::item(names.version_title(Side::Ours), MenuAction::UseSide { path: file.path.clone(), side: Side::Ours }));
                entries.push(MenuEntry::item(names.version_title(Side::Theirs), MenuAction::UseSide { path: file.path.clone(), side: Side::Theirs }));
                if matches!(self.file_conflict(file), Some(FileConflict::Markers(_))) {
                    entries.push(MenuEntry::item("Mark as Resolved", MenuAction::MarkResolved(file.path.clone())));
                }
            }
            Some(FileConflict::Resolved { undoable: true }) => entries.push(MenuEntry::item("Undo", MenuAction::UndoSide(file.path.clone()))),
            _ => {}
        }
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::item("Open with Default App", MenuAction::OpenFile(full.clone())));
        entries.push(MenuEntry::item("Show in Explorer", MenuAction::ShowInExplorer(full)));
        entries
    }

    // MARK: Drawing

    /// A conflicted file's state at the end of its row: "2 conflicts",
    /// "Manual conflict", "No conflicts remaining".
    pub(crate) fn conflict_status(&self, conflict: &FileConflict) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let (text, color) = match conflict {
            FileConflict::Markers(1) => ("1 conflict".to_string(), d.modified),
            FileConflict::Markers(n) => (format!("{n} conflicts"), d.modified),
            FileConflict::Manual { deleted_on: Some(branch) } => (format!("File does not exist on {branch}."), d.modified),
            FileConflict::Manual { deleted_on: None } => ("Manual conflict".to_string(), d.modified),
            FileConflict::Resolved { .. } => ("No conflicts remaining".to_string(), d.add),
        };
        sans(div().flex_shrink_0().ml(px(8.)), &t, 12.0, 500).text_color(t.col(color)).child(text)
    }

    /// The bar across the top of Changes while an operation waits.
    pub(crate) fn operation_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let operation = self.operation();
        let (resolved, total) = self.resolved_count();
        if operation.is_none() && total == 0 {
            return None;
        }
        let t = self.theme;
        let d = &t.definition;
        let title = match &operation {
            Some(op) => format!("{} in progress", op.name()),
            None => "Resolve conflicts".to_string(),
        };
        let mut subtitle = match (&operation, total) {
            (_, 0) => "No conflicts to resolve".to_string(),
            (_, n) if resolved == n => "All conflicts resolved".to_string(),
            (_, n) => format!("{resolved} of {n} {} resolved", if n == 1 { "file" } else { "files" }),
        };
        if let Some(InProgress::Rebase { step: Some((at, of)), .. }) = &operation {
            subtitle = format!("Commit {at} of {of} · {subtitle}");
        }
        let tone = if total > 0 && resolved < total { d.modified } else { d.palette.accent };
        let busy = self.busy.is_some();
        let abort = operation.as_ref().map(|op| {
            div()
                .id("abort-operation")
                .h(px(24.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded_full()
                .bg(t.col(d.quiet_control))
                .shadow(crate::style::card_shadow(&t))
                .when(busy, |b| b.opacity(0.45))
                .when(!busy, |b| b.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.abort_operation(cx))))
                .child(sans(div(), &t, 12.0, 500).text_color(t.col(d.text)).child(format!("Abort {}", op.name())))
        });
        Some(
            div()
                .mx(px(10.))
                .mt(px(10.))
                .pl(px(10.))
                .pr(px(10.))
                .py(px(9.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(d.radii.card))
                .bg(hsla(t.c(tone.at_alpha(0.14, 0.22))))
                .child(icon(if total > 0 && resolved < total { Icon::Merge } else { Icon::Check }, 15., t.col(tone)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(sans(div().truncate(), &t, 13.0, 700).text_color(t.col(d.text)).child(title))
                        .child(sans(div(), &t, 11.5, 400).text_color(t.col(d.text2)).child(subtitle)),
                )
                .children(abort)
                .into_any_element(),
        )
    }

    /// The step that finishes the operation, in the commit form's place:
    /// a merge's message and Commit Merge, or Continue Rebase.
    pub(crate) fn operation_slot(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let operation = self.operation()?;
        if matches!(operation, InProgress::Merge { .. }) {
            return None;
        }
        let t = self.theme;
        let ready = self.unresolved_file().is_none() && self.busy.is_none();
        let untracked = self
            .snapshot
            .as_ref()
            .is_ok_and(|s| s.status.files.iter().any(|f| f.status.kind() == espalier_git::AppFileStatusKind::Untracked));
        let label = format!("Continue {}", operation.name());
        let mut column = div().flex_shrink_0().flex().flex_col().gap(px(8.)).px(px(12.)).pb(px(12.)).pt(px(4.)).child(
            self.pillow(label, None, self.busy.is_some(), ready)
                .id("continue-operation")
                .on_click(cx.listener(|this, _, _, cx| this.continue_operation(cx))),
        );
        if ready && untracked {
            column = column.child(
                sans(div().flex().justify_center(), &t, 11.5, 400).text_color(t.col(t.definition.text3)).child("Untracked files will be excluded"),
            );
        }
        if let Some(error) = &self.changes.error {
            column = column.child(sans(div(), &t, 12.0, 500).text_color(t.col(t.definition.delete)).child(error.clone()));
        }
        Some(column.into_any_element())
    }

    /// A conflicted file drawn as blocks: the lines both sides agree on,
    /// then each side of each conflict under a header in its branch's
    /// color with its Use <branch>'s Version button.
    pub(crate) fn conflict_blocks(&self, file_path: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(text) = self.conflicts.text.clone() else {
            // A side deleted the file: there's no text to merge, only a
            // version to pick.
            let file = self.snapshot.as_ref().ok()?.status.files.iter().find(|f| f.path == file_path)?.clone();
            let Some(FileConflict::Manual { .. }) = self.file_conflict(&file) else { return None };
            let t = self.theme;
            let names = self.side_names();
            let (deleted, kept) = match &file.status {
                FileEntry::Conflicted { action: espalier_git::UnmergedEntrySummary::DeletedByUs, .. } => (Side::Ours, Side::Theirs),
                _ => (Side::Theirs, Side::Ours),
            };
            let message = format!(
                "{} deleted this file and {} changed it. Choose a version with Resolve.",
                names.name(deleted),
                names.name(kept)
            );
            return Some(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(40.))
                    .child(sans(div(), &t, 13.0, 400).text_color(t.col(t.definition.text2)).child(message))
                    .into_any_element(),
            );
        };
        let names = self.side_names();
        let ours = self.side_color(Side::Ours);
        let theirs = self.side_color(Side::Theirs);
        let rows = Rc::new(block_rows(&text, &names));
        let count = rows.len();
        let digits = rows.iter().filter_map(|r| if let BlockRow::Line { number, .. } = r { Some(*number) } else { None }).max().unwrap_or(0);
        let number_width = digits.to_string().len().max(2) as f32 * DIFF_CODE_SIZE * GUTTER_NUMBER_SCALE * 0.62 + GUTTER_NUMBER_PADDING * 2.0;
        let path = file_path.to_string();
        let list = uniform_list(
            "conflict-blocks",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let t = this.theme;
                let d = &t.definition;
                range
                    .map(|ix| match &rows[ix] {
                        BlockRow::Header { side, name, index, title } => {
                            let color = match side {
                                Some(Side::Ours) => ours,
                                Some(Side::Theirs) => theirs,
                                None => d.text3,
                            };
                            let mut header = div()
                                .h(px(DIFF_LINE_HEIGHT))
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .pl(px(number_width + 8.))
                                .pr(px(10.))
                                .bg(tint(&t, color, (0.15, 0.2)))
                                .child(sans(div(), &t, 11.5, 700).text_color(t.col(color)).child(name.clone()));
                            if let (Some(side), Some(title)) = (side, title) {
                                let (path, index, side) = (path.clone(), *index, *side);
                                let menu_path = path.clone();
                                header = header.child(div().flex_1()).child(
                                    div()
                                        .id(SharedString::from(format!("use-{index}-{side:?}")))
                                        .h(px(16.))
                                        .px(px(8.))
                                        .flex()
                                        .items_center()
                                        .rounded_full()
                                        .bg(t.col(color))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let choice = if side == Side::Ours { BlockChoice::Ours } else { BlockChoice::Theirs };
                                            this.resolve_block(path.clone(), index, choice, cx);
                                        }))
                                        .on_mouse_down(gpui::MouseButton::Right, {
                                            let path = menu_path;
                                            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                                let names = this.side_names();
                                                let item = |title: String, choice| MenuEntry::item(title, MenuAction::ResolveBlock { path: path.clone(), index, choice });
                                                let entries = vec![
                                                    item(names.version_title(Side::Ours), BlockChoice::Ours),
                                                    item(names.version_title(Side::Theirs), BlockChoice::Theirs),
                                                    item(format!("Use Both, {} First", names.name(Side::Ours)), BlockChoice::Both),
                                                ];
                                                this.open_menu(event.position, entries, cx);
                                            })
                                        })
                                        .child(sans(div(), &t, 10.5, 600).text_color(gpui::white()).child(title.clone())),
                                );
                            }
                            header.into_any_element()
                        }
                        BlockRow::Line { number, text, side } => {
                            let band = side.map(|s| tint(&t, if s == Side::Ours { ours } else { theirs }, (0.08, 0.1)));
                            mono(div(), &t, DIFF_CODE_SIZE, 400)
                                .h(px(DIFF_LINE_HEIGHT))
                                .w_full()
                                .flex()
                                .items_center()
                                .when_some(band, |row, band| row.bg(band))
                                .child(
                                    mono(div(), &t, DIFF_CODE_SIZE * GUTTER_NUMBER_SCALE, 400)
                                        .w(px(number_width))
                                        .flex_shrink_0()
                                        .flex()
                                        .justify_end()
                                        .px(px(GUTTER_NUMBER_PADDING))
                                        .text_color(t.col(d.text3))
                                        .child(number.to_string()),
                                )
                                .child(div().pl(px(8.)).whitespace_nowrap().text_color(t.col(d.text)).child(text.clone()))
                                .into_any_element()
                        }
                    })
                    .collect()
            }),
        )
        .flex_1();
        Some(div().flex_1().min_h_0().flex().flex_col().child(list).into_any_element())
    }

    /// The resolution button at the end of a conflicted file's diff header.
    pub(crate) fn resolve_capsule(&self, file: &WorkingDirectoryFile, cx: &mut Context<Self>) -> Option<AnyElement> {
        let conflict = self.file_conflict(file)?;
        let t = self.theme;
        let d = &t.definition;
        let label = match conflict {
            FileConflict::Resolved { undoable: false } => return Some(self.conflict_status(&conflict).into_any_element()),
            FileConflict::Resolved { undoable: true } => "Undo",
            _ => "Resolve",
        };
        let entries = self.conflict_menu(file);
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(self.conflict_status(&conflict))
                .child(
                    div()
                        .id("resolve-file")
                        .h(px(24.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .rounded_full()
                        .bg(t.col(d.quiet_control))
                        .shadow(crate::style::card_shadow(&t))
                        .cursor_pointer()
                        .on_mouse_down(gpui::MouseButton::Left, {
                            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                // A pull-down: the menu opens under the button.
                                let below = gpui::point(event.position.x - px(40.), event.position.y + px(16.));
                                this.open_menu(below, entries.clone(), cx);
                            })
                        })
                        .child(sans(div(), &t, 12.0, 500).text_color(t.col(d.text)).child(label))
                        .child(icon(Icon::ChevronDown, 11., t.col(d.text2))),
                )
                .into_any_element(),
        )
    }
}

/// A row of a conflicted file drawn as blocks.
enum BlockRow {
    /// A side's header: its name, the conflict's index, and its button.
    Header { side: Option<Side>, name: String, index: usize, title: Option<String> },
    Line { number: usize, text: SharedString, side: Option<Side> },
}

fn block_rows(text: &str, names: &SideNames) -> Vec<BlockRow> {
    let mut rows = Vec::new();
    let mut number = 0;
    let mut index = 0;
    let push_lines = |rows: &mut Vec<BlockRow>, lines: &[String], side: Option<Side>, number: &mut usize| {
        for line in lines {
            *number += 1;
            rows.push(BlockRow::Line { number: *number, text: line.trim_end_matches(['\n', '\r']).replace('\t', "    ").into(), side });
        }
    };
    for block in parse_conflicts(text) {
        match block {
            ConflictBlock::Common(lines) => push_lines(&mut rows, &lines, None, &mut number),
            ConflictBlock::Conflict { ours, base, theirs, .. } => {
                // The markers' lines count, so numbers match the file's.
                number += 1;
                rows.push(BlockRow::Header { side: Some(Side::Ours), name: names.name(Side::Ours), index, title: Some(names.version_title(Side::Ours)) });
                push_lines(&mut rows, &ours, Some(Side::Ours), &mut number);
                if let Some(base) = base {
                    number += 1;
                    rows.push(BlockRow::Header { side: None, name: "Base".into(), index, title: None });
                    push_lines(&mut rows, &base, None, &mut number);
                }
                number += 1;
                rows.push(BlockRow::Header { side: Some(Side::Theirs), name: names.name(Side::Theirs), index, title: Some(names.version_title(Side::Theirs)) });
                push_lines(&mut rows, &theirs, Some(Side::Theirs), &mut number);
                number += 1;
                index += 1;
            }
        }
    }
    rows
}

/// A squash's prepared message is long: its first paragraph names it.
fn first_paragraph(message: &str) -> String {
    message.split("\n\n").next().unwrap_or("").trim().to_string()
}
