// Switching and creating branches, restoring stashed changes, and the
// toolbar's sync button: the intents, which run git off the main thread,
// and the sheets they ask with (DecisionSheet, the New Branch sheet, and
// SheetScaffold's frame), drawn as a card over a scrim.

use espalier_git::{
    create_branch, describe_error, pull, push, split_upstream, switch_to, ChangesStrategy, CheckoutTarget, ExecOptions, GitError,
    SwitchOutcome, SyncAction,
};
use gpui::{div, prelude::*, px, AnimationExt, Context, Div, Entity, Focusable, MouseButton, SharedString, Window};

use crate::branch_place::validate_branch_name;
use crate::preferences::Confirmations;
use crate::style::{hsla, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::MainWindow;

/// SheetScaffold's padding, and between its header, content and buttons.
const SHEET_PADDING: f32 = 24.;
const SHEET_SPACING: f32 = 20.;
/// Between a sheet's title and message.
const SHEET_TITLE_SPACING: f32 = 4.;
/// Metrics.Sheet's widths.
pub(crate) const SHEET_COMPACT_WIDTH: f32 = 420.;
pub(crate) const SHEET_TERMINAL_WIDTH: f32 = 620.;
pub(crate) const SHEET_STANDARD_WIDTH: f32 = 520.;
/// ChoiceList's rows.
const CHOICE_SPACING: f32 = 6.;
const CHOICE_H_PADDING: f32 = 12.;
const CHOICE_V_PADDING: f32 = 9.;
const CHOICE_MARK_SPACING: f32 = 10.;
const CHOICE_DOT: f32 = 7.;
const RADIO_SIZE: f32 = 18.;
/// SoftBanner, which the Stashed Changes row is drawn as.
const BANNER_MARK: f32 = 18.;
const BANNER_SYMBOL: f32 = 14.;
const BANNER_SPACING: f32 = 10.;
const BANNER_LEADING: f32 = 9.;
const BANNER_HEIGHT: f32 = 40.;
const BANNER_TINT: (f32, f32) = (0.12, 0.2);
const BANNER_HOVER_TINT: (f32, f32) = (0.18, 0.28);

/// A sheet over the window.
pub enum Sheet {
    /// "Switch Branch": what to do with uncommitted changes.
    SwitchBranch { target: CheckoutTarget, current: String, choice: ChangesStrategy },
    /// "Create a Branch": its name, and the commit it starts from (its SHA,
    /// short SHA and title) or whether it starts from the default branch.
    NewBranch { name: Entity<TextField>, start: Option<(String, String, Option<String>)>, from_default: bool },
    /// "Rename Branch": the new name, the old one, and its upstream.
    RenameBranch { name: Entity<TextField>, old: String, upstream: Option<String> },
    /// "Add Worktree".
    AddWorktree(crate::worktrees::AddWorktreeSheet),
    /// "Rename Worktree": its new name, and its folder.
    RenameWorktree { name: Entity<TextField>, path: std::path::PathBuf },
    /// "New Tag": its name on a commit (its SHA, and the short SHA shown).
    NewTag { name: Entity<TextField>, error: Option<String>, sha: String, label: String },
    /// "Cherry-pick": the commits, and the branch picked to put them on.
    CherryPick { shas: Vec<String>, label: String, target: Option<String> },
    Squash(Box<crate::rewriting::SquashSheet>),
    /// "Go to Commit".
    GoToCommit(crate::navigation::GoToCommitSheet),
    /// "Compare to Branch".
    CompareBranch(crate::branch_popover::BranchPick),
    RepositorySettings(Box<crate::repository_settings::RepositorySettingsSheet>),
    /// "Create Repository Alias": the alias, and the repository.
    Alias { name: Entity<TextField>, path: std::path::PathBuf },
    /// "Preview Pull Request".
    PreviewPullRequest(Box<crate::pull_request_preview::PreviewSheet>),
    /// A review or comment a notification told of.
    PullRequestEvent(Box<crate::notifying::EventSheet>),
    CustomTool(Box<crate::custom_tools::CustomToolSheet>),
    OpenWith(Box<crate::custom_tools::OpenWithSheet>),
    /// "Publish Repository".
    Publish(Box<crate::publishing::PublishSheet>),
    /// "Clone a Repository".
    CloneRepository(crate::home::CloneSheet),
    /// "Create a New Repository".
    CreateRepository(crate::home::CreateSheet),
    /// "How are you planning to use this fork?", with its parent and own
    /// names.
    CreateFork(crate::protection::ForkStep),
    ForkUse { path: std::path::PathBuf, parent: String, fork: String, is_for_fork: bool },
    KeyboardShortcuts,
    /// What became of something, closed with OK.
    Report { title: String, message: String },
    /// "Sign In to GitHub.com" or an Enterprise server.
    SignIn(crate::sign_in::SignInSheet),
    /// "Add Provider" or "Edit Provider".
    Provider(Box<crate::provider_sheet::ProviderSheet>),
    /// "Send Changes to X?" or "Send Conflicts to X?", before the first
    /// request to a provider.
    AiConsent(espalier_ai::Disclosure, espalier_ai::Feature),
    /// "Create Pull Request".
    PullRequest(Box<crate::new_pull_request::PullRequestSheet>),
    /// A question before something that can't be taken back, and another
    /// answer to it, where it has one.
    Confirm {
        title: String,
        message: String,
        button: String,
        action: crate::discarding::Confirmed,
        alternative: Option<(String, crate::discarding::Confirmed)>,
    },
}

/// A question before something that can't be taken back.
pub struct Question {
    pub title: String,
    pub message: String,
    pub button: String,
    pub action: crate::discarding::Confirmed,
}

/// A message under the toolbar after something failed or needs a word.
#[derive(Clone, Debug)]
pub struct Notice {
    pub message: String,
    pub is_error: bool,
}

impl MainWindow {
    // MARK: Intents

    /// Checks out the branch `reference` names in full, asking first what
    /// to do with uncommitted changes.
    pub(crate) fn request_switch(&mut self, reference: &str, cx: &mut Context<Self>) {
        let Ok(snapshot) = &self.snapshot else { return };
        let Some(target) = snapshot.checkout_target(reference) else { return };
        let is_current = matches!(&target, CheckoutTarget::Local(name) if snapshot.status.current_branch.as_ref() == Some(name));
        if self.busy.is_some() || is_current {
            return;
        }
        if let Some(operation) = &snapshot.in_progress {
            self.notice = Some(Notice { message: format!("Finish or abort the {} first.", operation.name().to_lowercase()), is_error: true });
            cx.notify();
            return;
        }
        // A branch another worktree has checked out is worked on there.
        if let CheckoutTarget::Local(name) = &target {
            if let Some(holder) = espalier_git::worktree_holding(&snapshot.worktrees, name, &self.path).cloned() {
                if holder.is_missing() {
                    self.request_remove_worktree(holder.path, Some(reference.to_string()), cx);
                } else {
                    self.switch_worktree(holder.path, cx);
                }
                return;
            }
        }
        match (&snapshot.status.current_branch, snapshot.status.files.is_empty()) {
            (Some(current), false) => {
                use crate::preferences::ChangesStrategy as Preferred;
                match self.store.preferences.changes_strategy {
                    Preferred::Ask => {
                        self.sheet = Some(Sheet::SwitchBranch { target, current: current.clone(), choice: ChangesStrategy::LeaveOnCurrent });
                        cx.notify();
                    }
                    Preferred::Bring => self.run_switch(target, ChangesStrategy::Bring, cx),
                    Preferred::Stash => self.run_switch(target, ChangesStrategy::LeaveOnCurrent, cx),
                }
            }
            _ => self.run_switch(target, ChangesStrategy::LeaveOnCurrent, cx),
        }
    }

    fn run_switch(&mut self, target: CheckoutTarget, strategy: ChangesStrategy, cx: &mut Context<Self>) {
        let target_for_notice = target.local_name().to_string();
        let label = format!("Switching to {target_for_notice}");
        self.run(label, cx, move |rt, path, opts| switch_to(rt, path, &target, strategy, opts), move |this, result| match result {
            Ok(SwitchOutcome::Switched) => {
                this.changes.inclusion.clear();
            }
            Ok(SwitchOutcome::SwitchedWithConflicts) => {
                this.notice = Some(Notice {
                    message: format!(
                        "Your changes conflicted with {target_for_notice}. They're in the files with conflict markers, and still stashed."
                    ),
                    is_error: true,
                });
            }
            Err(error) => this.notice = Some(Notice { message: describe_branch_error(&error), is_error: true }),
        });
    }

    /// Opens the New Branch sheet.
    pub(crate) fn open_new_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(name) = self.name_field("Branch name", window, cx) {
            self.sheet = Some(Sheet::NewBranch { name, start: None, from_default: self.default_start().is_some() });
            cx.notify();
        }
    }

    /// The default branch as a start for a new one, by its full ref and
    /// name, when HEAD is on another branch.
    fn default_start(&self) -> Option<(String, String)> {
        let s = self.snapshot.as_ref().ok()?;
        let current = s.status.current_branch.as_deref()?;
        s.status.current_tip.as_ref()?;
        let reference = s.default_ref.clone()?;
        let name = s.branch_at(&reference)?.0.to_string();
        (name != current).then_some((reference, name))
    }

    /// A name field for a sheet, focused, that confirms the sheet on Return.
    pub(crate) fn name_field(&mut self, placeholder: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<TextField>> {
        if self.busy.is_some() || self.snapshot.is_err() {
            return None;
        }
        let t = self.theme;
        let d = &t.definition;
        let look = FieldLook {
            font: gpui::Font { family: d.fonts.text_family.into(), weight: gpui::FontWeight(400.), ..gpui::font(d.fonts.text_family) },
            size: px(13.0 * d.fonts.text_scale),
            line_height: px(18.),
            color: t.col(d.text),
            placeholder: t.col(d.text3),
            caret: t.col(d.palette.accent),
            selection: t.col(d.palette.accent.at_alpha(d.text_selection_alpha.0, d.text_selection_alpha.1)),
        };
        let placeholder = placeholder.to_string();
        let name = cx.new(|cx| TextField::new(cx, placeholder, false, look));
        cx.subscribe(&name, |this, _, event, cx| match event {
            FieldEvent::DeleteBeforeStart | FieldEvent::Key(_) => {}
            FieldEvent::Submit | FieldEvent::Next => this.confirm_sheet(cx),
            FieldEvent::Changed => {
                if let Some(Sheet::NewTag { error, .. }) = &mut this.sheet {
                    *error = None;
                }
                cx.notify();
            }
        })
        .detach();
        let handle = name.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        Some(name)
    }

    /// Asks before `question`'s action, or does it at once where the
    /// settings say it needn't ask.
    pub(crate) fn ask(&mut self, question: Question, cx: &mut Context<Self>) {
        let Question { title, message, button, action } = question;
        if self.asks_before(&action) {
            self.suppresses_question = false;
            self.sheet = Some(Sheet::Confirm { title, message, button, action, alternative: None });
            cx.notify();
        } else {
            self.run_confirmed(action, cx);
        }
    }

    pub(crate) fn asks_before(&self, action: &crate::discarding::Confirmed) -> bool {
        self.asks_with(&self.store.preferences.confirm, action)
    }

    /// The setting a question's "Do not show this message again" turns off,
    /// where turning it off stops the question.
    fn suppression(&self, action: &crate::discarding::Confirmed) -> Option<fn(&mut Confirmations) -> &mut bool> {
        const SETTINGS: [fn(&mut Confirmations) -> &mut bool; 10] = [
            |c| &mut c.discard,
            |c| &mut c.discard_permanently,
            |c| &mut c.discard_stash,
            |c| &mut c.checkout_commit,
            |c| &mut c.force_push,
            |c| &mut c.undo_commit,
            |c| &mut c.commit_filtered,
            |c| &mut c.override_message,
            |c| &mut c.remove_worktree,
            |c| &mut c.quit_with_message,
        ];
        SETTINGS.into_iter().find(|setting| {
            let mut confirm = Confirmations::default();
            *setting(&mut confirm) = false;
            !self.asks_with(&confirm, action)
        })
    }

    fn asks_with(&self, confirm: &Confirmations, action: &crate::discarding::Confirmed) -> bool {
        use crate::discarding::Confirmed;
        match action {
            // Several files at once always ask.
            Confirmed::DiscardFiles(files) => confirm.discard || files.len() > 1,
            Confirmed::DiscardLines { .. } => confirm.discard,
            Confirmed::DiscardPermanently(_) => confirm.discard_permanently,
            Confirmed::Quit => confirm.quit_with_message || self.busy.is_some(),
            Confirmed::DiscardStash { .. } => confirm.discard_stash,
            // Undoing a merge always asks.
            Confirmed::UndoCommit { sha } => {
                confirm.undo_commit
                    || self.snapshot.as_ref().is_ok_and(|s| s.commits.iter().any(|c| c.sha == *sha && c.parent_shas.len() > 1))
            }
            // Removing a missing one to check out its branch always asks.
            Confirmed::RemoveWorktree { for_branch, .. } => confirm.remove_worktree || for_branch.is_some(),
            Confirmed::RemoveRepository(_) => confirm.remove_repository,
            Confirmed::ForcePush | Confirmed::Rewrite { .. } | Confirmed::Amend => confirm.force_push,
            Confirmed::CheckOutCommit { .. } => confirm.checkout_commit,
            Confirmed::CommitFiltered => confirm.commit_filtered,
            Confirmed::ReplaceMessage => confirm.override_message,
            _ => true,
        }
    }

    /// The sheet's default button.
    pub(crate) fn confirm_sheet(&mut self, cx: &mut Context<Self>) {
        if self.shows_prompt() {
            return self.confirm_prompt(cx);
        }
        if !self.can_confirm_sheet(cx) {
            return;
        }
        if matches!(self.sheet, Some(Sheet::SignIn(_))) {
            return self.confirm_sign_in(cx);
        }
        if matches!(self.sheet, Some(Sheet::Provider(_))) {
            return self.confirm_provider(cx);
        }
        match self.sheet.take() {
            Some(Sheet::SwitchBranch { target, choice, .. }) => self.run_switch(target, choice, cx),
            Some(Sheet::CloneRepository(sheet)) => self.start_clone(sheet, cx),
            Some(Sheet::CreateRepository(sheet)) => self.create_repository_now(sheet, cx),
            Some(Sheet::Confirm { action, .. }) => {
                if std::mem::take(&mut self.suppresses_question) {
                    if let Some(setting) = self.suppression(&action) {
                        self.change_preferences(|p| *setting(&mut p.confirm) = false, cx);
                    }
                }
                self.run_confirmed(action, cx)
            }
            Some(Sheet::PullRequest(sheet)) => self.create_pull_request_now(sheet, cx),
            Some(Sheet::PreviewPullRequest(sheet)) => self.create_from_preview(sheet, cx),
            Some(Sheet::CustomTool(sheet)) => self.save_custom_tool(sheet, cx),
            Some(Sheet::PullRequestEvent(sheet)) => self.finish_event_sheet(sheet, cx),
            Some(Sheet::OpenWith(sheet)) => self.open_with_now(sheet, cx),
            Some(Sheet::AiConsent(disclosure, feature)) => self.agree_to_send(disclosure, feature, cx),
            Some(Sheet::KeyboardShortcuts | Sheet::Report { .. } | Sheet::SignIn(_) | Sheet::Provider(_)) => {}
            Some(Sheet::NewTag { name, sha, label, .. }) => {
                let text = name.read(cx).text().trim().to_string();
                let Some(runtime) = self.runtime.clone() else { return };
                if let Err(message) = espalier_git::check_tag_name(&runtime, &self.path, &text, &ExecOptions::default()) {
                    self.sheet = Some(Sheet::NewTag { name, error: Some(message), sha, label });
                    cx.notify();
                    return;
                }
                self.run(format!("Creating {text}"), cx, move |rt, path, opts| espalier_git::create_tag(rt, path, &text, &sha, opts), |this, result| {
                    if let Err(error) = result {
                        this.notice = Some(Notice { message: describe_branch_error(&error), is_error: true });
                    }
                });
            }
            Some(Sheet::CherryPick { shas, label, target }) => {
                let Some(target) = target else {
                    self.sheet = Some(Sheet::CherryPick { shas, label, target });
                    return;
                };
                self.cherry_pick_onto(shas, target, cx);
            }
            Some(Sheet::Squash(sheet)) => self.squash_with(&sheet, cx),
            Some(Sheet::GoToCommit(sheet)) => self.go_to_typed_commit(sheet, cx),
            Some(Sheet::RepositorySettings(sheet)) => self.save_repository_settings(sheet, cx),
            Some(Sheet::CreateFork(crate::protection::ForkStep::Question)) => self.fork_now(cx),
            Some(Sheet::CreateFork(_)) => {}
            Some(Sheet::ForkUse { path, is_for_fork, .. }) => self.save_fork_use(path, is_for_fork, cx),
            Some(Sheet::Alias { name, path }) => {
                let alias = name.read(cx).text().to_string();
                self.store.set_alias(&path, Some(&alias));
            }
            Some(Sheet::Publish(sheet)) => self.publish_repository_now(sheet, cx),
            Some(Sheet::CompareBranch(pick)) => {
                if let Some(reference) = pick.selected {
                    self.compare_branch(reference, Default::default(), cx);
                }
            }
            Some(Sheet::AddWorktree(sheet)) => self.add_worktree_now(sheet, cx),
            Some(Sheet::RenameWorktree { name, path }) => {
                let name = name.read(cx).text().to_string();
                self.rename_worktree_now(path, name, cx);
            }
            Some(Sheet::RenameBranch { name, old, .. }) => {
                let new = espalier_git::sanitized_ref_name(name.read(cx).text());
                self.rename_branch_now(old, new, cx);
            }
            Some(Sheet::NewBranch { name, start, from_default }) => {
                let text = espalier_git::sanitized_ref_name(name.read(cx).text());
                if let Some((reference, _)) = self.default_start().filter(|_| from_default && start.is_none()) {
                    self.create_from_default(text, &reference, cx);
                    return;
                }
                let start = start.map(|(sha, ..)| sha);
                self.run(format!("Creating {text}"), cx, move |rt, path, opts| match &start {
                    Some(sha) => espalier_git::create_branch_at(rt, path, &text, sha, opts),
                    None => create_branch(rt, path, &text, opts),
                }, |this, result| {
                    if let Err(error) = result {
                        this.notice = Some(Notice { message: describe_branch_error(&error), is_error: true });
                    }
                });
            }
            None => {}
        }
        cx.notify();
    }

    /// Makes a branch from the default one, then checks it out as any other,
    /// so uncommitted changes are asked about.
    fn create_from_default(&mut self, name: String, start: &str, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else { return };
        match espalier_git::create_branch_only(&runtime, &self.path, &name, start, &ExecOptions::default()) {
            Ok(()) => {
                self.reload();
                self.request_switch(&format!("refs/heads/{name}"), cx);
            }
            Err(error) => self.notice = Some(Notice { message: describe_branch_error(&error), is_error: true }),
        }
        cx.notify();
    }

    /// Whether the open sheet's default button does anything yet.
    fn can_confirm_sheet(&self, cx: &gpui::App) -> bool {
        let Ok(s) = &self.snapshot else { return true };
        let valid = |name: &Entity<TextField>, renaming: Option<&str>| {
            let (sanitized, messages) = validate_branch_name(name.read(cx).text(), s, renaming);
            let is_allowed = self.branch_name_rule(&sanitized).is_none_or(|(_, is_warning)| is_warning);
            !sanitized.is_empty() && Some(sanitized.as_str()) != renaming && is_allowed && !messages.iter().any(|(is_error, _)| *is_error)
        };
        match &self.sheet {
            Some(Sheet::NewBranch { name, .. }) => valid(name, None),
            Some(Sheet::RenameBranch { name, old, .. }) => valid(name, Some(old)),
            Some(Sheet::CreateFork(step)) => *step != crate::protection::ForkStep::Forking,
            Some(Sheet::AddWorktree(sheet)) => self.can_add_worktree(sheet, cx),
            Some(Sheet::CompareBranch(pick)) => pick.selected.is_some(),
            Some(Sheet::Squash(sheet)) => sheet.can_squash(cx),
            Some(Sheet::GoToCommit(sheet)) => sheet.can_go(cx),
            Some(Sheet::RepositorySettings(sheet)) => sheet.can_save(cx),
            Some(Sheet::Alias { name, .. }) => !name.read(cx).text().trim().is_empty(),
            Some(Sheet::Publish(sheet)) => sheet.can_publish(cx),
            Some(Sheet::RenameWorktree { name, path }) => {
                let name = name.read(cx).text();
                let is_same = path.file_name().is_some_and(|n| n.to_string_lossy() == name);
                !name.trim().is_empty() && !is_same && Self::worktree_name_problem(path, name).is_none()
            }
            _ => true,
        }
    }

    /// Keeps the keys with a sheet that has no field of its own, and gives
    /// them back to what had them once it closes.
    pub(crate) fn hold_sheet_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shows_prompt() {
            return self.hold_prompt_focus(window, cx);
        }
        match &self.sheet {
            Some(Sheet::PreviewPullRequest(sheet)) if !sheet.pick.is_picking => self.focus_sheet(window, cx),
            Some(Sheet::Confirm { .. } | Sheet::CreateFork(_) | Sheet::ForkUse { .. } | Sheet::SwitchBranch { .. } | Sheet::KeyboardShortcuts | Sheet::Report { .. } | Sheet::AiConsent(..) | Sheet::CherryPick { .. } | Sheet::OpenWith(_) | Sheet::PullRequestEvent(_)) => {
                self.focus_sheet(window, cx);
            }
            Some(_) => {}
            None if self.sheet_behind.is_some() => {
                self.sheet = self.sheet_behind.take();
                self.settle_publish_account(cx);
                cx.notify();
            }
            None if self.ai_conflicts.is_shown() => self.focus_sheet(window, cx),
            None => {
                if let Some(Some(handle)) = self.focus_before_sheet.take() {
                    window.focus(&handle, cx);
                }
            }
        }
    }

    fn focus_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_before_sheet.is_none() {
            self.focus_before_sheet = Some(window.focused(cx));
            window.focus(&self.sheet_focus, cx);
        }
    }

    pub(crate) fn cancel_sheet(&mut self, cx: &mut Context<Self>) {
        use crate::discarding::Confirmed;
        if self.shows_prompt() {
            return self.cancel_prompt(cx);
        }
        if let Some(Sheet::CreateFork(crate::protection::ForkStep::Forking)) = &self.sheet {
            return;
        }
        if let Some(Sheet::Confirm { action: Confirmed::UpdateUpstream(path, _), .. }) = &self.sheet {
            let path = path.clone();
            self.ignore_upstream(&path);
        }
        // Hooks that stay don't keep Git LFS from the other repositories.
        if let Some(Sheet::Confirm { action: Confirmed::InitializeLfs { paths, answer: Some(answer) }, .. }) = &self.sheet {
            let (paths, answer) = (paths.clone(), espalier_git::LfsAnswer { replaces: false, ..answer.clone() });
            self.sheet = None;
            return self.initialize_lfs_now(paths, Some(answer), cx);
        }
        let stays = match &mut self.sheet {
            Some(Sheet::Provider(sheet)) => sheet.close_model(),
            // GitHub may have created it already.
            Some(Sheet::PullRequest(sheet)) => sheet.pick.close() || sheet.is_creating(),
            Some(Sheet::PreviewPullRequest(sheet)) => sheet.pick.close(),
            // What it writes is under way.
            Some(Sheet::RepositorySettings(sheet)) => sheet.is_saving,
            Some(Sheet::Publish(sheet)) => sheet.is_publishing,
            _ => false,
        };
        if !stays {
            self.sheet = None;
        }
        cx.notify();
    }

    /// What the sync button does now.
    pub(crate) fn sync_action(&self) -> Option<SyncAction> {
        let snapshot = self.snapshot.as_ref().ok()?;
        let action = SyncAction::for_status(&snapshot.status, &snapshot.remotes);
        // Diverged only because the app rewrote what was pushed.
        if let SyncAction::Pull { remote, ahead: ahead @ 1.., behind } = &action {
            let branch = snapshot.status.current_branch.as_deref().unwrap_or_default();
            if self.rewrite_lease(branch).is_some() {
                return Some(SyncAction::ForcePush { remote: remote.clone(), ahead: *ahead, behind: *behind });
            }
        }
        Some(action)
    }

    /// Fetches the current branch's remote, or the default one.
    pub(crate) fn fetch_now(&mut self, cx: &mut Context<Self>) {
        let Ok(s) = &self.snapshot else { return };
        let remotes = espalier_git::remotes_to_fetch(s.status.current_upstream_branch.as_deref(), &s.remotes, false);
        let Some(remote) = remotes.first().cloned() else { return };
        self.run(format!("Fetching {remote}"), cx, move |rt, path, opts| espalier_git::fetch_and_fast_forward(rt, path, &remotes, opts), |this, result| {
            if let Err(error) = result {
                this.notice = Some(Notice { message: describe_error(&error), is_error: true });
            }
        });
    }

    /// Pushes the current branch after a commit, publishing one that isn't
    /// on a remote yet.
    pub(crate) fn push_commits(&mut self, cx: &mut Context<Self>) {
        let Ok(snapshot) = &self.snapshot else { return };
        let Some(branch) = snapshot.status.current_branch.clone() else { return };
        let upstream = snapshot.status.current_upstream_branch.as_deref().filter(|_| snapshot.status.ahead_behind.is_some());
        let target = upstream.map(|u| split_upstream(u, &snapshot.remotes)).map(|(remote, name)| (remote, Some(name)));
        let Some((remote, name)) = target.or_else(|| Some((snapshot.remotes.first()?.clone(), None))) else {
            self.notice = Some(Notice { message: "The commit wasn't pushed: this repository has no remote.".into(), is_error: true });
            return;
        };
        let label = if name.is_some() { format!("Pushing {remote}") } else { format!("Publishing {branch}") };
        self.run(label, cx, move |rt, path, opts| push(rt, path, &remote, &branch, name.as_deref(), opts), |this, result| {
            if let Err(error) = result {
                if this.offer_fork(&error) {
                    return;
                }
                this.notice = Some(Notice { message: describe_error(&error), is_error: true });
            }
        });
    }

    /// Runs the sync button's action.
    pub(crate) fn run_sync(&mut self, cx: &mut Context<Self>) {
        let (Some(action), Ok(snapshot)) = (self.sync_action(), &self.snapshot) else { return };
        let branch = snapshot.status.current_branch.clone().unwrap_or_default();
        let upstream = snapshot.status.current_upstream_branch.clone();
        let remotes = snapshot.remotes.clone();
        let split = move || upstream.as_deref().map(|u| split_upstream(u, &remotes));
        let (label, job): (String, Box<dyn FnOnce(&espalier_git::GitRuntime, &std::path::Path, &ExecOptions) -> Result<(), GitError> + Send>) =
            match action {
                SyncAction::NoRemote => return self.open_publish_sheet(cx),
                SyncAction::DetachedHead => return,
                SyncAction::ForcePush { .. } => {
                    self.request_force_push(cx);
                    return;
                }
                SyncAction::PublishBranch { remote } => {
                    (format!("Publishing {branch}"), Box::new(move |rt, path, opts| push(rt, path, &remote, &branch, None, opts)))
                }
                SyncAction::Push { remote, .. } => {
                    let (name, remote_branch) = split().unwrap_or((remote.clone(), branch.clone()));
                    (format!("Pushing {remote}"), Box::new(move |rt, path, opts| push(rt, path, &name, &branch, Some(&remote_branch), opts)))
                }
                SyncAction::Pull { remote, .. } => {
                    let name = split().map(|(r, _)| r).unwrap_or(remote.clone());
                    (format!("Pulling {remote}"), Box::new(move |rt, path, opts| pull(rt, path, &name, opts)))
                }
                SyncAction::Fetch { .. } => {
                    self.fetch_now(cx);
                    return;
                }
            };
        self.run(label, cx, job, |this, result| {
            if let Err(error) = result {
                this.github.creates_after_push = false;
                if this.offer_fork(&error) {
                    return;
                }
                this.notice = Some(Notice { message: describe_error(&error), is_error: true });
            }
        });
    }

    /// Runs `job` with git off the main thread, showing `label` meanwhile,
    /// then hands its result to `done` and reads the repository again.
    pub(crate) fn run<T: Send + 'static>(
        &mut self,
        label: String,
        cx: &mut Context<Self>,
        job: impl FnOnce(&espalier_git::GitRuntime, &std::path::Path, &ExecOptions) -> Result<T, GitError> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, GitError>) + 'static,
    ) {
        let Some(runtime) = self.runtime.clone() else { return };
        if self.busy.is_some() {
            return;
        }
        let path = self.path.clone();
        self.busy = Some(label);
        self.notice = None;
        self.take_hook_abort();
        cx.notify();
        let task = cx.background_executor().spawn(async move { job(&runtime, &path, &ExecOptions::default()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.busy = None;
                done(this, result);
                if this.take_hook_abort() {
                    this.notice.take_if(|n| n.is_error);
                }
                // The operation may have left for another worktree.
                match this.next_worktree.take() {
                    Some(path) => this.switch_worktree(path, cx),
                    None => this.reload(),
                }
                this.finish_rewrite();
                if let Some(reference) = this.next_checkout.take() {
                    this.request_switch(&reference, cx);
                }
                if std::mem::take(&mut this.ai_conflicts.continues) {
                    this.continue_operation(cx);
                }
                if std::mem::take(&mut this.github.creates_after_push) {
                    this.open_new_pull_request(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // MARK: Drawing

    /// The Stashed Changes row under the files (StashedChangesRow's card).
    pub(crate) fn stashed_changes_row(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let snapshot = self.snapshot.as_ref().ok()?;
        let newest = snapshot.current_stashes().next()?.sha.clone();
        let count = snapshot.current_stashes().count();
        let t = self.theme;
        let d = &t.definition;
        let color = crate::sidebar::STASHES;
        let tint = |(l, dk): (f32, f32)| hsla(t.c(color.at_alpha(l, dk)));
        if d.is_frost() {
            let row = div()
                .id("stashed-changes")
                .h(px(crate::changes::row_height(&t) + 8.))
                .flex_shrink_0()
                .px(px(crate::changes::row_inset(&t) + crate::changes::ROW_PADDING))
                .flex()
                .items_center()
                .gap(px(crate::changes::row_spacing(&t)))
                .border_t_1()
                .border_color(t.col(d.line))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.show_place(crate::views::Place::Stash(newest.clone()), cx)))
                .child(crate::icons::icon(crate::icons::Icon::Stashes, 15., t.col(d.text2)))
                .child(sans(div().flex_1(), &t, espalier_theme::text_style::BODY, 500).child("Stashed Changes"))
                .children((count > 1).then(|| crate::style::mono(div(), &t, 11., 500).text_color(t.col(d.text3)).child(count.to_string())))
                .child(crate::icons::icon(crate::icons::Icon::ChevronRight, 10., t.col(d.text3)));
            return Some(row.into_any_element());
        }
        let mut row = div()
            .id("stashed-changes")
            .mx(px(8.))
            .mb(px(8.))
            .h(px(BANNER_HEIGHT))
            .pl(px(BANNER_LEADING))
            .pr(px(12.))
            .flex()
            .items_center()
            .gap(px(BANNER_SPACING))
            .rounded(px(d.radii.card))
            .bg(tint(BANNER_TINT))
            .hover(move |s| s.bg(tint(BANNER_HOVER_TINT)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.show_place(crate::views::Place::Stash(newest.clone()), cx)))
            .child(
                div()
                    .w(px(BANNER_MARK))
                    .flex()
                    .justify_center()
                    .child(crate::icons::icon(crate::icons::Icon::Stashes, BANNER_SYMBOL, t.col(d.text2))),
            )
            .child(sans(div().flex_1(), &t, espalier_theme::text_style::BODY, 600).child("Stashed Changes"))
            .children((count > 1).then(|| crate::changes::tinted_pill(&t, &count.to_string(), color)));
        row = row.child(crate::icons::icon(crate::icons::Icon::ChevronRight, 10., t.col(d.text3)));
        Some(row.into_any_element())
    }

    /// The notice under the toolbar, or the running operation's label.
    /// A success or a notice as a toast: a pillow bottom-centred over the
    /// content, its badge leaf for done (slate for a notice), its message,
    /// and a round close button. It goes after 5 seconds (Toasts.swift).
    pub(crate) fn toast_layer(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let notice = self.notice.clone().filter(|n| !n.is_error)?;
        if self.toast_shown.as_deref() != Some(notice.message.as_str()) {
            self.toast_shown = Some(notice.message.clone());
            let message = notice.message.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
                this.update(cx, |this, cx| {
                    if this.notice.as_ref().is_some_and(|n| n.message == message) {
                        this.notice = None;
                        this.toast_shown = None;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        let t = self.theme;
        let d = &t.definition;
        let leaf = espalier_theme::Dynamic::fixed(0x3E9A57, 0x338448);
        const HEIGHT: f32 = 50.;
        const BADGE: f32 = 30.;
        const CLOSE: f32 = 26.;
        const LIP: f32 = 3.;
        let pillow = div()
            .relative()
            .min_h(px(HEIGHT))
            .max_w(px(560.))
            .pl(px((HEIGHT - BADGE) / 2.))
            .pr(px((HEIGHT - CLOSE) / 2.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded_full()
            .bg(t.col(d.quiet_control))
            .shadow(crate::style::card_shadow(&t))
            .child(
                div()
                    .size(px(BADGE))
                    .flex_shrink_0()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hsla(t.c(leaf.at_alpha(0.16, 0.24))))
                    .child(crate::icons::icon(crate::icons::Icon::Check, BADGE * 0.5, t.col(leaf))),
            )
            .child(sans(div().min_w_0(), &t, espalier_theme::text_style::BODY, 500).text_color(t.col(d.text)).child(notice.message.clone()))
            .child(
                div()
                    .id("close-toast")
                    .size(px(CLOSE))
                    .flex_shrink_0()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(t.col(d.hover)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.notice = None;
                        this.toast_shown = None;
                        cx.notify();
                    }))
                    .child(crate::icons::icon(crate::icons::Icon::Close, 12., t.col(d.text2))),
            );
        // The lip: the pillow's shape in line2, 3 below it.
        let with_lip = div()
            .relative()
            .child(div().absolute().left_0().right_0().top(px(LIP)).bottom(px(-LIP)).rounded_full().bg(t.col(d.line2)))
            .child(pillow);
        Some(
            div()
                .absolute()
                .left(px(if self.is_sidebar_hidden() || self.shows_rail() { 0. } else { espalier_theme::metrics::columns::SIDEBAR.ideal }))
                .right_0()
                .bottom(px(24. + LIP))
                .flex()
                .justify_center()
                .child(with_lip.with_animation(
                    SharedString::from(format!("toast-{}", notice.message)),
                    gpui::Animation::new(std::time::Duration::from_millis(220)).with_easing(gpui::ease_out_quint()),
                    |el, delta| el.opacity(delta).mt(px(12. * (1. - delta))),
                ))
                .into_any_element(),
        )
    }

    /// An error as Espalier's alert: a card titled "Error" with git's
    /// message and Close (AlertCard.swift).
    pub(crate) fn alert_layer(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if self.sheet.is_some() {
            return None;
        }
        let notice = self.notice.as_ref().filter(|n| n.is_error)?;
        self.modal_card("Error".into(), Some(notice.message.clone()), SHEET_COMPACT_WIDTH, None, None, Some("Close".into()), true, cx.listener(|this, _, _, cx| {
            this.notice = None;
            cx.notify();
        }), cx)
    }

    /// The open sheet, over a scrim that covers the window.
    pub(crate) fn sheet_layer(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if self.shows_prompt() {
            return self.prompt_layer(cx);
        }
        let sheet = self.sheet.as_ref()?;
        let parts = self.repository_sheet_parts(cx);
        let (title, message, width, confirm, content): (String, Option<String>, f32, String, Option<Div>) = match sheet {
            Sheet::CloneRepository(_) | Sheet::CreateRepository(_) => parts?,
            Sheet::SignIn(sheet) => return self.sign_in_layer(sheet, cx),
            Sheet::Provider(sheet) => return self.provider_layer(sheet, cx),
            Sheet::PullRequest(sheet) => return self.pull_request_sheet(sheet, cx),
            Sheet::PreviewPullRequest(sheet) => return Some(self.preview_layer(sheet, cx)),
            Sheet::PullRequestEvent(sheet) => return Some(self.event_layer(sheet, cx)),
            Sheet::CustomTool(sheet) => return self.custom_tool_layer(sheet, cx),
            Sheet::OpenWith(sheet) => return self.open_with_layer(sheet, cx),
            Sheet::RepositorySettings(sheet) => return self.repository_settings_layer(sheet, cx),
            Sheet::Publish(sheet) => return self.publish_layer(sheet, cx),
            Sheet::CreateFork(step) => return self.fork_sheet(step, cx),
            Sheet::ForkUse { parent, fork, is_for_fork, .. } => (
                "How are you planning to use this fork?".into(),
                Some("This repository is a fork. How do you plan to use it?".into()),
                SHEET_STANDARD_WIDTH,
                "Continue".into(),
                Some(self.fork_use_content(parent, fork, *is_for_fork, cx)),
            ),
            Sheet::Alias { name, path } => {
                let (title, message, button, content) = self.alias_parts(name, path);
                (title, Some(message), SHEET_COMPACT_WIDTH, button, Some(content))
            }
            Sheet::AiConsent(disclosure, feature) => return self.consent_layer(disclosure, *feature, cx),
            Sheet::Report { title, message } => (title.clone(), Some(message.clone()), SHEET_COMPACT_WIDTH, "OK".into(), None),
            Sheet::KeyboardShortcuts => ("Keyboard Shortcuts".into(), None, SHEET_STANDARD_WIDTH, "Done".into(), Some(self.shortcuts_list())),
            Sheet::Confirm { title, message, button, action, .. } => {
                (title.clone(), Some(message.clone()), SHEET_COMPACT_WIDTH, button.clone(), self.confirm_option(action, cx))
            }
            Sheet::SwitchBranch { target, current, choice } => {
                let choices = [
                    (ChangesStrategy::LeaveOnCurrent, format!("Leave my changes on {current}"), "Your changes are stashed on this branch, ready for when you come back."),
                    (ChangesStrategy::Bring, format!("Bring my changes to {}", target.local_name()), "Your changes come with you to the other branch."),
                ];
                let mut list = div().flex().flex_col().gap(px(CHOICE_SPACING));
                for (strategy, title, description) in choices {
                    let id = if strategy == ChangesStrategy::Bring { "choice-bring" } else { "choice-leave" };
                    let choose = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                        if let Some(Sheet::SwitchBranch { choice, .. }) = &mut this.sheet {
                            *choice = strategy;
                        }
                        cx.notify();
                    });
                    list = list.child(self.choice_row(id, title, description, *choice == strategy, choose));
                }
                (
                    "Switch Branch".into(),
                    Some("You have changes on this branch. What would you like to do with them?".into()),
                    SHEET_STANDARD_WIDTH,
                    "Switch Branch".into(),
                    Some(list),
                )
            }
            Sheet::NewTag { name, error, label, .. } => {
                let content = self.name_sheet_content(name, error.as_deref());
                ("New Tag".into(), Some(format!("The tag goes on commit {label}.")), SHEET_COMPACT_WIDTH, "Create Tag".into(), Some(content))
            }
            Sheet::CherryPick { label, target, .. } => {
                let content = self.cherry_pick_targets(target.as_deref(), cx);
                ("Cherry-pick".into(), Some(format!("Choose the branch to copy {label} onto.")), SHEET_COMPACT_WIDTH, "Cherry-pick".into(), Some(content))
            }
            Sheet::Squash(sheet) => (sheet.title(), None, SHEET_STANDARD_WIDTH, sheet.title(), Some(self.squash_content(sheet, cx))),
            Sheet::GoToCommit(sheet) => ("Go to Commit".into(), None, SHEET_COMPACT_WIDTH, "Go".into(), Some(self.go_to_commit_content(sheet))),
            Sheet::CompareBranch(pick) => {
                ("Compare to Branch".into(), None, SHEET_STANDARD_WIDTH, "Compare".into(), Some(self.compare_branch_content(pick, cx)))
            }
            Sheet::AddWorktree(sheet) => {
                ("Add Worktree".into(), None, SHEET_STANDARD_WIDTH, "Create Worktree".into(), Some(self.add_worktree_content(sheet, cx)))
            }
            Sheet::RenameWorktree { name, path } => {
                let problem = Self::worktree_name_problem(path, name.read(cx).text());
                let delete = self.theme.definition.delete;
                let content = self
                    .name_sheet_content(name, None)
                    .children(problem.map(|p| self.icon_line(crate::icons::Icon::StatusInvalid, delete, delete, p)));
                let button = format!("Rename {}", path.file_name().unwrap_or_default().to_string_lossy());
                ("Rename Worktree".into(), None, SHEET_COMPACT_WIDTH, button, Some(content))
            }
            Sheet::RenameBranch { name, old, upstream } => {
                let warning = upstream.as_ref().map(|u| {
                    let text = format!("This branch tracks {u}. Renaming it won't change the branch's name on the remote.");
                    self.icon_line(crate::icons::Icon::StatusWarning, self.theme.definition.modified, self.theme.definition.text2, text)
                });
                let content = div().flex().flex_col().gap(px(SHEET_SPACING)).children(warning).child(self.branch_name_content(name, Some(old), cx));
                ("Rename Branch".into(), None, SHEET_STANDARD_WIDTH, "Rename".into(), Some(content))
            }
            Sheet::NewBranch { name, start, from_default } => {
                let content = div()
                    .flex()
                    .flex_col()
                    .gap(px(SHEET_SPACING))
                    .child(self.branch_name_content(name, None, cx))
                    .child(self.new_branch_base(start.as_ref(), *from_default, cx));
                ("Create a Branch".into(), None, SHEET_STANDARD_WIDTH, "Create Branch".into(), Some(content))
            }
        };
        self.sheet_card(title, message, width, confirm, content, cx)
    }

    /// A sheet's name field, and why the last name was refused.
    pub(crate) fn name_sheet_content(&self, name: &Entity<TextField>, error: Option<&str>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        {
            {
                let field = div()
                    .h(px(28.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(d.radii.small))
                    .bg(t.col(d.quiet))
                    .border_1()
                    .border_color(t.col(if error.is_some() { d.delete } else { d.line2 }))
                    .child(div().flex_1().child(name.clone()));
                let mut content = div().flex().flex_col().gap(px(6.)).child(field);
                if let Some(error) = error {
                    content = content.child(sans(div(), &t, 12.0, 500).text_color(t.col(d.delete)).child(error.to_string()));
                }
                content
            }
        }
    }

    /// A branch's name field, and what the typed name becomes or why it
    /// can't be used.
    fn branch_name_content(&self, name: &Entity<TextField>, renaming: Option<&str>, cx: &gpui::App) -> Div {
        let content = self.name_sheet_content(name, None);
        let Ok(s) = &self.snapshot else { return content };
        let (sanitized, mut messages) = validate_branch_name(name.read(cx).text(), s, renaming);
        messages.extend(self.branch_name_rule(&sanitized).map(|(text, is_warning)| (!is_warning, text)));
        content.children(messages.into_iter().map(|(is_error, text)| {
            let (glyph, color) = if is_error {
                (crate::icons::Icon::StatusInvalid, self.theme.definition.delete)
            } else {
                (crate::icons::Icon::StatusWarning, self.theme.definition.modified)
            };
            self.icon_line(glyph, color, color, text)
        }))
    }

    pub(crate) fn icon_line(&self, glyph: crate::icons::Icon, tint: espalier_theme::Dynamic, color: espalier_theme::Dynamic, text: String) -> Div {
        let t = &self.theme;
        div()
            .flex()
            .gap(px(6.))
            .child(div().pt(px(2.)).child(crate::icons::icon(glyph, 12., t.col(tint))))
            .child(sans(div().flex_1().min_w_0(), t, 12., 400).text_color(t.col(color)).child(text))
    }

    fn set_new_branch_base(&mut self, value: bool, cx: &mut Context<Self>) {
        if let Some(Sheet::NewBranch { from_default, .. }) = &mut self.sheet {
            *from_default = value;
        }
        cx.notify();
    }

    /// What a new branch starts from: a choice between the default branch
    /// and the current one, or a sentence saying it.
    fn new_branch_base(&self, start: Option<&(String, String, Option<String>)>, from_default: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let status = self.snapshot.as_ref().ok().map(|s| &s.status);
        let current = status.and_then(|s| s.current_branch.clone());
        if let (None, Some((_, default)), Some(current)) = (start, self.default_start(), &current) {
            let on_default = cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.set_new_branch_base(true, cx));
            let on_current = cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.set_new_branch_base(false, cx));
            return div()
                .flex()
                .flex_col()
                .gap(px(CHOICE_SPACING))
                .child(sans(div(), &t, 12., 600).text_color(t.col(d.text2)).child("Create branch based on…"))
                .child(self.choice_row(
                    "base-default",
                    default,
                    "The default branch in your repository. Pick this to start on something new that's not dependent on your current branch.",
                    from_default,
                    on_default,
                ))
                .child(self.choice_row(
                    "base-current",
                    current.clone(),
                    "The currently checked out branch. Pick this if you need to build on work done on this branch.",
                    !from_default,
                    on_current,
                ));
        }
        let explanation = match (start, &current, status.and_then(|s| s.current_tip.as_ref())) {
            (Some((_, short, Some(title))), ..) => format!("Your new branch will be based on the commit '{title}' ({short}) from your repository."),
            (Some((_, short, None)), ..) => format!("Your new branch will be based on the commit {short}."),
            (_, _, None) => "Your current branch has no commits yet, so creating a new branch renames it.".into(),
            (_, None, Some(tip)) => {
                format!("You're on a detached HEAD, not a branch, so your new branch will be based on the checked-out commit ({}).", &tip[..tip.len().min(7)])
            }
            (_, Some(name), _) => {
                let base = format!("Your new branch will be based on your currently checked out branch ({name}).");
                let has_default = self.snapshot.as_ref().is_ok_and(|s| s.default_ref.is_some());
                if has_default { format!("{base} {name} is the default branch for your repository.") } else { base }
            }
        };
        sans(div(), &t, 12., 400).text_color(t.col(d.text2)).child(explanation)
    }

    /// A confirmation's checkbox: deleting a branch's upstream with it, or
    /// not asking again.
    fn confirm_option(&self, action: &crate::discarding::Confirmed, cx: &mut Context<Self>) -> Option<Div> {
        use crate::discarding::Confirmed;
        let (is_on, label) = match action {
            Confirmed::DeleteBranch { upstream: Some(_), include_upstream, .. } => (*include_upstream, "Delete this branch on the remote"),
            _ if self.suppression(action).is_some() => (self.suppresses_question, "Do not show this message again"),
            _ => return None,
        };
        let t = &self.theme;
        let state = if is_on { crate::changes::Check::On } else { crate::changes::Check::Off };
        Some(
            div().flex().child(
                div()
                    .id("confirm-option")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(Sheet::Confirm { action: Confirmed::DeleteBranch { include_upstream, .. }, .. }) = &mut this.sheet {
                            *include_upstream = !*include_upstream;
                        } else {
                            this.suppresses_question = !this.suppresses_question;
                        }
                        cx.notify();
                    }))
                    .child(crate::changes::checkbox(t, state, true))
                    .child(sans(div(), t, espalier_theme::text_style::BODY, 400).child(label)),
            ),
        )
    }

    fn sheet_card(&self, title: String, message: Option<String>, width: f32, confirm: String, content: Option<Div>, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        use crate::discarding::Confirmed;
        // A sheet that only shows something has nothing to cancel.
        let cancel = (!matches!(self.sheet, Some(Sheet::KeyboardShortcuts | Sheet::Report { .. } | Sheet::ForkUse { .. }))).then(|| match &self.sheet {
            Some(Sheet::Confirm { action, .. }) => match action {
                Confirmed::SignIn(_) | Confirmed::InitializeLfs { answer: None, .. } | Confirmed::UpdateLfsFilters(_) => "Not Now".into(),
                Confirmed::InitializeLfs { .. } => "Don't Replace".into(),
                Confirmed::UpdateUpstream(..) => "Ignore".into(),
                _ => "Cancel".into(),
            },
            _ => "Cancel".into(),
        });
        self.modal_card(title, message, width, content, cancel, Some(confirm), self.can_confirm_sheet(cx), cx.listener(|this, _, _, cx| this.confirm_sheet(cx)), cx)
    }

    /// A modal card centred over a scrim: the title, the message, what's
    /// in it, and its buttons at the bottom right, the default last. It
    /// fades in as it settles (ModalLayerView.swift).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn modal_card(
        &self,
        title: String,
        message: Option<String>,
        width: f32,
        content: Option<Div>,
        cancel: Option<String>,
        confirm: Option<String>,
        can_confirm: bool,
        on_confirm: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let mut header = div().flex().flex_col().gap(px(SHEET_TITLE_SPACING)).child(sans(div(), &t, 17.0, 600).text_color(t.col(d.text)).child(title.clone()));
        if let Some(message) = message {
            for paragraph in message.split("\n\n") {
                header = header.child(sans(div().pt(px(2.)), &t, espalier_theme::text_style::BODY, 400).text_color(t.col(d.text2)).child(paragraph.to_string()));
            }
        }
        let sheet = self.sheet.as_ref().filter(|_| !self.shows_prompt());
        let alternative = match sheet {
            None if self.offers_another_account() => {
                let choose = cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.choose_another_account(cx));
                Some(self.sheet_button("alternative-sheet", "Choose Another Account".into(), false, choose).into_any_element())
            }
            Some(Sheet::Confirm { alternative: Some((label, _)), .. }) => {
                let answer = cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
                    if let Some(Sheet::Confirm { alternative: Some((_, action)), .. }) = this.sheet.take() {
                        this.run_confirmed(action, cx);
                    }
                    cx.notify();
                });
                Some(self.sheet_button("alternative-sheet", label.clone(), false, answer).into_any_element())
            }
            _ => None,
        };
        let is_working = match sheet {
            Some(Sheet::PullRequest(sheet)) => sheet.is_creating(),
            Some(Sheet::RepositorySettings(sheet)) => sheet.is_saving,
            Some(Sheet::Publish(sheet)) => sheet.is_publishing,
            _ => false,
        };
        let buttons = div()
            .pt(px(4.))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .children(is_working.then(|| div().mr_auto().child(self.spinner(14.))))
            .children(self.asks_about_hook().then(|| {
                let ignore = cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.ignore_hook_failure(cx));
                self.sheet_button("ignore-hook", "Ignore and Continue".into(), false, ignore)
            }))
            .children(cancel.map(|label| self.sheet_button("cancel-sheet", label, false, cx.listener(|this, _, _, cx| this.cancel_sheet(cx)))))
            .children(alternative)
            .children(confirm.map(|label| div().when(!can_confirm, |b| b.opacity(0.45)).child(self.sheet_button("confirm-sheet", label, true, on_confirm))));
        let card = div()
            .id("sheet")
            .w(px(width))
            .p(px(SHEET_PADDING))
            .flex()
            .flex_col()
            .gap(px(SHEET_SPACING))
            .rounded(px(22.))
            .bg(t.col(d.background))
            .shadow(crate::style::card_shadow(&t))
            // Clicks on the card stay on it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .children(content)
            .child(buttons);
        Some(self.over_scrim(&title, card, cx))
    }

    /// A sheet's card, over the window it dims.
    pub(crate) fn over_scrim(&self, title: &str, card: gpui::Stateful<Div>, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let d = &t.definition;
        div()
                .id("scrim")
                .key_context("Sheet")
                .track_focus(&self.sheet_focus)
                .on_action(cx.listener(|this, _: &crate::commands::ConfirmFront, _, cx| this.confirm_sheet(cx)))
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_center()
                .p(px(20.))
                .bg(t.col(d.scrim))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(card.with_animation(
                    SharedString::from(format!("modal-{title}")),
                    gpui::Animation::new(std::time::Duration::from_millis(220)).with_easing(gpui::ease_out_quint()),
                    |el, delta| el.opacity(delta),
                ))
                .into_any_element()
    }

    /// A ChoiceList row: the radio mark, the title, and its description.
    pub(crate) fn choice_row(
        &self,
        id: &'static str,
        title: String,
        description: impl IntoElement,
        selected: bool,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> gpui::Stateful<Div> {
        let t = self.theme;
        let d = &t.definition;
        let mark = if selected {
            div()
                .size(px(RADIO_SIZE))
                .flex_shrink_0()
                .rounded_full()
                .bg(t.col(d.palette.accent))
                .flex()
                .items_center()
                .justify_center()
                .child(div().size(px(CHOICE_DOT)).rounded_full().bg(t.col(d.palette.prominent_text)))
        } else {
            div().size(px(RADIO_SIZE)).flex_shrink_0().rounded_full().bg(t.col(d.background)).border(px(1.5)).border_color(t.col(d.line2))
        };
        let accent_border = hsla(t.c(d.palette.accent).with_alpha(0.35));
        div()
            .id(id)
            .px(px(CHOICE_H_PADDING))
            .py(px(CHOICE_V_PADDING))
            .flex()
            .items_start()
            .gap(px(CHOICE_MARK_SPACING))
            .rounded(px(d.radii.row))
            .border_1()
            .when(selected, |row| row.bg(t.col(d.selection)).border_color(accent_border))
            .when(!selected, |row| row.border_color(t.col(d.line)))
            .cursor_pointer()
            .on_click(on_click)
            .child(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(sans(div(), &t, espalier_theme::text_style::BODY, 500).text_color(t.col(d.text)).child(title))
                    .child(sans(div(), &t, 12.0, 400).text_color(t.col(d.text2)).child(description)),
            )
    }

    /// A sheet's button: the default one in the prominent fill on its lip.
    pub(crate) fn sheet_button(
        &self,
        id: &'static str,
        label: String,
        default: bool,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement {
        let t = self.theme;
        let d = &t.definition;
        let button = div().id(id).h(px(28.)).px(px(14.)).flex().items_center().rounded_full().cursor_pointer().on_click(on_click);
        if default {
            let lip = t.c(d.palette.prominent).blended(0.25, espalier_theme::Color::BLACK);
            sans(button, &t, espalier_theme::text_style::BODY, d.prominent_button_weight)
                .bg(t.col(d.palette.prominent))
                .border_b(px(d.control_lip))
                .border_color(hsla(lip))
                .text_color(t.col(d.palette.prominent_text))
                .child(label)
        } else {
            sans(button, &t, espalier_theme::text_style::BODY, 500)
                .bg(t.col(d.quiet_control))
                .shadow(crate::style::card_shadow(&t))
                .text_color(t.col(d.text))
                .child(label)
        }
    }
}

/// What the user is told when switching or creating a branch fails.
pub(crate) fn describe_branch_error(error: &GitError) -> String {
    match error {
        GitError::Failed { stderr, name, .. } if stderr.contains("would be overwritten") => {
            let action = match name.as_str() {
                "popStashEntry" => "restore stashed changes",
                "applyStashEntry" => "apply stashed changes",
                n if n.starts_with("checkout") => "check out",
                n if n.starts_with("merge") => "merge",
                n if n.starts_with("rebase") => "rebase",
                n if n.starts_with("cherryPick") => "cherry-pick",
                n if n.starts_with("pull") => "pull",
                _ => "continue",
            };
            // Git lists the files, each after a tab.
            let files: Vec<String> = stderr.lines().filter_map(|l| l.strip_prefix('\t')).map(|f| format!("• {}", f.trim_end())).collect();
            let mut message = format!("Can't {action} while your branch has uncommitted changes.");
            if !files.is_empty() {
                message += &format!(" These files would be overwritten:\n\n{}", files.join("\n"));
            }
            message
        }
        _ => describe_error(error),
    }
}
