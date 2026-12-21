// Switching and creating branches, restoring stashed changes, and the
// toolbar's sync button: the intents, which run git off the main thread,
// and the sheets they ask with (DecisionSheet, the New Branch sheet, and
// SheetScaffold's frame), drawn as a card over a scrim.

use espalier_git::{
    create_branch, describe_sync_error, fetch, pop_stash, pull, push, split_upstream, switch_branch, ChangesStrategy, ExecOptions, GitError,
    SwitchOutcome, SyncAction,
};
use gpui::{div, prelude::*, px, AnimationExt, Context, Div, Entity, Focusable, MouseButton, SharedString, Window};

use crate::style::{hsla, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::MainWindow;

/// SheetScaffold's padding, and between its header, content and buttons.
const SHEET_PADDING: f32 = 24.;
const SHEET_SPACING: f32 = 20.;
/// Between a sheet's title and message.
const SHEET_TITLE_SPACING: f32 = 4.;
/// Metrics.Sheet's widths.
const SHEET_COMPACT_WIDTH: f32 = 420.;
const SHEET_STANDARD_WIDTH: f32 = 520.;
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
    SwitchBranch { target: String, current: String, choice: ChangesStrategy },
    /// "New Branch": its name, and why the last try was refused.
    NewBranch { name: Entity<TextField>, error: Option<String>, start: Option<(String, String)> },
    /// "New Tag": its name on a commit (its SHA, and the short SHA shown).
    NewTag { name: Entity<TextField>, error: Option<String>, sha: String, label: String },
    /// "Cherry-pick": the commits, and the branch picked to put them on.
    CherryPick { shas: Vec<String>, label: String, target: Option<String> },
    /// "Restore Stashed Changes?"
    RestoreStash { sha: String, branch: String },
    /// "Clone a Repository".
    CloneRepository(crate::home::CloneSheet),
    /// "Create a New Repository".
    CreateRepository(crate::home::CreateSheet),
    /// A question before something that can't be taken back.
    Confirm { title: String, message: String, button: String, action: crate::discarding::Confirmed },
}

/// A message under the toolbar after something failed or needs a word.
#[derive(Clone, Debug)]
pub struct Notice {
    pub message: String,
    pub is_error: bool,
}

impl MainWindow {
    // MARK: Intents

    /// Switches to the local branch `target`, asking first what to do with
    /// uncommitted changes.
    pub(crate) fn request_switch(&mut self, target: String, cx: &mut Context<Self>) {
        let Ok(snapshot) = &self.snapshot else { return };
        if self.busy.is_some() || snapshot.status.current_branch.as_deref() == Some(target.as_str()) {
            return;
        }
        match (&snapshot.status.current_branch, snapshot.status.files.is_empty()) {
            (Some(current), false) => {
                self.sheet = Some(Sheet::SwitchBranch { target, current: current.clone(), choice: ChangesStrategy::LeaveOnCurrent });
                cx.notify();
            }
            _ => self.run_switch(target, ChangesStrategy::LeaveOnCurrent, cx),
        }
    }

