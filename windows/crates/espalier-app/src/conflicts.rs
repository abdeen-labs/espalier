// Merging, rebasing, and the conflicts they stop on: the intents, the
// operation panel across the top of Changes, the step that finishes the
// operation in the commit form's place, each conflicted file's state and
// resolution menu, and a conflicted file drawn as blocks with a Use
// <branch>'s Version button on each side. Ported in part from the Mac's
// OperationPanel, OperationSlot, ConflictFileRow and ConflictBlocks.

use crate::motion::Washed;
use std::collections::BTreeSet;
use std::rc::Rc;

use espalier_git::{
    abort_merge, abort_rebase, commit_merge, continue_rebase, is_deletion_conflict, mark_resolved, merge, merge_message, parse_conflicts,
    resolve_block_in_file, resolve_with_side, undo_resolution, BlockChoice, ConflictBlock, FileEntry, InProgress, OperationResult, Side,
    WorkingDirectoryFile,
};
use espalier_theme::{metrics, text_style, Dynamic};
use gpui::{div, prelude::*, px, uniform_list, AnyElement, Context, Div, SharedString};

use crate::branches::Notice;
use crate::detail::{tint, code_size, line_height};
use crate::diff_view::{NUMBER_PADDING, NUMBER_SCALE};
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
    /// Conflicts were resolved since the operation began, in this commit
    /// or one before it.
    pub has_resolved: bool,
    /// HEAD of the merge whose message the composer was given.
    pub(crate) message_for: Option<Option<String>>,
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

const STATUS_BAR_HEIGHT: f32 = 56.;

impl MainWindow {
    // MARK: State

    pub(crate) fn operation(&self) -> Option<InProgress> {
        self.repo.snapshot.as_ref().ok().and_then(|s| s.in_progress.clone())
    }

