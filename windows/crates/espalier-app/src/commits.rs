// What History does with a commit: its menu (Undo, Amend, Reset to
// Commit…, Check Out Commit, Revert Changes in Commit, Create Branch from
// Commit…, Create Tag…, Delete Tag…, Cherry-pick…, Copy SHA, Copy Tag),
// and dragging a commit onto another to squash it in, or between two to
// move it. Ported in part from the Mac's CommitContextMenu, HistoryActions
// and CommitDragging.

use espalier_git::{checkout_commit, cherry_pick, reorder, reset_to, revert, squash, switch_branch, ChangesStrategy, OperationResult};
use gpui::{div, prelude::*, px, Context, Div, SharedString, Window};

use crate::branches::{Notice, Sheet};
use crate::discarding::Confirmed;
use crate::menu::{MenuAction, MenuEntry};
use crate::style::{hsla, sans, ThemeExt};
use crate::views::MainWindow;

/// A commit being dragged in History.
#[derive(Clone)]
pub struct CommitDrag {
    pub sha: String,
    pub summary: SharedString,
}

impl Render for CommitDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(5.))
            .rounded_full()
            .bg(gpui::rgb(0x3b5bdb))
            .text_color(gpui::white())
            .text_size(px(12.))
            .child(self.summary.clone())
    }
}

/// Where a dragged commit goes on a row: onto it (squash), or above or
/// below it (move).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropZone {
    Above,
    Onto,
    Below,
}

impl MainWindow {
    fn short(sha: &str) -> String {
        sha.chars().take(7).collect()
    }

    /// Why the current branch's history can't be rewritten from `sha` on,
    /// or None: every commit from it to HEAD is on the branch, unpushed,
    /// and none of them a merge.
    pub(crate) fn rewrite_refusal(&self, sha: &str, verb: &str) -> Option<String> {
        let Ok(s) = &self.snapshot else { return Some("The repository couldn't be read.".into()) };
        if s.status.current_branch.is_none() {
            return Some(format!("Commits can be {verb} only on a branch."));
        }
        if s.in_progress.is_some() {
            return Some("Finish the operation in progress first.".into());
        }
        let Some(tip) = s.status.current_tip.as_deref() else { return Some("There are no commits.".into()) };
        // From HEAD down its first parents to `sha`.
        let mut at = tip.to_string();
        loop {
            let Some(commit) = s.commits.iter().find(|c| c.sha == at) else {
                return Some(format!("Only the checked-out branch's commits can be {verb}."));
            };
            if !s.local_commits.contains(&commit.sha) {
                return Some("Commits after this one have been pushed.".into());
            }
            if commit.is_merge_commit() {
                return Some(format!("Commits can't be {verb} across a merge commit."));
            }
            if commit.sha == sha {
                return None;
            }
            match commit.parent_shas.first() {
                Some(parent) => at = parent.clone(),
                None => return Some(format!("Only the checked-out branch's commits can be {verb}.")),
            }
        }
    }

    /// Whether `sha` is on the current branch's first-parent line.
    fn on_current_line(&self, sha: &str) -> bool {
        let Ok(s) = &self.snapshot else { return false };
        let mut at = s.status.current_tip.clone();
        while let Some(current) = at {
            if current == sha {
                return true;
            }
            at = s.commits.iter().find(|c| c.sha == current).and_then(|c| c.parent_shas.first().cloned());
        }
        false
    }

