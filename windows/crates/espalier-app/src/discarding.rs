// Discarding changes, undoing the last commit, and amending it, with the
// confirmations the Mac asks (Confirmation's discardChanges,
// discardAllChanges, discardLines and undoCommitWithChanges).

use crate::motion::Washed;
use crate::changes::CommitGate;
use std::rc::Rc;

use espalier_git::{discard_changes, discard_lines, undo_commit, ExecOptions, FileDiff, GitError, LineSelection, Trash, WorkingDirectoryFile};
use gpui::{div, prelude::*, px, Context};

use crate::icons::{icon, Icon};
use crate::style::{hsla, sans, ThemeExt};
use espalier_theme::text_style;

use crate::branches::Notice;
use crate::changes::Inclusion;
use crate::views::{MainWindow, Place};

/// More files than this are counted, not listed.
const MAX_ITEMS_TO_LIST: usize = 10;

/// What a confirmation runs when it's accepted.
#[derive(Clone)]
pub enum Confirmed {
    DiscardFiles(Vec<WorkingDirectoryFile>),
    /// Discards what the Recycle Bin refused.
    DiscardPermanently(Vec<WorkingDirectoryFile>),
    DiscardLines { file: WorkingDirectoryFile, diff: Rc<FileDiff>, selection: LineSelection },
    UndoCommit { sha: String },
    /// Rewrites the current branch, once asked about its uncommitted
    /// changes and about commits that were pushed.
    Rewrite { rewrite: crate::rewriting::Rewrite, stashes: bool },
    StashAndRewrite(crate::rewriting::Rewrite),
    /// Stashes the changes, then cherry-picks.
    CherryPick { shas: Vec<String>, target: espalier_git::CherryPickTarget },
    /// Leaves commits nothing else has.
    Leave(crate::undo::Leave),
    /// Amends a commit that was pushed.
    Amend,
    /// `upstream` is its remote and branch there, deleted too when chosen.
    DeleteBranch { name: String, upstream: Option<(String, String)>, include_upstream: bool },
    RemoveWorktree { path: std::path::PathBuf, force: bool, is_missing: bool, for_branch: Option<String> },
    RemoveRepository(std::path::PathBuf),
    /// The branch, and the commit its upstream has to be at still.
    ForcePush { branch: String, lease: Option<String> },
    /// Aborts an operation whose conflicts were partly resolved.
    AbortOperation,
    DeleteRemoteBranch { remote: String, branch: String },
    ResetTo { sha: String },
    CheckOutCommit { sha: String },
    CheckOutLinkedBranch(String),
    RetryClone(Box<crate::cloning::CloneRequest>),
    /// Opens Create for a folder that isn't a repository.
    CreateRepositoryIn(std::path::PathBuf),
    CheckOutLinkedPull(Box<espalier_github::PullRequest>),
    CommitFiltered,
    /// Commits without the co-authors that weren't found.
    CommitUnknownCoAuthors,
    CommitLargeFiles,
    CommitConflictedFiles,
    Quit,
    /// Writes a commit message over the one typed.
    ReplaceMessage,
    RemoveAiProvider(String),
    /// Signs out of an account that repositories are assigned to.
    SignOut { key: String, clears_assignments: bool },
    DeleteTag { name: String },
    DiscardStash { sha: String },
    /// Signs in again to an account that was signed out.
    SignIn(Box<espalier_github::Account>),
    PushThenCreatePullRequest,
    /// Create Without Pushing.
    CreatePullRequest,
    RerunChecks { number: u64, failed_only: bool, only: Option<u64> },
    CleanUp { request: espalier_git::CleanUpRequest, kind: espalier_git::CleanUpKind },
    /// Pushes the branches of these worktrees.
    PushAll(Vec<String>),
    /// Sets Git LFS up in these repositories.
    InitializeLfs { paths: Vec<std::path::PathBuf>, answer: Option<espalier_git::LfsAnswer> },
    /// Replaces the global Git LFS filters, then sets it up in these.
    UpdateLfsFilters(Vec<std::path::PathBuf>),
    EditGlobalConfig,
    /// Gives a fork's upstream remote its parent's URL.
    UpdateUpstream(std::path::PathBuf, String),
}