    /// The sides' names: in a merge, the current branch and the branch
    /// merged; in a rebase, the branch rebased onto (git's "ours") and the
    /// branch being rebased.
    pub(crate) fn side_names(&self) -> SideNames {
        let current = self.repo.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone());
        match self.operation() {
            Some(InProgress::Merge { theirs }) => SideNames { ours: current, theirs },
            Some(InProgress::Rebase { onto, branch, .. }) => {
                // Git keeps the base as a commit when it was given a ref: the
                // local branch at that commit names it.
                let onto = onto.map(|onto| {
                    let is_sha = onto.len() >= 7 && onto.chars().all(|c| c.is_ascii_hexdigit());
                    let named = is_sha
                        .then(|| self.repo.snapshot.as_ref().ok()?.branches.iter().find(|b| b.tip.starts_with(&onto)).map(|b| b.name.clone()))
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
        let snapshot = self.repo.snapshot.as_ref().ok();
        match (name, snapshot) {
            (Some(name), Some(s)) if s.status.current_branch.as_deref() == Some(name.as_str()) => d.palette.accent,
            (Some(name), Some(s)) => s.branch_color(&name).unwrap_or(fallback),
            _ => fallback,
        }
    }

    /// Remembers the files conflicted while an operation runs; forgets
    /// them once it's over.
    pub(crate) fn reconcile_conflicts(&mut self) {
        let Ok(s) = self.repo.snapshot.as_ref() else { return };
        let conflicted: Vec<String> = s.status.files.iter().filter(|f| espalier_git::is_conflicted(f)).map(|f| f.path.clone()).collect();
        if s.in_progress.is_none() {
            self.repo.conflicts.seen = conflicted.into_iter().collect();
            self.repo.conflicts.has_resolved = false;
        } else {
            self.repo.conflicts.has_resolved |= self.repo.conflicts.seen.iter().any(|p| !conflicted.contains(p));
            self.repo.conflicts.seen.extend(conflicted);
            let files: BTreeSet<&String> = s.status.files.iter().map(|f| &f.path).collect();
            self.repo.conflicts.seen.retain(|p| files.contains(p) || s.status.files.is_empty());
        }
    }

    /// The selected file's text, when it's conflicted and has markers.
    pub(crate) fn load_conflict_text(&mut self, file: &WorkingDirectoryFile) {
        self.repo.conflicts.text = None;
        if !espalier_git::is_conflicted(file) {
            return;
        }
        if let Ok(bytes) = std::fs::read(self.repo.path.join(&file.path)) {
            if let Ok(text) = String::from_utf8(bytes) {
                if parse_conflicts(&text).iter().any(|b| matches!(b, ConflictBlock::Conflict { .. })) {
                    self.repo.conflicts.text = Some(Rc::new(text));
                }
            }
        }
    }

    pub(crate) fn file_conflict(&self, file: &WorkingDirectoryFile) -> Option<FileConflict> {
        let s = self.repo.snapshot.as_ref().ok()?;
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
            if s.unmergeable.contains(&file.path) {
                return Some(FileConflict::Manual { deleted_on: None });
            }
            let markers = s.conflict_markers.get(&file.path).copied().unwrap_or(0);
            return Some(if markers > 0 { FileConflict::Markers(markers) } else { FileConflict::Resolved { undoable: false } });
        }
        self.repo.conflicts.seen.contains(&file.path).then_some(FileConflict::Resolved { undoable: s.in_progress.is_some() })
    }

    /// How many of the operation's conflicted files are resolved, of all.
    fn resolved_count(&self) -> (usize, usize) {
        let files = self.repo.snapshot.as_ref().map(|s| s.status.files.clone()).unwrap_or_default();
        let states: Vec<FileConflict> = files.iter().filter_map(|f| self.file_conflict(f)).collect();
        (states.iter().filter(|s| matches!(s, FileConflict::Resolved { .. })).count(), states.len())
    }

    /// The first file still in conflict, for refusing a commit.
    pub(crate) fn unresolved_file(&self) -> Option<String> {
        let files = self.repo.snapshot.as_ref().map(|s| s.status.files.clone()).unwrap_or_default();
        self.unresolved_among(&files).into_iter().next()
    }

    /// The files among these with conflicts left.
    pub(crate) fn unresolved_among(&self, files: &[espalier_git::WorkingDirectoryFile]) -> Vec<String> {
        files
            .iter()
            .filter(|f| matches!(self.file_conflict(f), Some(FileConflict::Markers(_) | FileConflict::Manual { .. })))
            .map(|f| f.path.clone())
            .collect()
    }

    // MARK: Intents

    pub(crate) fn request_merge(&mut self, branch: String, squash: bool, cx: &mut Context<Self>) {
        let Some(current) = self.repo.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone()) else { return };
        let target = branch.clone();
        let label = if squash { "Squashing and merging" } else { "Merging" };
        self.run(
            label.into(),
            cx,
            move |rt, path, opts| merge(rt, path, &target, squash, opts),
            move |this, result| {
                let conflicted = matches!(result, Ok(OperationResult::Conflicts));
                if let Err(error) = &result {
                    let again = branch.clone();
                    return this.fail(error, Some(Rc::new(move |this: &mut Self, cx: &mut Context<Self>| this.request_merge(again.clone(), squash, cx))));
                }
                this.finish_without_cx(
                    result,
                    if squash { format!("Merged {branch} into {current}") } else { format!("Merged {branch} into {current}") },
                    format!("{current} is already up to date with {branch}"),
                );
                if conflicted {
                    // Git's message for the merge commit, or a squash's.
                    let dir = this.repo.snapshot.as_ref().map(|s| s.git_dir.clone()).ok();
                    let message = dir.and_then(|d| {
                        merge_message(&d).or_else(|| std::fs::read_to_string(d.join("SQUASH_MSG")).ok().map(|m| first_paragraph(&m)))
                    });
                    this.repo.pending_message = message.or_else(|| Some(format!("Merge branch '{branch}' into {current}")));
                }
            },
        );
    }

    /// The same as `finish`, from a `run` callback without a context.
    pub(crate) fn finish_without_cx(&mut self, result: Result<OperationResult, espalier_git::GitError>, done: String, up_to_date: String) {
        match result {
            Ok(OperationResult::Completed) => {
                self.repo.place = Place::History;
                self.repo.notice = Some(Notice::done(done));
            }
            Ok(OperationResult::AlreadyUpToDate) => self.repo.notice = Some(Notice::done(up_to_date)),
            Ok(OperationResult::Conflicts) => {
                self.repo.place = Place::Changes;
                self.repo.notice = None;
            }
            Err(error) => self.fail(&error, None),
        }
    }

    /// Aborts the operation, once asked about the conflicts already
    /// resolved in it.
    pub(crate) fn abort_operation(&mut self, cx: &mut Context<Self>) {
        let Some(operation) = self.operation() else { return };
        if !self.repo.conflicts.has_resolved && self.resolved_count().0 == 0 {
            return self.abort_operation_now(cx);
        }
        let name = operation.name();
        self.ask(crate::branches::Question {
            title: format!("Abort {name}?"),
            message: format!("Your branch goes back to how it was before the {}, and the conflicts you've resolved are discarded.", name.to_lowercase()),
            button: format!("Abort {name}"),
            action: crate::discarding::Confirmed::AbortOperation,
        }, cx);
    }

    pub(crate) fn abort_operation_now(&mut self, cx: &mut Context<Self>) {
        let Some(operation) = self.operation() else { return };
        let name = operation.name();
        let stopped = self.stopped_operation();
        self.run(
            format!("Aborting {}", name.to_lowercase()),
            cx,
            move |rt, path, opts| match operation {
                InProgress::Rebase { .. } => abort_rebase(rt, path, opts),
                InProgress::CherryPick | InProgress::Revert => {
                    espalier_git::abort_sequencer(rt, path, opts)?;
                    // A cherry-pick goes back to the branch it began on.
                    if let Some(stopped) = &stopped {
                        espalier_git::go_back(rt, path, &stopped.operation, opts);
                    }
                    Ok(())
                }
                InProgress::Merge { .. } => abort_merge(rt, path, opts),
            },
            move |this, result| {
                if let Err(error) = result {
                    this.fail(&error, None);
                }
                this.repo.conflicts.seen.clear();
                this.repo.pending_message = Some(String::new());
            },
        );
    }

    /// Commits the merge, or continues the rebase.
    pub(crate) fn continue_operation(&mut self, cx: &mut Context<Self>) {
        let Some(operation) = self.operation() else { return };
        if let Some(path) = self.unresolved_file() {
            self.repo.changes.error = Some(format!("Resolve the conflicts in {path} first."));
            cx.notify();
            return;
        }
        if let Some(stopped) = self.stopped_operation().filter(|_| !matches!(operation, InProgress::Merge { .. })) {
            let (started, message) = (stopped.operation, stopped.done);
            let is_rebase = matches!(operation, InProgress::Rebase { .. });
            return self.run(
                format!("Continuing {}", started.kind.title().to_lowercase()),
                cx,
                move |rt, path, opts| {
                    espalier_git::continue_undoable(rt, path, started, opts, || if is_rebase { continue_rebase(rt, path, opts) } else { espalier_git::continue_sequencer(rt, path, opts) })
                },
                move |this, result| this.finish_undoable(result, message),
            );
        }
        match operation {
            InProgress::CherryPick | InProgress::Revert => {
                let name = operation.name();
                self.run(
                    format!("Continuing {}", name.to_lowercase()),
                    cx,
                    move |rt, path, opts| espalier_git::continue_sequencer(rt, path, opts),
                    move |this, result| this.finish_without_cx(result, if name == "Revert" { "Finished reverting.".into() } else { format!("{name} finished.") }, String::new()),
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
                        this.finish_without_cx(result, format!("Rebased {branch} onto {onto}"), String::new());
                    },
                );
            }
            _ => {
                let summary = self.repo.changes.summary.read(cx).text().trim().to_string();
                let description = self.repo.changes.description.read(cx).text().trim().to_string();
                if summary.is_empty() {
                    self.repo.changes.error = Some("Enter a summary to commit".into());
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
                            this.repo.conflicts.seen.clear();
                            this.repo.pending_message = Some(String::new());
                        }
                        Err(error) => this.fail(&error, None),
                    },
                );
            }
        }
    }

    pub(crate) fn use_side(&mut self, file_path: String, side: Side, cx: &mut Context<Self>) {
        let Some(file) = self.repo.snapshot.as_ref().ok().and_then(|s| s.status.files.iter().find(|f| f.path == file_path).cloned()) else { return };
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
        let Some(text) = self.repo.conflicts.text.as_ref().map(|t| t.to_string()) else { return };
        self.run(
            "Resolving".into(),
            cx,
            move |_, path, _| resolve_block_in_file(path, &file_path, &text, index, choice),
            |this, result| this.report(result),
        );
    }

    fn report<T>(&mut self, result: Result<T, espalier_git::GitError>) {
        if let Err(error) = result {
            self.fail(&error, None);
        }
    }

    /// Whether an operation is in progress, with a branch on each side.
    fn has_sides(&self) -> bool {
        self.repo.snapshot.as_ref().is_ok_and(|s| s.in_progress.is_some())
    }

    /// The menu of a conflicted file: its sides, Mark as Resolved, Undo,
    /// and where to open it.
    /// A conflicted file's menu; None for one without conflicts.
    pub(crate) fn conflict_entries(&self, path: &str) -> Option<Vec<MenuEntry>> {
        let files = self.changed_files();
        let file = files.iter().find(|f| f.path == path)?;
        self.file_conflict(file).is_some().then(|| self.conflict_menu(file))
    }

    pub(crate) fn conflict_menu(&self, file: &WorkingDirectoryFile) -> Vec<MenuEntry> {
        let names = self.side_names();
        let full = self.repo.path.join(file.path.replace('/', "\\"));
        let mut entries = Vec::new();
        match self.file_conflict(file) {
            Some(FileConflict::Markers(_) | FileConflict::Manual { .. }) => {
                // A stash's restore has no sides to pick.
                if self.has_sides() {
                    for side in [Side::Ours, Side::Theirs] {
                        entries.push(MenuEntry::item(names.version_title(side), MenuAction::UseSide { path: file.path.clone(), side }));
                    }
                }
                // A file without markers may have been merged in another app.
                let is_deletion = matches!(&file.status, FileEntry::Conflicted { action, .. } if is_deletion_conflict(*action));
                if !is_deletion {
                    entries.push(MenuEntry::item("Mark as Resolved", MenuAction::MarkResolved(file.path.clone())));
                }
            }
            Some(FileConflict::Resolved { undoable: true }) => entries.push(MenuEntry::item("Undo", MenuAction::UndoSide(file.path.clone()))),
            _ => {}
        }
        if !entries.is_empty() {
            entries.push(MenuEntry::Separator);
        }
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

    /// Puts git's message for a merge in the empty composer, once: the
    /// merge may have started outside the app.
    pub(crate) fn follow_merge_message(&mut self, cx: &mut Context<Self>) {
        let merge = self.repo.snapshot.as_ref().ok().filter(|s| matches!(s.in_progress, Some(InProgress::Merge { .. })));
        let merge = merge.map(|s| (s.status.current_tip.clone(), s.git_dir.clone()));
        let tip = merge.as_ref().map(|(tip, _)| tip.clone());
        if self.repo.conflicts.message_for == tip {
            return;
        }
        self.repo.conflicts.message_for = tip;
        let is_empty = self.repo.changes.summary.read(cx).text().is_empty() && self.repo.changes.description.read(cx).text().is_empty();
        if let (Some((_, dir)), None, true) = (merge, &self.repo.pending_message, is_empty) {
            self.repo.pending_message = merge_message(&dir);
        }
    }

    /// The bar across the top of Changes while an operation waits on the
    /// user: what's left, Resolve with AI, Abort, and the step that
    /// finishes it (OperationPanel, StatusBar).
    pub(crate) fn operation_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let operation = self.operation();
        let (resolved, total) = self.resolved_count();
        if operation.is_none() && total == 0 {
            return None;
        }
        let t = self.theme;
        let d = &t.definition;
        let is_resolved = resolved == total;
        let restore = self.conflicted_restore().filter(|_| operation.is_none());
        let title = match &operation {
            _ if total == 0 => "No conflicts to resolve".to_string(),
            _ if is_resolved => "All conflicts resolved".to_string(),
            Some(op) => format!("Resolve conflicts before {}", op.name()),
            None => "Resolve conflicts".to_string(),
        };
        let mut parts = Vec::new();
        if let Some(InProgress::Rebase { step: Some((at, of)), .. }) = &operation {
            if *of > 1 {
                parts.push(format!("Stopped at commit {at} of {of}"));
            }
        }
        match (resolved, total) {
            _ if is_resolved => {}
            _ if restore.is_some() => {
                let stash = restore.and_then(|r| r.entry.branch.as_ref()).map_or("the stash".into(), |branch| format!("the stash on {branch}"));
                parts.push(if restore.is_some_and(|r| r.drops) {
                    format!("Restoring {stash} caused conflicts. Resolve them to finish; the stash is kept until you do.")
                } else {
                    format!("Applying {stash} caused conflicts. Resolve them to finish.")
                });
            }
            (0, 1) => parts.push("1 conflicted file".into()),
            (0, n) => parts.push(format!("{n} conflicted files")),
            (r, n) => parts.push(format!("{r} of {n} files resolved")),
        }
        let is_merge = matches!(operation, Some(InProgress::Merge { .. }));
        // The composer shows a merge's own error.
        let error = self.repo.ai_conflicts.start_error.clone().or_else(|| self.repo.changes.error.clone().filter(|_| !is_merge && operation.is_some()));
        let subtitle = error.clone().or_else(|| (!parts.is_empty()).then(|| parts.join(" · ")));
        let has_untracked = || {
            let files = self.repo.snapshot.as_ref().map(|s| s.status.files.as_slice()).unwrap_or_default();
            files.iter().any(|f| f.status.kind() == espalier_git::AppFileStatusKind::Untracked)
        };
        let detail = match &operation {
            Some(InProgress::Rebase { .. }) if is_resolved && has_untracked() => Some("Untracked files will be excluded"),
            None if !is_resolved => Some("Open each file in your editor or Terminal. Espalier picks up changes as you save."),
            _ => None,
        };
        let tone = if is_resolved { d.add } else { d.modified };
        let line = |text: String, color: Dynamic| sans(div().truncate(), &t, text_style::SUBHEADLINE, 400).text_color(t.col(color)).child(text);
        let busy = self.repo.busy.is_some();
        let abort = operation.as_ref().map(|op| {
            self.small_button("abort-operation", &format!("Abort {}", op.name()))
                .h(px(metrics::control::REGULAR))
                .when(busy, |b| b.opacity(0.45))
                .when(!busy, |b| b.on_click(cx.listener(|this, _, _, cx| this.abort_operation(cx))))
        });
        let finish = operation.as_ref().map(|op| {
            let lacks_summary = is_merge && self.repo.changes.summary.read(cx).text().trim().is_empty();
            let help = if !is_resolved {
                Some("Resolve all conflicts before continuing")
            } else if lacks_summary {
                Some("Enter a summary to commit")
            } else {
                None
            };
            let title = match self.repo.busy.as_deref() {
                Some("Committing merge") => "Committing Merge…".to_string(),
                _ if is_merge => "Commit Merge".to_string(),
                _ => format!("Continue {}", op.name()),
            };
            let is_ready = help.is_none() && !busy;
            div()
                .id("finish-operation-help")
                .when(!is_ready, |b| b.opacity(0.45))
                .when_some(help, |b, help| b.tooltip(crate::tooltip::tooltip(&t, help)))
                .child(self.sheet_button(
                    "finish-operation",
                    title,
                    true,
                    cx.listener(move |this, _, _, cx| {
                        if is_ready {
                            this.continue_operation(cx);
                        }
                    }),
                ))
        });
        let bar = div()
            .w_full()
            .min_h(px(STATUS_BAR_HEIGHT))
            .when(!d.is_frost(), |b| b.rounded(px(d.radii.card)))
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(12.))
            .bg(hsla(t.c(tone.at_alpha(0.07, 0.07))))
            .child(
                div()
                    .w(px(18.))
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .child(icon(if is_resolved { Icon::StatusClean } else { Icon::StatusWarning }, 17., t.col(tone))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(sans(div().truncate(), &t, text_style::BODY, 600).text_color(t.col(d.text)).child(title))
                    .children(subtitle.map(|s| line(s, if error.is_some() { d.delete } else { d.text2 })))
                    .children(detail.map(|s| line(s.into(), d.text2))),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(8.))
                    .children(self.resolve_with_ai_button(!is_resolved && operation.is_some(), cx))
                    .children(abort)
                    .children(finish),
            );
        Some(self.card().w_full().flex_shrink_0().child(bar))
    }

    /// A conflicted file drawn as blocks: the lines both sides agree on,
    /// then each side of each conflict under a header in its branch's
    /// color with its Use <branch>'s Version button.
    pub(crate) fn conflict_blocks(&self, file_path: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(text) = self.repo.conflicts.text.clone() else {
            // A side deleted the file: there's no text to merge, only a
            // version to pick.
            let file = self.repo.snapshot.as_ref().ok()?.status.files.iter().find(|f| f.path == file_path)?.clone();
            let Some(FileConflict::Manual { .. }) = self.file_conflict(&file) else { return None };
            let t = self.theme;
            let names = self.side_names();
            let (deleted, kept) = match &file.status {
                FileEntry::Conflicted { action: espalier_git::UnmergedEntrySummary::DeletedByUs, .. } => (Side::Ours, Side::Theirs),
                _ => (Side::Theirs, Side::Ours),
            };
            let is_deletion = matches!(&file.status, FileEntry::Conflicted { action, .. } if is_deletion_conflict(*action));
            let message = if !is_deletion {
                format!(
                    "{} and {} both changed this file, and it can't be merged as text.{}",
                    names.name(Side::Ours),
                    names.name(Side::Theirs),
                    if self.has_sides() { " Choose a version with Resolve." } else { " Mark it as resolved once it's how you want it." }
                )
            } else { format!(
                "{} deleted this file and {} changed it.{}",
                names.name(deleted),
                names.name(kept),
                if self.has_sides() { " Choose a version with Resolve." } else { "" }
            ) };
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
        let number_width = digits.to_string().len().max(2) as f32 * code_size(&self.theme) * NUMBER_SCALE * 0.62 + NUMBER_PADDING * 2.0;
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
                                .h(px(line_height(&t)))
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
                                        .cursor_pointer().filled_wash()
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
                            mono(div(), &t, code_size(&t), 400)
                                .h(px(line_height(&t)))
                                .w_full()
                                .flex()
                                .items_center()
                                .when_some(band, |row, band| row.bg(band))
                                .child(
                                    mono(div(), &t, code_size(&t) * NUMBER_SCALE, 400)
                                        .w(px(number_width))
                                        .flex_shrink_0()
                                        .flex()
                                        .justify_end()
                                        .px(px(NUMBER_PADDING))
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
                        .cursor_pointer().button_wash(self.hover_color())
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
