// Undoing the last squash, reorder, cherry-pick or revert (OperationOutcomes),
// the toast that offers it (Toasts), cherry-picking onto a branch
// (CherryPickTargetSheet, SidebarDropTargets), and asking before commits
// are left behind.

use std::path::PathBuf;
use std::time::Duration;

use espalier_git::{
    cherry_pick_onto, commits_left_behind, create_stash_entry, undo_operation, CherryPickTarget, ExecOptions, GitError, OperationResult, OperationUndo, StartedOperation,
    UndoOffer, Undoable, UndoableKind,
};
use gpui::{div, AnimationExt, prelude::*, px, AnyElement, Context, Pixels, Point, SharedString, Stateful, Window};

use crate::branches::{describe_branch_error, Notice, Question, Sheet, Tone};
use crate::commits::CommitDrag;
use crate::discarding::Confirmed;
use crate::formatting::count;
use crate::icons::{icon, Icon};
use crate::style::{card_shadow, hsla, sans, ThemeExt};
use crate::views::{MainWindow, Place};
use espalier_theme::{metrics, text_style, Dynamic};

const LEAF: Dynamic = Dynamic::fixed(0x3E9A57, 0x338448);
const SLATE: Dynamic = Dynamic::fixed(0x6B7A90, 0x5B6A80);
const TOAST_WIDTH: f32 = 560.;
const TOAST_BOTTOM: f32 = 24.;
const LIP: f32 = 3.;
const HINT_WIDTH: f32 = 260.;

/// An operation stopped on conflicts, and what to say once it's done.
#[derive(Clone)]
pub struct Stopped {
    path: PathBuf,
    pub operation: StartedOperation,
    pub done: String,
}

#[derive(Default)]
pub struct UndoState {
    stopped: Option<Stopped>,
    /// The last operation's undo, and the message that said it was done.
    candidate: Option<(PathBuf, OperationUndo, String)>,
    is_offered: bool,
}

/// The toast on screen, and the timer that closes it.
#[derive(Default)]
pub struct ToastState {
    message: Option<String>,
    timer: u64,
}

/// Where a detached HEAD is left for.
#[derive(Clone, Debug)]
pub enum Leave {
    Branch(String),
    Commit(String),
}

pub fn commits(n: usize) -> String {
    format!("{} {}", count(n), if n == 1 { "commit" } else { "commits" })
}

impl MainWindow {
    // MARK: The undo

    /// Notes how an operation ended: its undo when it's done, its way back
    /// when it stopped on conflicts.
    pub(crate) fn note_undoable(&mut self, done: Option<Undoable>, message: &str) {
        let Some(done) = done else { return };
        let path = self.path.clone();
        self.undo.stopped = (done.result == OperationResult::Conflicts).then(|| Stopped { path: path.clone(), operation: done.operation, done: message.to_string() });
        self.undo.candidate = done.undo.map(|undo| (path, undo, message.to_string()));
        self.undo.is_offered = false;
    }

    /// The operation this repository is stopped in, if the app began it.
    pub(crate) fn stopped_operation(&self) -> Option<Stopped> {
        self.undo.stopped.clone().filter(|s| s.path == self.path)
    }

    /// Decides on every read of the repository whether the undo is safe.
    /// Once its branch moves on, it's never offered again.
    pub(crate) fn reconcile_undo(&mut self) {
        let Ok(s) = &self.snapshot else { return };
        if s.in_progress.is_none() {
            self.undo.stopped.take_if(|s| s.path == self.path);
        }
        let offer = self.undo.candidate.as_ref().map(|(path, undo, _)| if *path == self.path { undo.offer(&s.status) } else { UndoOffer::Expired });
        self.undo.is_offered = offer == Some(UndoOffer::Offered) && s.in_progress.is_none();
        if offer == Some(UndoOffer::Expired) {
            self.undo.candidate = None;
        }
    }

    pub(crate) fn offered_undo(&self) -> Option<&OperationUndo> {
        self.undo.candidate.as_ref().filter(|_| self.undo.is_offered && self.busy.is_none()).map(|(_, undo, _)| undo)
    }