impl Confirmed {
    /// Discards, deletions, and aborts: the default button is red.
    pub fn is_destructive(&self) -> bool {
        matches!(
            self,
            Confirmed::DiscardFiles(_)
                | Confirmed::DiscardLines { .. }
                | Confirmed::DiscardStash { .. }
                | Confirmed::ReplaceMessage
                | Confirmed::RemoveWorktree { .. }
                | Confirmed::AbortOperation
                | Confirmed::DeleteBranch { .. }
                | Confirmed::DeleteRemoteBranch { .. }
                | Confirmed::DeleteTag { .. }
                | Confirmed::RemoveRepository(_)
                | Confirmed::Leave(_)
                | Confirmed::CleanUp { .. }
                | Confirmed::Quit
                | Confirmed::UpdateUpstream(..)
                | Confirmed::RemoveAiProvider(_)
                | Confirmed::InitializeLfs { answer: Some(_), .. }
        )
    }

    /// What can't be undone, or changes what others have: a warning before
    /// the title. Deleting a local branch is a sheet of its own, without.
    pub fn is_critical(&self) -> bool {
        matches!(
            self,
            Confirmed::DiscardFiles(_)
                | Confirmed::DiscardPermanently(_)
                | Confirmed::DiscardLines { .. }
                | Confirmed::DiscardStash { .. }
                | Confirmed::ForcePush { .. }
                | Confirmed::Rewrite { .. }
                | Confirmed::Amend
                | Confirmed::DeleteRemoteBranch { .. }
                | Confirmed::DeleteTag { .. }
                | Confirmed::RemoveWorktree { is_missing: false, .. }
                | Confirmed::RemoveAiProvider(_)
        )
    }
}