    pub(crate) fn commit_menu(&self, ix: usize) -> Vec<MenuEntry> {
        let Ok(snapshot) = &self.snapshot else { return Vec::new() };
        let Some(commit) = self.listed_commits(snapshot).get(ix) else { return Vec::new() };
        let sha = commit.sha.clone();
        let is_head = snapshot.status.current_tip.as_deref() == Some(sha.as_str());
        let idle = self.busy.is_none() && snapshot.in_progress.is_none();
        let item = |label: &str, action: MenuAction, enabled: bool| if enabled { MenuEntry::item(label, action) } else { MenuEntry::disabled(label, action) };
        let mut entries = Vec::new();
        if is_head {
            entries.push(item(
                if self.changes.amending.is_some() { "Stop Amending" } else { "Amend Commit…" },
                MenuAction::ToggleAmend,
                idle,
            ));
            entries.push(item("Undo Commit…", MenuAction::UndoCommit(sha.clone()), self.undoable_commit().is_some_and(|c| c.sha == sha)));
        }
        // Reset moves the branch back, keeping later commits' changes.
        let resettable = !is_head && idle && self.on_current_line(&sha) && self.reset_refusal(&sha).is_none();
        entries.push(item("Reset to Commit…", MenuAction::ResetToCommit(sha.clone()), resettable));
        entries.push(item("Check Out Commit", MenuAction::CheckoutCommit(sha.clone()), idle && !is_head));
        entries.push(item("Revert Changes in Commit", MenuAction::RevertCommit(sha.clone()), idle && self.on_current_line(&sha)));
        entries.push(MenuEntry::Separator);
        entries.push(item("Create Branch from Commit…", MenuAction::BranchFromCommit(sha.clone()), idle));
        entries.push(item("Create Tag…", MenuAction::TagCommit(sha.clone()), idle));
        if !commit.tags.is_empty() {
            entries.push(MenuEntry::Separator);
            for tag in &commit.tags {
                entries.push(item(&format!("Delete Tag {tag}…"), MenuAction::DeleteTag(tag.clone()), idle));
            }
        }
        entries.push(item("Cherry-pick…", MenuAction::CherryPick(sha.clone()), idle));
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::item("Copy SHA", MenuAction::Copy(sha.clone())));
        entries.push(item(
            if commit.tags.len() > 1 { "Copy Tags" } else { "Copy Tag" },
            MenuAction::Copy(commit.tags.join(" ")),
            !commit.tags.is_empty(),
        ));
        if self.github.link.is_some() {
            let url = self.commit_url(&sha);
            let enabled = url.is_some();
            entries.push(item("View on GitHub", MenuAction::OpenUrl(url.unwrap_or_default()), enabled));
        }
        entries
    }

    /// Reset needs only unpushed commits after `sha`.
    fn reset_refusal(&self, sha: &str) -> Option<String> {
        let s = self.snapshot.as_ref().ok()?;
        let mut at = s.status.current_tip.clone()?;
        while at != sha {
            if !s.local_commits.contains(&at) {
                return Some("Commits after this one have been pushed.".into());
            }
            at = s.commits.iter().find(|c| c.sha == at)?.parent_shas.first()?.clone();
        }
        None
    }

    // MARK: Intents

    fn report_operation(&mut self, result: Result<OperationResult, espalier_git::GitError>, done: String) {
        match result {
            Ok(OperationResult::Completed) => self.notice = Some(Notice { message: done, is_error: false }),
            Ok(OperationResult::AlreadyUpToDate) => {}
            Ok(OperationResult::Conflicts) => {
                self.place = crate::views::Place::Changes;
                self.notice = None;
            }
            Err(error) => self.notice = Some(Notice { message: crate::branches::describe_branch_error(&error), is_error: true }),
        }
    }

    pub(crate) fn request_reset(&mut self, sha: String, cx: &mut Context<Self>) {
        let Ok(s) = &self.snapshot else { return };
        let has_changes = !s.status.files.is_empty();
        let resetting = s.status.current_branch.as_ref().map(|b| format!("Resetting {b} to this commit")).unwrap_or_else(|| "Resetting to this commit".into());
        let what = format!("{resetting} undoes the commits after it. Their changes stay in Changes.");
        self.ask(crate::branches::Question {
            title: "Reset to Commit?".into(),
            message: if has_changes {
                format!("{what}\n\nYou have uncommitted changes, and resetting to an earlier commit might lose some of them.")
            } else {
                what
            },
            button: if has_changes { "Reset Anyway" } else { "Reset" }.into(),
            action: Confirmed::ResetTo { sha },
        }, cx);
    }

    pub(crate) fn reset_now(&mut self, sha: String, cx: &mut Context<Self>) {
        let branch = self.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone()).unwrap_or_else(|| "HEAD".into());
        let short = Self::short(&sha);
        self.run(
            "Resetting".into(),
            cx,
            move |rt, path, opts| reset_to(rt, path, &sha, opts),
            move |this, result| this.report_operation(result.map(|_| OperationResult::Completed), format!("Reset {branch} to {short}")),
        );
    }

    pub(crate) fn request_checkout_commit(&mut self, sha: String, cx: &mut Context<Self>) {
        self.ask(
            crate::branches::Question {
                title: "Check Out Commit?".into(),
                message: "Checking out a commit puts you on a detached HEAD, so you'll no longer be on any branch.".into(),
                button: "Check Out".into(),
                action: Confirmed::CheckOutCommit { sha },
            },
            cx,
        );
    }

    pub(crate) fn checkout_commit_now(&mut self, sha: String, cx: &mut Context<Self>) {
        if self.snapshot.as_ref().is_ok_and(|s| !s.status.files.is_empty()) {
            self.notice = Some(Notice { message: "Commit or stash your changes before checking out a commit.".into(), is_error: true });
            cx.notify();
            return;
        }
        let short = Self::short(&sha);
        self.run(
            "Checking out".into(),
            cx,
            move |rt, path, opts| checkout_commit(rt, path, &sha, opts),
            move |this, result| this.report_operation(result.map(|_| OperationResult::Completed), format!("Checked out commit {short}")),
        );
    }

    pub(crate) fn revert_now(&mut self, sha: String, cx: &mut Context<Self>) {
        let short = Self::short(&sha);
        self.run(
            "Reverting".into(),
            cx,
            move |rt, path, opts| revert(rt, path, &sha, opts),
            move |this, result| this.report_operation(result, format!("Reverted {short}")),
        );
    }

    pub(crate) fn open_branch_from_commit(&mut self, sha: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(name) = self.name_field("Branch name", window, cx) {
            let label = Self::short(&sha);
            let title = self.snapshot.as_ref().ok().and_then(|s| self.listed_commits(s).iter().find(|c| c.sha == sha)).map(|c| c.summary.clone());
            self.sheet = Some(Sheet::NewBranch { name, start: Some((sha, label, title)), from_default: false });
            cx.notify();
        }
    }

    pub(crate) fn open_new_tag(&mut self, sha: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(name) = self.name_field("Tag name", window, cx) {
            let label = Self::short(&sha);
            self.sheet = Some(Sheet::NewTag { name, error: None, sha, label });
            cx.notify();
        }
    }

    pub(crate) fn request_delete_tag(&mut self, name: String, cx: &mut Context<Self>) {
        self.ask(crate::branches::Question {
            title: format!("Delete Tag {name}?"),
            message: "The tag is deleted from this repository. A copy you've pushed stays on its remote.".into(),
            button: "Delete Tag".into(),
            action: Confirmed::DeleteTag { name },
        }, cx);
    }

    pub(crate) fn delete_tag_now(&mut self, name: String, cx: &mut Context<Self>) {
        self.run(
            format!("Deleting {name}"),
            cx,
            move |rt, path, opts| espalier_git::delete_tag(rt, path, &name, opts),
            |this, result| this.report_operation(result.map(|_| OperationResult::AlreadyUpToDate), String::new()),
        );
    }

    pub(crate) fn open_cherry_pick(&mut self, sha: String, cx: &mut Context<Self>) {
        let label = format!("commit {}", Self::short(&sha));
        self.sheet = Some(Sheet::CherryPick { shas: vec![sha], label, target: None });
        cx.notify();
    }

    /// Switches to `target` (changes must be committed or stashed first)
    /// and copies the commits onto it, oldest first.
    pub(crate) fn cherry_pick_onto(&mut self, mut shas: Vec<String>, target: String, cx: &mut Context<Self>) {
        let Ok(s) = &self.snapshot else { return };
        let current = s.status.current_branch.clone();
        if current.as_deref() != Some(target.as_str()) && !s.status.files.is_empty() {
            self.notice = Some(Notice { message: format!("Commit or stash your changes before cherry-picking onto {target}."), is_error: true });
            cx.notify();
            return;
        }
        // Oldest first: History lists newest first.
        let order = |sha: &String| s.commits.iter().position(|c| &c.sha == sha).unwrap_or(0);
        shas.sort_by_key(|sha| std::cmp::Reverse(order(sha)));
        let count = shas.len();
        let switch_to = (current.as_deref() != Some(target.as_str())).then(|| target.clone());
        self.run(
            "Cherry-picking".into(),
            cx,
            move |rt, path, opts| {
                if let Some(branch) = &switch_to {
                    switch_branch(rt, path, branch, ChangesStrategy::Bring, opts)?;
                }
                cherry_pick(rt, path, &shas, opts)
            },
            move |this, result| {
                let what = if count == 1 { "1 commit".to_string() } else { format!("{count} commits") };
                this.report_operation(result, format!("Cherry-picked {what} onto {target}"));
            },
        );
    }

    /// The Cherry-pick sheet's branches: every local branch, the one
    /// chosen highlighted.
    pub(crate) fn cherry_pick_targets(&self, chosen: Option<&str>, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let mut list = div().flex().flex_col().gap(px(2.)).max_h(px(280.));
        let Ok(s) = &self.snapshot else { return list };
        for branch in &s.branches {
            let name = branch.name.clone();
            let selected = chosen == Some(name.as_str());
            let color = s.branch_color(&name).unwrap_or(d.trunk());
            list = list.child(
                div()
                    .id(SharedString::from(format!("pick-target-{name}")))
                    .h(px(30.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(d.radii.row))
                    .cursor_pointer()
                    .when(selected, |r| r.bg(t.col(d.selection)))
                    .when(!selected, |r| r.hover(|s| s.bg(t.col(d.hover))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Sheet::CherryPick { target, .. }) = &mut this.sheet {
                            *target = Some(name.clone());
                        }
                        cx.notify();
                    }))
                    .child(div().size(px(8.)).rounded_full().bg(t.col(color)))
                    .child(sans(div().flex_1().truncate(), &t, 13.0, if branch.is_current { 600 } else { 500 }).text_color(t.col(d.text)).child(branch.name.clone()))
                    .when(branch.is_current, |r| r.child(sans(div(), &t, 11.0, 400).text_color(t.col(d.text3)).child("Current"))),
            );
        }
        list
    }

    // MARK: Dragging

    /// A dragged commit dropped on a row: squashed into it, or moved
    /// above or below it.
    pub(crate) fn drop_commit(&mut self, dragged: &CommitDrag, target_ix: usize, zone: DropZone, cx: &mut Context<Self>) {
        let Ok(s) = &self.snapshot else { return };
        let Some(target) = self.listed_commits(s).get(target_ix).cloned() else { return };
        if target.sha == dragged.sha {
            return;
        }
        // Both ends must be rewritable: the older one bounds the rewrite.
        let older = {
            let pos = |sha: &str| s.commits.iter().position(|c| c.sha == sha).unwrap_or(0);
            if pos(&dragged.sha) > pos(&target.sha) { dragged.sha.clone() } else { target.sha.clone() }
        };
        let verb = if zone == DropZone::Onto { "squashed" } else { "reordered" };
        if let Some(reason) = self.rewrite_refusal(&older, verb) {
            self.notice = Some(Notice { message: format!("Can't {}. {reason}", if zone == DropZone::Onto { "squash" } else { "reorder" }), is_error: true });
            cx.notify();
            return;
        }
        let sha = dragged.sha.clone();
        match zone {
            DropZone::Onto => {
                let summary = target.summary.clone();
                let onto = target.sha.clone();
                self.begin_rewrite();
                self.run(
                    "Squashing".into(),
                    cx,
                    move |rt, path, opts| squash(rt, path, &[sha], &onto, "", opts),
                    move |this, result| this.report_operation(result, format!("Squashed into {summary}")),
                );
            }
            DropZone::Above | DropZone::Below => {
                // "Below" a row is just before it in history; above it is
                // below the row over it, or the top.
                let before = match zone {
                    DropZone::Below => Some(target.sha.clone()),
                    _ => target_ix.checked_sub(1).and_then(|i| self.listed_commits(s).get(i)).map(|c| c.sha.clone()).filter(|c| *c != sha),
                };
                let before = match (zone, before) {
                    (DropZone::Above, None) if target_ix == 0 => None,
                    (DropZone::Above, None) => return,
                    (_, b) => b,
                };
                self.begin_rewrite();
                self.run(
                    "Reordering".into(),
                    cx,
                    move |rt, path, opts| reorder(rt, path, &[sha], before.as_deref(), opts),
                    move |this, result| this.report_operation(result, "Reordered commits".into()),
                );
            }
        }
    }

    /// A row's three drop zones over it, shown while a commit is dragged.
    pub(crate) fn drop_zones(&self, ix: usize, row_height: f32, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let accent = t.definition.palette.accent;
        let zone = |zone: DropZone, top: f32, height: f32, cx: &mut Context<Self>| {
            let id = SharedString::from(format!("drop-{ix}-{zone:?}"));
            let mut el = div().id(id).absolute().left_0().right_0().top(px(top)).h(px(height));
            el = match zone {
                DropZone::Onto => el.rounded(px(t.definition.radii.row)).drag_over::<CommitDrag>(move |s, _, _, _| {
                    s.border_1().border_dashed().border_color(t.col(accent)).bg(hsla(t.c(accent.at_alpha(0.1, 0.16))))
                }),
                DropZone::Above => el.drag_over::<CommitDrag>(move |s, _, _, _| s.border_t_2().border_color(t.col(accent))),
                DropZone::Below => el.drag_over::<CommitDrag>(move |s, _, _, _| s.border_b_2().border_color(t.col(accent))),
            };
            el.on_drop(cx.listener(move |this, dragged: &CommitDrag, _, cx| this.drop_commit(dragged, ix, zone, cx)))
        };
        let edge = (row_height * 0.25).round();
        div()
            .absolute()
            .inset_0()
            .child(zone(DropZone::Above, 0., edge, cx))
            .child(zone(DropZone::Onto, edge, row_height - edge * 2., cx))
            .child(zone(DropZone::Below, row_height - edge, edge, cx))
    }
}