    fn run_switch(&mut self, target: String, strategy: ChangesStrategy, cx: &mut Context<Self>) {
        let label = format!("Switching to {target}");
        let target_for_notice = target.clone();
        self.run(label, cx, move |rt, path, opts| switch_branch(rt, path, &target, strategy, opts), move |this, result| match result {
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
            self.sheet = Some(Sheet::NewBranch { name, error: None, start: None });
            cx.notify();
        }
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
            FieldEvent::Submit | FieldEvent::Next => this.confirm_sheet(cx),
            FieldEvent::Changed => {
                if let Some(Sheet::NewBranch { error, .. } | Sheet::NewTag { error, .. }) = &mut this.sheet {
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

    /// Asks to restore the changes stashed on the current branch.
    pub(crate) fn request_restore_stash(&mut self, cx: &mut Context<Self>) {
        let Ok(snapshot) = &self.snapshot else { return };
        let (Some(entry), Some(branch)) = (snapshot.current_stash.clone(), snapshot.status.current_branch.clone()) else { return };
        if self.busy.is_none() {
            self.sheet = Some(Sheet::RestoreStash { sha: entry.sha, branch });
            cx.notify();
        }
    }

    /// The sheet's default button.
    pub(crate) fn confirm_sheet(&mut self, cx: &mut Context<Self>) {
        match self.sheet.take() {
            Some(Sheet::SwitchBranch { target, choice, .. }) => self.run_switch(target, choice, cx),
            Some(Sheet::CloneRepository(sheet)) => self.start_clone(sheet, cx),
            Some(Sheet::CreateRepository(sheet)) => self.create_repository_now(sheet, cx),
            Some(Sheet::Confirm { action, .. }) => self.run_confirmed(action, cx),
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
            Some(Sheet::NewBranch { name, error, start }) => {
                let text = name.read(cx).text().trim().to_string();
                let Some(runtime) = self.runtime.clone() else { return };
                // Checked here first, so a refused name keeps the sheet open.
                if let Err(message) = espalier_git::check_branch_name(&runtime, &self.path, &text, &ExecOptions::default()) {
                    let _ = error;
                    self.sheet = Some(Sheet::NewBranch { name, error: Some(message), start });
                    cx.notify();
                    return;
                }
                let start = start.map(|(sha, _)| sha);
                self.run(format!("Creating {text}"), cx, move |rt, path, opts| match &start {
                    Some(sha) => espalier_git::create_branch_at(rt, path, &text, sha, opts),
                    None => create_branch(rt, path, &text, opts),
                }, |this, result| {
                    if let Err(error) = result {
                        this.notice = Some(Notice { message: describe_branch_error(&error), is_error: true });
                    }
                });
            }
            Some(Sheet::RestoreStash { sha, branch }) => {
                self.run(format!("Restoring changes on {branch}"), cx, move |rt, path, opts| pop_stash(rt, path, &sha, opts), |this, result| {
                    match result {
                        Ok(true) => {}
                        Ok(false) => {
                            this.notice = Some(Notice {
                                message: "The stashed changes conflicted. They're in the files with conflict markers, and still stashed.".into(),
                                is_error: true,
                            })
                        }
                        Err(error) => this.notice = Some(Notice { message: describe_branch_error(&error), is_error: true }),
                    }
                });
            }
            None => {}
        }
        cx.notify();
    }

    pub(crate) fn cancel_sheet(&mut self, cx: &mut Context<Self>) {
        self.sheet = None;
        cx.notify();
    }

    /// What the sync button does now.
    pub(crate) fn sync_action(&self) -> Option<SyncAction> {
        let snapshot = self.snapshot.as_ref().ok()?;
        Some(SyncAction::for_status(&snapshot.status, &snapshot.remotes))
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
                SyncAction::NoRemote | SyncAction::DetachedHead => return,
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
                SyncAction::Fetch { remote } => {
                    let name = split().map(|(r, _)| r).unwrap_or(remote.clone());
                    (format!("Fetching {remote}"), Box::new(move |rt, path, opts| fetch(rt, path, &name, opts)))
                }
            };
        self.run(label, cx, job, |this, result| {
            if let Err(error) = result {
                this.notice = Some(Notice { message: describe_sync_error(&error), is_error: true });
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
        cx.notify();
        let task = cx.background_executor().spawn(async move { job(&runtime, &path, &ExecOptions::default()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.busy = None;
                done(this, result);
                this.reload();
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
        snapshot.current_stash.as_ref()?;
        let t = self.theme;
        let d = &t.definition;
        // The Stashes place's grape (PlaceIdentity.stashes).
        let color = espalier_theme::Dynamic::fixed(0x9061D6, 0x7D52C2);
        let tint = |(l, dk): (f32, f32)| hsla(t.c(color.at_alpha(l, dk)));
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
            .on_click(cx.listener(|this, _, _, cx| this.request_restore_stash(cx)))
            .child(
                div()
                    .w(px(BANNER_MARK))
                    .flex()
                    .justify_center()
                    .child(crate::icons::icon(crate::icons::Icon::Stashes, BANNER_SYMBOL, t.col(d.text2))),
            )
            .child(sans(div().flex_1(), &t, espalier_theme::text_style::BODY, 600).child("Stashed Changes"));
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
                .left(px(espalier_theme::metrics::columns::SIDEBAR.ideal))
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
        self.modal_card("Error".into(), Some(notice.message.clone()), SHEET_COMPACT_WIDTH, None, None, "Close".into(), cx.listener(|this, _, _, cx| {
            this.notice = None;
            cx.notify();
        }), cx)
    }

    /// The open sheet, over a scrim that covers the window.
    pub(crate) fn sheet_layer(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let sheet = self.sheet.as_ref()?;
        let parts = self.repository_sheet_parts(cx);
        let (title, message, width, confirm, content): (String, Option<String>, f32, String, Option<Div>) = match sheet {
            Sheet::CloneRepository(_) | Sheet::CreateRepository(_) => parts?,
            Sheet::Confirm { title, message, button, .. } => (title.clone(), Some(message.clone()), SHEET_COMPACT_WIDTH, button.clone(), None),
            Sheet::SwitchBranch { target, current, choice } => {
                let choices = [
                    (ChangesStrategy::LeaveOnCurrent, format!("Leave my changes on {current}"), "Your changes are stashed on this branch, ready for when you come back."),
                    (ChangesStrategy::Bring, format!("Bring my changes to {target}"), "Your changes come with you to the other branch."),
                ];
                let mut list = div().flex().flex_col().gap(px(CHOICE_SPACING));
                for (strategy, title, description) in choices {
                    list = list.child(self.choice_row(strategy, title, description, *choice == strategy, cx));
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
            Sheet::NewBranch { name, error, start } => {
                let content = self.name_sheet_content(name, error.as_deref());
                let message = match start {
                    Some((_, label)) => format!("The branch starts from commit {label}, and your changes come with you."),
                    None => {
                        let base = self.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone()).unwrap_or_else(|| "HEAD".into());
                        format!("The branch starts from {base}, and your changes come with you.")
                    }
                };
                ("New Branch".into(), Some(message), SHEET_COMPACT_WIDTH, "Create Branch".into(), Some(content))
            }
            Sheet::RestoreStash { branch, .. } => (
                "Restore Stashed Changes?".into(),
                Some(format!("The changes stashed on {branch} come back to your working directory, and the stash is removed.")),
                SHEET_COMPACT_WIDTH,
                "Restore".into(),
                None,
            ),
        };
        self.sheet_card(title, message, width, confirm, content, cx)
    }

    /// A sheet's name field, and why the last name was refused.
    fn name_sheet_content(&self, name: &Entity<TextField>, error: Option<&str>) -> Div {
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

    fn sheet_card(&self, title: String, message: Option<String>, width: f32, confirm: String, content: Option<Div>, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        self.modal_card(title, message, width, content, Some("Cancel".into()), confirm, cx.listener(|this, _, _, cx| this.confirm_sheet(cx)), cx)
    }

    /// A modal card centred over a scrim: the title, the message, what's
    /// in it, and its buttons at the bottom right, the default last. It
    /// fades in as it settles (ModalLayerView.swift).
    #[allow(clippy::too_many_arguments)]
    fn modal_card(
        &self,
        title: String,
        message: Option<String>,
        width: f32,
        content: Option<Div>,
        cancel: Option<String>,
        confirm: String,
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
        let buttons = div()
            .pt(px(4.))
            .flex()
            .justify_end()
            .gap(px(8.))
            .children(cancel.map(|label| self.sheet_button("cancel-sheet", label, false, cx.listener(|this, _, _, cx| this.cancel_sheet(cx)))))
            .child(self.sheet_button("confirm-sheet", confirm, true, on_confirm));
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
        Some(
            div()
                .id("scrim")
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
                .into_any_element(),
        )
    }

    /// A ChoiceList row: the radio mark, the title, and its description.
    fn choice_row(&self, strategy: ChangesStrategy, title: String, description: &'static str, selected: bool, cx: &mut Context<Self>) -> impl IntoElement {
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
            .id(if strategy == ChangesStrategy::Bring { "choice-bring" } else { "choice-leave" })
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
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(Sheet::SwitchBranch { choice, .. }) = &mut this.sheet {
                    *choice = strategy;
                }
                cx.notify();
            }))
            .child(mark)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(sans(div(), &t, espalier_theme::text_style::BODY, 500).text_color(t.col(d.text)).child(title))
                    .child(sans(div(), &t, 12.0, 400).text_color(t.col(d.text2)).child(description)),
            )
    }

    /// A sheet's button: the default one in the prominent fill on its lip.
    fn sheet_button(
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
        GitError::Failed { stderr, .. } if stderr.contains("would be overwritten") => {
            "Your changes would be overwritten. Commit them, or leave them on this branch.".into()
        }
        GitError::Failed { stderr, .. } => {
            let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Git failed.");
            last.trim_start_matches("fatal: ").trim_start_matches("error: ").to_string()
        }
        GitError::Parse(message) => message.clone(),
        other => other.to_string(),
    }
}