/// The Recycle Bin, or nothing off Windows (where discards delete).
fn recycle_bin() -> Option<Box<dyn Trash + Send>> {
    #[cfg(windows)]
    {
        Some(Box::new(espalier_git::RecycleBin))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn discard_message(paths: &[String]) -> String {
    if paths.len() > MAX_ITEMS_TO_LIST {
        format!("All changes to {} files will be discarded.\n\nYou can get them back from the Recycle Bin.", paths.len())
    } else {
        let list: Vec<String> = paths.iter().map(|p| format!("• {p}")).collect();
        format!("The changes to these files will be discarded:\n{}\n\nYou can get them back from the Recycle Bin.", list.join("\n"))
    }
}

impl MainWindow {
    fn changed(&self) -> Vec<WorkingDirectoryFile> {
        self.repo.snapshot.as_ref().map(|s| s.status.files.clone()).unwrap_or_default()
    }

    pub(crate) fn request_discard_files(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let all = self.changed();
        let files: Vec<WorkingDirectoryFile> = all.iter().filter(|f| paths.contains(&f.path)).cloned().collect();
        if files.is_empty() || !self.can_discard(&paths) {
            return;
        }
        let everything = files.len() == all.len() && files.len() > 1;
        let names: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
        self.ask(crate::branches::Question {
            title: if everything { "Discard All Changes?" } else { "Discard Changes?" }.into(),
            message: discard_message(&names),
            button: if everything { "Discard All Changes" } else { "Discard Changes" }.into(),
            action: Confirmed::DiscardFiles(files),
        }, cx);
    }

    pub(crate) fn request_discard_all(&mut self, cx: &mut Context<Self>) {
        let all = self.changed();
        if all.is_empty() {
            return;
        }
        let names: Vec<String> = all.iter().map(|f| f.path.clone()).collect();
        self.ask(crate::branches::Question {
            title: "Discard All Changes?".into(),
            message: discard_message(&names),
            button: "Discard All Changes".into(),
            action: Confirmed::DiscardFiles(all),
        }, cx);
    }

    pub(crate) fn request_discard_lines(&mut self, path: String, lines: Vec<usize>, cx: &mut Context<Self>) {
        let Some(file) = self.changed().into_iter().find(|f| f.path == path) else { return };
        let Some(Ok(diff)) = self.repo.changes.diff.value.clone() else { return };
        if self.repo.changes.selected.as_deref() != Some(path.as_str()) {
            return;
        }
        let mut selection = LineSelection::none();
        for line in lines {
            selection.set(line, true);
        }
        self.ask(crate::branches::Question {
            title: "Discard Changes?".into(),
            message: format!("The selected changes to {path} will be discarded.\n\nThis can't be undone."),
            button: "Discard Changes".into(),
            action: Confirmed::DiscardLines { file, diff, selection },
        }, cx);
    }

    /// Undo, asking first when there are changes or it's a merge commit.
    pub(crate) fn request_undo(&mut self, sha: String, cx: &mut Context<Self>) {
        let Ok(snapshot) = &self.repo.snapshot else { return };
        let is_merge = snapshot.commits.iter().find(|c| c.sha == sha).is_some_and(|c| c.parent_shas.len() > 1);
        let clean = snapshot.status.files.is_empty();
        if clean && !is_merge {
            self.run_confirmed(Confirmed::UndoCommit { sha }, cx);
            return;
        }
        let merge_warning = "Undoing a merge commit puts its changes back in your working directory, and committing them again makes a new, ordinary commit. The merge commit is lost, so commits from the merged branch could disappear from this branch.";
        let message = if !is_merge {
            "You have uncommitted changes, and undoing the commit might lose some of them.".to_string()
        } else if clean {
            merge_warning.to_string()
        } else {
            format!("You have uncommitted changes, and undoing the merge commit might lose some of them.\n\n{merge_warning}")
        };
        self.ask(crate::branches::Question { title: "Undo Commit?".into(), message, button: "Undo Anyway".into(), action: Confirmed::UndoCommit { sha } }, cx);
    }

    /// Discards files' changes, through the Recycle Bin unless they go for
    /// good. Asks about what it refuses, or deletes it where the settings
    /// say it needn't ask.
    fn discard_files(&mut self, files: Vec<WorkingDirectoryFile>, recycles: bool, cx: &mut Context<Self>) {
        let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
        let deletes_refused = !self.store.preferences.confirm.discard_permanently;
        self.run(
            "Discarding changes".into(),
            cx,
            move |rt, path, opts| {
                let bin = recycle_bin().filter(|_| recycles);
                discard_changes(rt, path, &files, bin.as_deref().map(|b| b as &dyn Trash), deletes_refused, opts)
            },
            move |this, result| {
                let waiting = match result {
                    Ok(()) => Vec::new(),
                    Err(GitError::NotRecycled { files, why }) => {
                        log::warn!("The Recycle Bin refused a discarded file: {why}");
                        files
                    }
                    Err(error) => return this.repo.notice = Some(Notice::error(error.to_string())),
                };
                for p in paths.iter().filter(|p| !waiting.iter().any(|f| f.path == **p)) {
                    this.repo.changes.inclusion.remove(p);
                }
                if !waiting.is_empty() {
                    this.repo.waiting_sheets.push(crate::branches::Sheet::Confirm {
                        title: "Discard Changes Permanently?".into(),
                        message: "Couldn't move the discarded changes to the Recycle Bin. This can happen on a drive without a Recycle Bin, or when Espalier isn't allowed to move the files.\n\nIf you discard them permanently, you can't get them back from the Recycle Bin.".into(),
                        button: "Permanently Discard Changes".into(),
                        action: Confirmed::DiscardPermanently(waiting),
                        alternative: None,
                    });
                }
            },
        );
    }

    pub(crate) fn run_confirmed(&mut self, action: Confirmed, cx: &mut Context<Self>) {
        match action {
            Confirmed::SignIn(account) => self.open_sign_in(crate::sign_in::is_enterprise(&account), Some(&account), cx),
            Confirmed::CleanUp { request, kind } => self.clean_up_now(request, kind, cx),
            Confirmed::PushAll(worktrees) => self.push_all_now(worktrees, cx),
            Confirmed::ReplaceMessage => self.generate_unless_unsure(true, cx),
            Confirmed::SignOut { key, clears_assignments } => self.sign_out_now(&key, clears_assignments, cx),
            Confirmed::RemoveAiProvider(id) => self.remove_ai_provider(&id, cx),
            Confirmed::PushThenCreatePullRequest => self.push_then_create(cx),
            Confirmed::CreatePullRequest => self.open_new_pull_request(cx),
            Confirmed::RerunChecks { number, failed_only, only } => self.rerun_checks(number, failed_only, only, cx),
            Confirmed::DiscardFiles(files) => self.discard_files(files, true, cx),
            Confirmed::DiscardPermanently(files) => self.discard_files(files, false, cx),
            Confirmed::DiscardLines { file, diff, selection } => {
                let diff = (*diff).clone();
                let name = file.path.clone();
                self.run(
                    "Discarding changes".into(),
                    cx,
                    move |rt, path, opts| discard_lines(rt, path, &file, &diff, &selection, opts),
                    move |this, result| match result {
                        Ok(()) => {
                            // Its chosen lines are read again from the new diff.
                            if matches!(this.repo.changes.inclusion.get(&name), Some(Inclusion::Lines(..))) {
                                this.repo.changes.inclusion.remove(&name);
                            }
                        }
                        Err(error) => this.repo.notice = Some(Notice::error(error.to_string())),
                    },
                );
            }
            Confirmed::Rewrite { rewrite, stashes } => self.rewrite_now(rewrite, stashes, cx),
            Confirmed::StashAndRewrite(rewrite) => self.request_rewrite(rewrite, true, cx),
            Confirmed::CherryPick { shas, target } => self.request_cherry_pick(shas, target, true, cx),
            Confirmed::Leave(crate::undo::Leave::Branch(reference)) => self.switch_unless_leaving(&reference, false, cx),
            Confirmed::Leave(crate::undo::Leave::Commit(sha)) => self.checkout_commit_now(sha, false, cx),
            Confirmed::Amend => self.start_amending(cx),
            Confirmed::DeleteBranch { name, upstream, include_upstream } => self.delete_branch_now(name, upstream.filter(|_| include_upstream), cx),
            Confirmed::RemoveWorktree { path, force, is_missing, for_branch } => self.remove_worktree_now(path, force, is_missing, for_branch, cx),
            Confirmed::RemoveRepository(path) => self.remove_repository(&path, cx),
            Confirmed::ForcePush { branch, lease } => self.force_push_now(branch, lease, cx),
            Confirmed::AbortOperation => self.abort_operation_now(cx),
            Confirmed::InitializeLfs { paths, answer } => self.initialize_lfs_now(paths, answer, cx),
            Confirmed::UpdateLfsFilters(paths) => self.update_lfs_filters(paths, cx),
            Confirmed::EditGlobalConfig => {
                if let Some(Err(message)) = self.runtime.as_ref().map(crate::settings::open_global_config) {
                    self.repo.notice = Some(Notice::error(message));
                }
            }
            Confirmed::DeleteRemoteBranch { remote, branch } => self.delete_remote_branch_now(remote, branch, cx),
            Confirmed::CheckOutCommit { sha } => self.checkout_commit_now(sha, true, cx),
            Confirmed::CheckOutLinkedBranch(branch) => self.check_out_linked_branch(branch, cx),
            Confirmed::CheckOutLinkedPull(pull) => self.check_out_pull(&pull, false, cx),
            Confirmed::CommitUnknownCoAuthors => self.commit_after(CommitGate::CoAuthors, cx),
            Confirmed::CommitFiltered => self.commit_after(CommitGate::Filter, cx),
            Confirmed::CommitLargeFiles => self.commit_after(CommitGate::LargeFiles, cx),
            Confirmed::CommitConflictedFiles => self.commit_now(cx),
            Confirmed::UpdateUpstream(path, url) => self.update_upstream(path, url, cx),
            Confirmed::Quit => self.quit_now(cx),
            Confirmed::RetryClone(request) => self.begin_clone(*request, cx),
            Confirmed::CreateRepositoryIn(path) => self.cloning.creates_in = Some(path),
            Confirmed::ResetTo { sha } => self.reset_now(sha, cx),
            Confirmed::DeleteTag { name } => self.delete_tag_now(name, cx),
            Confirmed::DiscardStash { sha } => self.discard_stash_now(sha, cx),
            Confirmed::UndoCommit { sha } => {
                let Some(runtime) = self.runtime.clone() else { return };
                // The commit's message comes back to the composer.
                let message = runtime
                    .git(&["log", "-1", "--format=%B", &sha], &self.repo.path, "getCommitMessage", &ExecOptions::default())
                    .map(|o| o.stdout_text())
                    .unwrap_or_default();
                if let Ok(Some(tags)) = runtime
                    .git(&["tag", "--points-at", &sha], &self.repo.path, "getTags", &ExecOptions::default())
                    .map(|o| Some(o.stdout_text()).filter(|t| !t.trim().is_empty()))
                {
                    self.repo.notice = Some(Notice::error(format!("This commit has the tag {}, so it can't be undone.", tags.trim().lines().next().unwrap_or_default())));
                    cx.notify();
                    return;
                }
                self.stop_amending(cx);
                self.run(
                    "Undoing the commit".into(),
                    cx,
                    move |rt, path, opts| undo_commit(rt, path, &sha, opts),
                    move |this, result| match result {
                        Ok(()) => {
                            this.repo.pending_message = Some(message);
                            this.repo.place = Place::Changes;
                        }
                        Err(error) => this.repo.notice = Some(Notice::error(error.to_string())),
                    },
                );
            }
        }
    }

    /// The commit to show in the last-commit row: HEAD's, when it hasn't
    /// been pushed and nothing is being amended.
    pub(crate) fn undoable_commit(&self) -> Option<&espalier_git::Commit> {
        let snapshot = self.repo.snapshot.as_ref().ok()?;
        // Resetting would lose the operation that waits on conflicts.
        if self.repo.changes.amending.is_some() || snapshot.in_progress.is_some() {
            return None;
        }
        let tip = snapshot.status.current_tip.as_deref()?;
        let head = snapshot.commits.iter().find(|c| c.sha == tip)?;
        snapshot.local_commits.contains(&head.sha).then_some(head)
    }

    /// Whether there's a commit to amend, and nothing git would rather
    /// have continued.
    pub(crate) fn can_amend(&self) -> bool {
        self.repo.snapshot.as_ref().is_ok_and(|s| s.status.current_tip.is_some() && s.in_progress.is_none())
    }

    /// Amending ends when HEAD moves from the commit being amended, in a
    /// terminal say, and what was typed before comes back.
    pub(crate) fn reconcile_amending(&mut self, cx: &mut Context<Self>) {
        let (Some(amended), Ok(s)) = (&self.repo.changes.amending, &self.repo.snapshot) else { return };
        if !self.repo.changes.committing && s.status.current_tip.as_ref() != Some(amended) {
            self.stop_amending(cx);
        }
    }

    /// Starts amending: the last commit's message goes in the composer.
    /// Or stops, putting back what was there.
    pub(crate) fn toggle_amend(&mut self, cx: &mut Context<Self>) {
        self.choose_all_work(false, cx);
        if self.repo.changes.amending.is_some() {
            self.stop_amending(cx);
            return;
        }
        if !self.can_amend() {
            return;
        }
        let was_pushed = self.repo.snapshot.as_ref().is_ok_and(|s| {
            s.status.current_branch.is_some() && s.status.current_tip.as_ref().is_some_and(|tip| !s.local_commits.contains(tip))
        });
        if was_pushed {
            self.ask(crate::rewriting::rewrite_question("Amend", Confirmed::Amend), cx);
        } else {
            self.start_amending(cx);
        }
    }

    fn start_amending(&mut self, cx: &mut Context<Self>) {
        let (Some(runtime), Ok(snapshot)) = (&self.runtime, &self.repo.snapshot) else { return };
        let Some(tip) = snapshot.status.current_tip.clone() else { return };
        let message = runtime
            .git(&["log", "-1", "--format=%B", &tip], &self.repo.path, "getCommitMessage", &ExecOptions::default())
            .map(|o| o.stdout_text())
            .unwrap_or_default();
        self.repo.changes.set_aside = Some(self.repo.changes.draft(cx));
        // The co-authors shown while amending are the commit's.
        self.repo.changes.co_authors.shown = false;
        self.repo.changes.amending = Some(tip);
        self.set_message(&message, cx);
        self.repo.place = Place::Changes;
        self.pending_focus = Some(gpui::Focusable::focus_handle(self.repo.changes.summary.read(cx), cx));
        cx.notify();
    }

    pub(crate) fn stop_amending(&mut self, cx: &mut Context<Self>) {
        if self.repo.changes.amending.take().is_none() {
            return;
        }
        let draft = self.repo.changes.set_aside.take().unwrap_or_default();
        self.repo.changes.put_back(draft, cx);
        cx.notify();
    }

    /// Puts a commit message in the composer: its first line in the
    /// summary, the rest in the description.
    pub(crate) fn set_message(&mut self, message: &str, cx: &mut Context<Self>) {
        // Co-authors go in their own field, where there is one.
        let split = self.takes_co_authors().then(|| espalier_git::split_co_authors(message));
        let message = split.as_ref().map_or(message, |(rest, _)| rest).trim_end();
        let (summary, description) = match message.split_once('\n') {
            Some((summary, rest)) => (summary.trim_end(), rest.trim_start_matches(['\n', '\r'])),
            None => (message, ""),
        };
        self.repo.changes.summary.update(cx, |f, cx| f.set_text(summary, cx));
        self.repo.changes.description.update(cx, |f, cx| f.set_text(description, cx));
        if let Some((_, authors)) = split {
            self.repo.changes.co_authors.restore(authors);
        }
    }
}

impl MainWindow {
    /// The composer's last-commit row: the newest unpushed commit, with
    /// Undo (LastCommitRow).
    pub(crate) fn last_commit_row(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let commit = self.undoable_commit()?;
        let t = self.theme;
        let d = &t.definition;
        let sha = commit.sha.clone();
        let enabled = self.repo.busy.is_none() && !self.repo.changes.committing;
        let undo = div()
            .id("undo-commit")
            .h(px(24.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded_full()
            .bg(t.col(d.quiet_control))
            .shadow(crate::style::card_shadow(&t))
            .when(!enabled, |b| b.opacity(0.45))
            .when(enabled, |b| b.cursor_pointer().icon_wash(self.hover_color()).on_click(cx.listener(move |this, _, _, cx| this.request_undo(sha.clone(), cx))))
            .child(icon(Icon::Undo, 12., t.col(d.text2)))
            .child(sans(div(), &t, 12.0, 500).text_color(t.col(d.text)).child("Undo"));
        let is_card = !d.is_frost();
        Some(
            div()
                .pl(px(9.))
                .pr(px(10.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(d.radii.card))
                .bg(t.col(d.field))
                .children(is_card.then(|| div().w(px(18.)).flex().justify_center().child(icon(Icon::History, 14., t.col(d.text2)))))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(sans(div(), &t, 11.0, 400).text_color(t.col(d.text3)).child(format!("Committed {}", crate::formatting::relative_time(commit.author.seconds))))
                        .child(sans(div().truncate(), &t, text_style::BODY, if is_card { 600 } else { 500 }).text_color(t.col(d.text)).child(espalier_core::rich_text::emojified(&commit.summary))),
                )
                .child(undo)
                .when(!is_card, |r| r.pl(px(0.)).pr(px(0.)).py(px(0.)).gap(px(8.)).bg(gpui::transparent_black()))
                .into_any_element(),
        )
    }

    /// The note while amending, with Stop amending (AmendBanner).
    pub(crate) fn amend_banner(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        self.repo.changes.amending.as_ref()?;
        let t = self.theme;
        let d = &t.definition;
        let accent = d.palette.accent;
        Some(
            div()
                .min_h(px(40.))
                .pl(px(9.))
                .pr(px(12.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(if d.is_frost() { 8. } else { 10. }))
                .rounded(px(d.radii.card))
                // A banner in the accent, or Frost's quiet card.
                .bg(if d.is_frost() { t.col(d.quiet) } else { hsla(t.c(accent.at_alpha(0.12, 0.2))) })
                .when(d.is_frost(), |b| b.items_start().px(px(12.)).min_h(px(0.)))
                .child(div().w(px(18.)).when(d.is_frost(), |i| i.pt(px(2.))).flex().justify_center().child(icon(Icon::Pencil, 14., t.col(accent))))
                .child({
                    // One run of text, so it wraps as a sentence: the
                    // commit in bold, Stop amending a link.
                    let lead = "Your changes will modify your ";
                    let bold = "most recent commit";
                    let link = "Stop amending";
                    let text = format!("{lead}{bold}. {link} to make them a new commit.");
                    let bold_range = lead.len()..lead.len() + bold.len();
                    let link_start = bold_range.end + 2;
                    let link_range = link_start..link_start + link.len();
                    let styled = gpui::StyledText::new(text).with_highlights([
                        (bold_range, gpui::HighlightStyle { font_weight: Some(gpui::FontWeight(700.)), ..Default::default() }),
                        (link_range.clone(), gpui::HighlightStyle { color: Some(t.col(accent)), font_weight: Some(gpui::FontWeight(500.)), ..Default::default() }),
                    ]);
                    let this = cx.entity().downgrade();
                    sans(div().flex_1().min_w_0(), &t, 12.0, 400).text_color(t.col(if d.is_frost() { d.text2 } else { d.text })).child(
                        gpui::InteractiveText::new("amend-note", styled).on_click(vec![link_range], move |_, _, cx| {
                            this.update(cx, |this, cx| this.stop_amending(cx)).ok();
                        }),
                    )
                })
                .into_any_element(),
        )
    }
}