    pub(crate) fn undo_last_operation(&mut self, cx: &mut Context<Self>) {
        let Some(undo) = self.offered_undo().cloned() else { return };
        let Ok(s) = &self.snapshot else { return };
        let leave_for = Self::branch_after_deleting(s, &undo.operation.branch);
        let message = undo.undone_message();
        if matches!(undo.operation.kind, UndoableKind::Squash | UndoableKind::Reorder) {
            self.begin_rewrite();
        }
        self.run(
            format!("Undoing {}", undo.operation.kind.title().to_lowercase()),
            cx,
            move |rt, path, opts| undo_operation(rt, path, &undo, leave_for.as_ref(), opts),
            move |this, result| match result {
                Ok(()) => {
                    this.undo.candidate = None;
                    this.notice = message.map(Notice::done);
                }
                Err(error) => this.notice = Some(Notice::error(describe_branch_error(&error))),
            },
        );
    }

    // MARK: The toast

    /// Closes the toast 5 seconds from now, or 15 when it has an Undo.
    fn time_toast(&mut self, has_undo: bool, cx: &mut Context<Self>) {
        self.toast.timer += 1;
        let timer = self.toast.timer;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(if has_undo { 15 } else { 5 })).await;
            this.update(cx, |this, cx| {
                if this.toast.timer == timer {
                    this.close_toast(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn close_toast(&mut self, cx: &mut Context<Self>) {
        self.toast.timer += 1;
        self.toast.message = None;
        self.notice.take_if(|n| n.tone != Tone::Error);
        cx.notify();
    }

    /// A success or a notice as a toast, bottom-centred over the content: a
    /// pillow whose badge is leaf for done and slate for a notice, or in
    /// Frost a capsule. The time it stays starts over once the pointer
    /// leaves it.
    pub(crate) fn toast_layer(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(notice) = self.notice.clone().filter(|n| n.tone != Tone::Error) else {
            self.toast.message = None;
            return None;
        };
        let has_undo = self.offered_undo().is_some() && self.undo.candidate.as_ref().is_some_and(|(_, _, m)| *m == notice.message);
        if self.toast.message.as_deref() != Some(notice.message.as_str()) {
            self.toast.message = Some(notice.message.clone());
            self.time_toast(has_undo, cx);
        }
        let t = self.theme;
        let d = &t.definition;
        let is_frost = d.is_frost();
        let (height, close, lead) = if is_frost { (44., 22., 20.) } else { (50., 26., 30.) };
        let (glyph, mood) = if notice.tone == Tone::Done { (Icon::Check, LEAF) } else { (Icon::Info, SLATE) };
        let badge = div().size(px(lead)).flex_shrink_0().rounded_full().flex().items_center().justify_center();
        let badge = if is_frost {
            let (glyph, color) = if notice.tone == Tone::Done { (Icon::StatusClean, d.add) } else { (Icon::Info, d.text2) };
            badge.child(icon(glyph, 17., t.col(color)))
        } else {
            badge.bg(hsla(t.c(mood.at_alpha(0.16, 0.24)))).child(icon(glyph, lead * 0.5, t.col(mood)))
        };
        let undo = has_undo.then(|| {
            self.quiet_button("undo-toast", "")
                .flex_shrink_0()
                .on_click(cx.listener(|this, _, _, cx| this.undo_last_operation(cx)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon(Icon::Undo, 12., t.col(d.text2)))
                        .child("Undo")
                        .child(self.key_cap(&crate::commands::shortcut_label("ctrl-z"))),
                )
        });
        let card = div()
            .id("toast")
            .relative()
            .occlude()
            .min_h(px(height))
            .max_w(px(TOAST_WIDTH))
            .pl(px((height - lead) / 2.))
            .pr(px((height - close) / 2.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(if is_frost { 8. } else { 12. }))
            .rounded_full()
            .bg(t.col(d.quiet_control))
            .shadow(card_shadow(&t))
            .on_hover(cx.listener(move |this, is_over: &bool, _, cx| {
                if *is_over {
                    this.toast.timer += 1;
                } else {
                    this.time_toast(has_undo, cx);
                }
            }))
            .child(badge)
            .child(sans(div().min_w_0(), &t, text_style::BODY, if is_frost { 400 } else { 500 }).text_color(t.col(d.text)).child(notice.message.clone()))
            .children(undo)
            .child(
                div()
                    .id("close-toast")
                    .size(px(close))
                    .flex_shrink_0()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(t.col(d.hover)))
                    .tooltip(crate::tooltip::tooltip(&t, "Close"))
                    .on_click(cx.listener(|this, _, _, cx| this.close_toast(cx)))
                    .child(icon(Icon::Close, if is_frost { 11. } else { 12. }, t.col(d.text2))),
            );
        let left = if self.is_sidebar_hidden() || self.shows_rail() { 0. } else { metrics::columns::SIDEBAR.ideal };
        // The lip: the pillow's shape in line2, 3 below it.
        let lip = (!is_frost).then(|| div().absolute().left_0().right_0().top(px(LIP)).bottom(px(-LIP)).rounded_full().bg(t.col(d.line2)));
        let shown = div().relative().children(lip).child(card).with_animation(
            SharedString::from(format!("toast-{}", notice.message)),
            gpui::Animation::new(Duration::from_millis(220)).with_easing(gpui::ease_out_quint()),
            |el, delta| el.opacity(delta).mt(px(12. * (1. - delta))),
        );
        Some(div().absolute().left(px(left)).right_0().bottom(px(TOAST_BOTTOM + LIP)).flex().justify_center().child(shown).into_any_element())
    }

    // MARK: Cherry-picking

    /// The Cherry-pick sheet, for commits of History.
    pub(crate) fn open_cherry_pick(&mut self, shas: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone().filter(|_| !shas.is_empty()) else { return };
        let is_on_current = shas.iter().all(|sha| espalier_git::is_ancestor(&runtime, &self.path, sha, "HEAD", &ExecOptions::default()).unwrap_or(false));
        let pick = self.cherry_pick_branches(window, cx);
        self.sheet = Some(Sheet::CherryPick { shas, pick, is_on_current });
        cx.notify();
    }

    pub(crate) fn cherry_pick_title(shas: &[String]) -> String {
        format!("Cherry-pick {} to a branch", commits(shas.len()))
    }

    /// The sheet's button, naming the branch chosen.
    pub(crate) fn cherry_pick_button(&self, shas: &[String], target: Option<&str>, creates: bool) -> String {
        let n = shas.len();
        let commits = format!("Cherry-pick {} {}", count(n), if n == 1 { "Commit" } else { "Commits" });
        match self.snapshot.as_ref().ok().zip(target).and_then(|(s, r)| s.branch_at(r)) {
            _ if creates => "Cherry-pick to New Branch".into(),
            Some((name, _)) => format!("{commits} to {name}…"),
            None => commits,
        }
    }

    /// Commits aren't copied onto the branch they're from.
    pub(crate) fn can_cherry_pick(&self, target: Option<&str>, is_on_current: bool) -> bool {
        let current = self.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.as_ref()).map(|b| format!("refs/heads/{b}"));
        target.is_some_and(|t| !(is_on_current && current.as_deref() == Some(t)))
    }

    /// Copies the commits onto the branch `reference` names in full.
    pub(crate) fn cherry_pick_to(&mut self, shas: Vec<String>, reference: &str, cx: &mut Context<Self>) {
        if let Some(target) = self.snapshot.as_ref().ok().and_then(|s| s.checkout_target(reference)) {
            self.request_cherry_pick(shas, CherryPickTarget::Branch(target), false, cx);
        }
    }

    pub(crate) fn request_cherry_pick(&mut self, shas: Vec<String>, target: CherryPickTarget, stashes: bool, cx: &mut Context<Self>) {
        let Ok(s) = &self.snapshot else { return };
        if self.busy.is_some() || shas.is_empty() {
            return;
        }
        let files: Vec<String> = s.status.files.iter().map(|f| f.path.clone()).collect();
        let current = s.status.current_branch.clone();
        if !files.is_empty() && !(stashes && current.is_some()) {
            return self.ask_to_stash("cherry-pick", &files, Confirmed::CherryPick { shas, target }, cx);
        }
        // Oldest first: History lists the newest first.
        let listed = self.listed_commits(s);
        let mut ordered = shas;
        ordered.reverse();
        ordered.sort_by_key(|sha| std::cmp::Reverse(listed.iter().position(|c| c.sha == *sha)));
        let n = ordered.len();
        self.run(
            "Cherry-picking".into(),
            cx,
            move |rt, path, opts| {
                if let (true, false, Some(branch)) = (stashes, files.is_empty(), &current) {
                    create_stash_entry(rt, path, branch, opts)?;
                }
                cherry_pick_onto(rt, path, &ordered, &target, opts)
            },
            move |this, result| {
                let message = result.as_ref().map(|done| format!("Copied {} to {}.", commits(n), done.operation.branch)).unwrap_or_default();
                this.finish_undoable(result, message);
            },
        );
    }

    /// Says how a cherry-pick or a continued operation ended, and shows the
    /// commit it made.
    pub(crate) fn finish_undoable(&mut self, result: Result<Undoable, GitError>, message: String) {
        match result {
            Ok(done) => {
                self.select_next = done.undo.as_ref().map(|u| u.result_tip.clone());
                let result = done.result;
                self.note_undoable(Some(done), &message);
                self.finish_without_cx(Ok(result), message, String::new());
            }
            Err(error) => self.notice = Some(Notice::error(describe_branch_error(&error))),
        }
    }

    /// Asks whether to stash the uncommitted changes `verb` can't run with.
    /// On a detached HEAD there's no branch to stash them on.
    pub(crate) fn ask_to_stash(&mut self, verb: &str, listed: &[String], action: Confirmed, cx: &mut Context<Self>) {
        const MAXIMUM_ITEMS: usize = 10;
        let mut message = format!("Can't {verb} while your branch has uncommitted changes.");
        if !listed.is_empty() {
            let mut lines: Vec<String> = listed.iter().take(MAXIMUM_ITEMS).map(|f| format!("• {f}")).collect();
            if listed.len() > MAXIMUM_ITEMS {
                lines.push(format!("and {} more", count(listed.len() - MAXIMUM_ITEMS)));
            }
            message.push_str(&format!(" These files would be overwritten:\n\n{}", lines.join("\n")));
        }
        if self.snapshot.as_ref().is_ok_and(|s| s.status.current_branch.is_none()) {
            self.notice = Some(Notice::error(message));
        } else {
            self.sheet = Some(Sheet::Confirm {
                title: "Error".into(),
                message: format!("{message}\n\nYou can stash your changes now and restore them afterward."),
                button: "Stash Changes and Continue".into(),
                action,
                alternative: None,
            });
        }
        cx.notify();
    }

    fn takes_commit_drops(&self) -> bool {
        self.busy.is_none() && self.snapshot.as_ref().is_ok_and(|s| s.in_progress.is_none())
    }

    /// Lets a branch's row take commits dragged from History.
    pub(crate) fn commit_drop_target(&self, row: Stateful<gpui::Div>, reference: String, is_current: bool, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        if is_current || !self.takes_commit_drops() {
            return row;
        }
        let wash = hsla(self.theme.c(self.theme.definition.palette.accent.at_alpha(0.16, 0.24)));
        row.drag_over::<CommitDrag>(move |s, _, _, _| s.bg(wash))
            .on_drop(cx.listener(move |this, dragged: &CommitDrag, _, cx| this.cherry_pick_to(dragged.shas.clone(), &reference, cx)))
    }

    /// "New Branch…", shown in the sidebar while commits are dragged.
    pub(crate) fn new_branch_drop_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !cx.has_active_drag() || !self.takes_commit_drops() {
            return None;
        }
        let wash = hsla(self.theme.c(self.theme.definition.palette.accent.at_alpha(0.16, 0.24)));
        Some(
            self.label_row(0, Icon::CreateRepository, "New Branch…".into())
                .id("new-branch-drop")
                .drag_over::<CommitDrag>(move |s, _, _, _| s.bg(wash))
                .on_drop(cx.listener(|this, dragged: &CommitDrag, window, cx| this.open_branch_for_picks(dragged.shas.clone(), "", window, cx)))
                .into_any_element(),
        )
    }

    // MARK: Leaving a detached HEAD

    /// Asks before leaving commits that no branch, tag or remote branch
    /// has. Whether it asked.
    pub(crate) fn asks_to_leave(&mut self, leave: Leave, cx: &mut Context<Self>) -> bool {
        let (Ok(s), Some(runtime)) = (&self.snapshot, &self.runtime) else { return false };
        let (None, Some(head)) = (&s.status.current_branch, &s.status.current_tip) else { return false };
        let target = match &leave {
            Leave::Branch(target) | Leave::Commit(target) => target,
        };
        let n = commits_left_behind(runtime, &self.path, head, target, &ExecOptions::default());
        if n == 0 {
            return false;
        }
        let (title, message) = if n == 1 {
            ("Leave a Commit Behind?".to_string(), "The commit you're on isn't on any branch. If you switch away, it's left behind, and Git eventually deletes it. To keep it, create a branch from it first.".to_string())
        } else {
            (
                format!("Leave {n} Commits Behind?"),
                format!("The commit you're on and {} before it aren't on any branch. If you switch away, they're left behind, and Git eventually deletes them. To keep them, create a branch from here first.", n - 1),
            )
        };
        self.ask(Question { title, message, button: "Switch Anyway".into(), action: Confirmed::Leave(leave) }, cx);
        true
    }

    // MARK: Hidden whitespace

    /// Lines can't be chosen in a diff that hides whitespace changes, so a
    /// click on its gutter offers to show them.
    pub(crate) fn show_whitespace_hint(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.place == Place::Changes && self.store.diff.hides_whitespace_in_changes && !self.changes.committing {
            self.whitespace_hint = Some(at);
            cx.notify();
        }
    }

    pub(crate) fn show_whitespace(&mut self, cx: &mut Context<Self>) {
        self.whitespace_hint = None;
        self.change_diff_preferences(|p| p.hides_whitespace_in_changes = false, cx);
        cx.notify();
    }

    pub(crate) fn whitespace_hint_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.whitespace_hint?;
        let t = self.theme;
        let d = &t.definition;
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.whitespace_hint = None;
            cx.notify();
        };
        let card = div()
            .w(px(HINT_WIDTH))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .border_1()
            .border_color(t.col(d.line))
            .shadow(card_shadow(&t))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(sans(div(), &t, text_style::HEADLINE, 700).text_color(t.col(d.text)).child("Show whitespace changes?"))
            .child(sans(div(), &t, 12., 400).text_color(t.col(d.text2)).child("Selecting lines is disabled when hiding whitespace changes."))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(self.small_button("whitespace-cancel", "Cancel").on_click(cx.listener(move |this, _, _, cx| close(this, cx))))
                    .child(
                        sans(div(), &t, 12., 600)
                            .id("whitespace-show")
                            .flex_shrink_0()
                            .h(px(metrics::control::SMALL))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .cursor_pointer()
                            .bg(t.col(d.palette.accent))
                            .text_color(gpui::white())
                            .hover(|s| s.opacity(0.9))
                            .child("Show Whitespace")
                            .on_click(cx.listener(|this, _, _, cx| this.show_whitespace(cx))),
                    ),
            );
        Some(
            div()
                .id("whitespace-hint")
                .occlude()
                .absolute()
                .inset_0()
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| close(this, cx)))
                .child(gpui::anchored().position(at).snap_to_window_with_margin(px(8.)).child(card))
                .into_any_element(),
        )
    }
}
