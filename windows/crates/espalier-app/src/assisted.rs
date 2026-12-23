// Committing with AI: the composer's Manual | Assisted switch, the run
// (freeze the selected changes, ask the model for a plan, check it, make
// its commits), and the card that says where the run is or what stopped it
// (AssistedCommit.swift, AssistedCommitPlanner.swift,
// AssistedCommitPanel.swift).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use espalier_ai::{plan_commits, repository_instructions, AiError, ChangeUnit, Feature, PlanAnswer, PlanningMode, RetryPolicy, Status};
use espalier_git::{
    describe_error, push, split_upstream, AssistedError, AssistedProgress, AssistedRun, AssistedSnapshot, AssistedTransaction, CommitOptions, ExecOptions, PlannedCommit,
    ValidPlan,
};
use espalier_theme::{metrics, text_style};
use gpui::{canvas, div, prelude::*, px, Context, Div};

use crate::branches::{Notice, Sheet};
use crate::icons::{icon, Icon};
use crate::style::{card_shadow, sans, ThemeExt};
use crate::views::MainWindow;

const FEATURE: Feature = Feature::CommitMessageGeneration;
const MARK: f32 = 16.;
/// The message fields' height until they've been laid out.
const EMPTY_FIELDS: f32 = 126.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Preparing,
    Planning { changes: usize, left_out: usize },
    Summarizing,
    Validating,
    Committing { index: usize, total: usize, title: String },
    Finishing,
    RollingBack,
    Pushing,
}

impl From<AssistedProgress> for Phase {
    fn from(progress: AssistedProgress) -> Self {
        match progress {
            AssistedProgress::Capturing => Self::Preparing,
            AssistedProgress::Validating => Self::Validating,
            AssistedProgress::Committing { index, total, title } => Self::Committing { index, total, title },
            AssistedProgress::RollingBack => Self::RollingBack,
        }
    }
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Running(Phase),
    Failed { message: String, is_fixed_in_settings: bool },
    /// Part of the run couldn't be undone. Undoing can be tried again.
    RecoveryNeeded(String, Box<AssistedTransaction>),
    PushFailed(String),
}

#[derive(Default)]
pub(crate) struct Assisted {
    state: State,
    /// The run going on; true in it stops it.
    run: Option<Arc<AtomicBool>>,
    /// The heights the message fields and the card's status last had, so
    /// that switching between them moves nothing.
    fields_height: Rc<Cell<f32>>,
    intro_height: Rc<Cell<f32>>,
}

/// Why a run stopped.
#[derive(Debug)]
enum Stopped {
    Cancelled,
    Failed { message: String, is_fixed_in_settings: bool },
    /// The plan's commits can't be made in their order.
    UnsafePlan(String),
    RecoveryNeeded(String, Box<AssistedTransaction>),
}

impl Stopped {
    fn failed(message: impl Into<String>) -> Self {
        Self::Failed { message: message.into(), is_fixed_in_settings: false }
    }
}

impl From<AssistedError> for Stopped {
    fn from(error: AssistedError) -> Self {
        match error {
            AssistedError::Cancelled => Self::Cancelled,
            AssistedError::Failed(message) => Self::failed(message),
            AssistedError::UnsafePlan(message) => Self::UnsafePlan(message),
            AssistedError::RecoveryNeeded(message, retry) => Self::RecoveryNeeded(message, retry),
        }
    }
}

impl From<AiError> for Stopped {
    fn from(error: AiError) -> Self {
        if error.kind == espalier_ai::ErrorKind::Cancelled {
            return Self::Cancelled;
        }
        Self::Failed { is_fixed_in_settings: error.is_fixed_in_settings(), message: error.message }
    }
}

/// A plan of the snapshot's commits, checked. When the model can't tell the
/// commits apart, or they can't be made in its order, it's one commit of
/// everything.
fn plan(
    snapshot: &AssistedSnapshot,
    run: AssistedRun,
    on_phase: &dyn Fn(Phase),
    propose: &dyn Fn(&[ChangeUnit], PlanningMode) -> Result<PlanAnswer, AiError>,
) -> Result<ValidPlan, Stopped> {
    let units: Vec<ChangeUnit> = snapshot
        .units
        .iter()
        .map(|unit| ChangeUnit {
            id: unit.id.clone(),
            is_atomic: unit.is_atomic,
            path: unit.path.clone(),
            old_path: unit.old_path.clone(),
            change: unit.change.to_string(),
            diff: unit.diff.clone(),
        })
        .collect();
    let left_out = units.iter().filter(|u| u.diff.is_none()).count();
    let ask = |mode| {
        on_phase(if mode == PlanningMode::Plan { Phase::Planning { changes: units.len(), left_out } } else { Phase::Summarizing });
        let answer = propose(&units, mode)?;
        if run.cancelled.load(Ordering::Relaxed) {
            return Err(Stopped::Cancelled);
        }
        match answer {
            PlanAnswer::Unsafe(reason) => Err(Stopped::failed(reason)),
            answer => Ok(answer),
        }
    };
    let commits = match ask(PlanningMode::Plan)? {
        PlanAnswer::Plan(groups) => {
            groups.into_iter().map(|g| PlannedCommit { title: g.title, description: g.description, units: g.units }).collect()
        }
        PlanAnswer::UncertainBoundaries { title, description } => snapshot.single_commit(title, description),
        PlanAnswer::Unsafe(reason) => return Err(Stopped::failed(reason)),
    };
    let is_split = commits.len() > 1;
    match snapshot.validate(commits, run) {
        Err(AssistedError::UnsafePlan(_)) if is_split => {}
        result => return Ok(result?),
    }
    let (title, description) = match ask(PlanningMode::SingleCommit)? {
        PlanAnswer::Plan(mut groups) if groups.len() == 1 => {
            let group = groups.remove(0);
            (group.title, group.description)
        }
        PlanAnswer::UncertainBoundaries { title, description } => (title, description),
        _ => return Err(Stopped::failed("The model split the changes when asked for one commit.")),
    };
    Ok(snapshot.validate(snapshot.single_commit(title, description), run)?)
}

impl MainWindow {
    // MARK: The mode

    /// Assisted needs AI on, and neither amends nor finishes a merge.
    fn has_mode_switch(&self) -> bool {
        self.store.preferences.ai_enabled && self.changes.amending.is_none() && self.snapshot.as_ref().is_ok_and(|s| s.in_progress.is_none())
    }

    /// A run that's going, or whose undo or push can be retried, keeps its
    /// card whatever the mode, so it stays in reach.
    fn is_assisted_pending(&self) -> bool {
        matches!(self.ai.assisted.state, State::Running(_) | State::RecoveryNeeded(..) | State::PushFailed(_))
    }

    pub(crate) fn is_assisted(&self) -> bool {
        self.is_assisted_pending() || (self.has_mode_switch() && self.store.record(&self.path).is_some_and(|r| r.commits_with_ai))
    }

    pub(crate) fn is_committing_with_ai(&self) -> bool {
        matches!(self.ai.assisted.state, State::Running(_))
    }

    fn set_commits_with_ai(&mut self, commits_with_ai: bool, cx: &mut Context<Self>) {
        if let Some(record) = self.store.record_mut(&self.path) {
            record.commits_with_ai = commits_with_ai;
            self.store.save();
        }
        cx.notify();
    }

    /// Why Commit is disabled in Assisted, given whether there's anything
    /// to commit.
    pub(crate) fn assisted_disabled_reason(&self, included: usize) -> Option<&'static str> {
        let can_be_empty = self.changes.options.allow_empty;
        match &self.ai.assisted.state {
            State::Running(Phase::Pushing) => Some("Pushing…"),
            State::Running(_) => Some("Committing with AI…"),
            State::RecoveryNeeded(..) => Some("Retry undoing the last assisted commit first."),
            _ if included == 0 && !can_be_empty && self.changed_files().is_empty() => Some("There are no changes to commit."),
            _ if included == 0 && !can_be_empty => Some("Select one or more files to commit"),
            // An empty commit asks no model.
            _ if included > 0 && matches!(self.ai.settings.status(FEATURE), Status::NeedsProvider | Status::NeedsModelChoice) => {
                Some("Set up a model in Settings ▸ AI to commit with AI")
            }
            _ => None,
        }
    }

    /// The Commit button's words around the branch in Assisted.
    pub(crate) fn assisted_button(&self, included: usize) -> (String, &'static str) {
        if self.is_committing_with_ai() && !matches!(self.ai.assisted.state, State::Running(Phase::Pushing)) {
            return ("Committing with AI".into(), "");
        }
        match included {
            0 => ("Commit".into(), ""),
            1 => ("Commit 1 File".into(), "with AI"),
            n => (format!("Commit {n} Files"), "with AI"),
        }
    }

    // MARK: The run

    /// Commits the included changes as the commits a model plans.
    pub(crate) fn commit_assisted(&mut self, cx: &mut Context<Self>) {
        let files = self.files_to_commit();
        if self.assisted_disabled_reason(files.len()).is_some() || self.busy.is_some() || self.changes.committing || self.ai.is_generating() {
            return;
        }
        let Some(runtime) = self.runtime.clone() else { return };
        let mut request = None;
        if !files.is_empty() {
            if let Status::NeedsConsent(disclosure) = self.ai.settings.status(FEATURE) {
                self.sheet = Some(Sheet::AiConsent(disclosure, FEATURE));
                cx.notify();
                return;
            }
            request = match self.ai.settings.request(FEATURE) {
                Ok(Some(request)) => Some(request),
                Ok(None) => return,
                Err(message) => {
                    self.ai.assisted.state = State::Failed { message, is_fixed_in_settings: true };
                    cx.notify();
                    return;
                }
            };
        }
        let trailers = if self.takes_co_authors() { self.changes.co_authors.trailers() } else { Vec::new() };
        let how = CommitOptions { amend: false, trailers, ..self.changes.options.clone() };
        let (path, transport) = (self.path.clone(), self.ai.transport.clone());
        self.start_assisted(Phase::Preparing, cx, move |cancelled, on_phase| {
            let progress = |p| on_phase(Phase::from(p));
            let run = AssistedRun { cancelled, progress: &progress };
            let snapshot = AssistedSnapshot::capture(&runtime, &path, &files, &how, &ExecOptions::default(), run)?;
            let plan = match &request {
                Some(model) => {
                    let instructions = repository_instructions(&path);
                    plan(&snapshot, run, on_phase, &|units, mode| {
                        plan_commits(&*transport, RetryPolicy::default(), model, &snapshot.id, units, mode, &instructions, cancelled)
                    })?
                }
                None => snapshot.validate(snapshot.single_commit("Empty commit".into(), None), run)?,
            };
            let transaction = snapshot.execute(plan, run)?;
            // Keeping the commits can't be stopped part way.
            on_phase(Phase::Finishing);
            Ok(transaction.accept(run)?)
        });
    }

    fn retry_assisted_undo(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() || !matches!(self.ai.assisted.state, State::RecoveryNeeded(..)) {
            return;
        }
        let State::RecoveryNeeded(_, transaction) = std::mem::take(&mut self.ai.assisted.state) else { return };
        self.start_assisted(Phase::RollingBack, cx, move |cancelled, on_phase| {
            let progress = |p| on_phase(Phase::from(p));
            transaction.roll_back(AssistedRun { cancelled, progress: &progress })?;
            Ok(Vec::new())
        });
    }

    /// Runs `job` away from the window, holding off everything else that
    /// writes the repository, and shows the phases it reports. It answers
    /// with the commits it made.
    fn start_assisted(
        &mut self,
        first: Phase,
        cx: &mut Context<Self>,
        job: impl FnOnce(&AtomicBool, &dyn Fn(Phase)) -> Result<Vec<String>, Stopped> + Send + 'static,
    ) {
        let cancelled = Arc::new(AtomicBool::new(false));
        self.ai.assisted.state = State::Running(first);
        self.ai.assisted.run = Some(cancelled.clone());
        self.busy = Some("Committing with AI".into());
        self.take_hook_abort();
        self.changes.committing = true;
        self.changes.error = None;
        self.notice = None;
        cx.notify();
        let (phases, reported) = async_channel::unbounded();
        let path = self.path.clone();
        let task = cx.background_executor().spawn(async move {
            job(&cancelled, &|phase| {
                let _ = phases.try_send(phase);
            })
        });
        cx.spawn(async move |this, cx| {
            // The channel closes when the job is over.
            while let Ok(phase) = reported.recv().await {
                this.update(cx, |this, cx| {
                    if this.is_committing_with_ai() {
                        this.ai.assisted.state = State::Running(phase);
                        cx.notify();
                    }
                })
                .ok();
            }
            let result = task.await;
            this.update(cx, |this, cx| {
                this.busy = None;
                this.changes.committing = false;
                this.ai.assisted.run = None;
                this.ai.assisted.state = State::Idle;
                if this.path == path {
                    this.finish_assisted(result, cx);
                } else if let Err(Stopped::RecoveryNeeded(message, _)) = result {
                    // Its card went with the repository.
                    this.notice = Some(Notice { message, is_error: true });
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn finish_assisted(&mut self, result: Result<Vec<String>, Stopped>, cx: &mut Context<Self>) {
        match result {
            Ok(commits) if commits.is_empty() => {}
            Ok(commits) => {
                self.changes.inclusion.clear();
                self.changes.options.allow_empty = false;
                self.clear_search(cx);
                self.reload();
                if self.pushes_after_commit() {
                    self.push_assisted(cx);
                }
                let message = if commits.len() == 1 { "Made 1 commit".to_string() } else { format!("Made {} commits", commits.len()) };
                self.notice = Some(Notice { message, is_error: false });
                return;
            }
            Err(Stopped::Cancelled) => {}
            Err(Stopped::Failed { message, is_fixed_in_settings }) => self.ai.assisted.state = State::Failed { message, is_fixed_in_settings },
            Err(Stopped::UnsafePlan(message)) => self.ai.assisted.state = State::Failed { message, is_fixed_in_settings: false },
            Err(Stopped::RecoveryNeeded(message, retry)) => self.ai.assisted.state = State::RecoveryNeeded(message, retry),
        }
        self.reload();
    }

    /// Pushes the branch the commits are on. They're kept if it fails.
    fn push_assisted(&mut self, cx: &mut Context<Self>) {
        let Some((branch, remote, name)) = self.push_target() else {
            self.ai.assisted.state = State::PushFailed("This repository has no remote to push to. Publish it first.".into());
            cx.notify();
            return;
        };
        if self.busy.is_some() {
            return;
        }
        self.ai.assisted.state = State::Running(Phase::Pushing);
        let label = if name.is_some() { format!("Pushing {remote}") } else { format!("Publishing {branch}") };
        let path = self.path.clone();
        self.run(label, cx, move |rt, path, opts| push(rt, path, &remote, &branch, name.as_deref(), opts), move |this, result| {
            if this.path == path {
                this.ai.assisted.state = result.map_or_else(|error| State::PushFailed(describe_error(&error)), |()| State::Idle);
            }
        });
    }

    /// The branch, and where a push of it goes: its upstream, or the first
    /// remote, to publish it to.
    fn push_target(&self) -> Option<(String, String, Option<String>)> {
        let snapshot = self.snapshot.as_ref().ok()?;
        let branch = snapshot.status.current_branch.clone()?;
        let upstream = snapshot.status.current_upstream_branch.as_deref().filter(|_| snapshot.status.ahead_behind.is_some());
        Some(match upstream.map(|u| split_upstream(u, &snapshot.remotes)) {
            Some((remote, name)) => (branch, remote, Some(name)),
            None => (branch, snapshot.remotes.first()?.clone(), None),
        })
    }

    fn can_cancel_assisted(&self) -> bool {
        matches!(&self.ai.assisted.state, State::Running(p) if !matches!(p, Phase::Finishing | Phase::RollingBack | Phase::Pushing))
    }

    /// Stops the run at its next safe point, which undoes its commits.
    pub(crate) fn cancel_assisted(&mut self) {
        if let Some(run) = self.ai.assisted.run.as_ref().filter(|_| self.can_cancel_assisted()) {
            run.store(true, Ordering::Relaxed);
        }
    }

    /// Another repository is shown, or AI was turned off: the run stops,
    /// and what the card said goes.
    pub(crate) fn reset_assisted(&mut self) {
        self.cancel_assisted();
        if matches!(self.ai.assisted.state, State::Failed { .. } | State::PushFailed(_)) {
            self.ai.assisted.state = State::Idle;
        }
    }

    // MARK: Drawing

    /// Manual and Assisted, over the card.
    pub(crate) fn commit_mode_switch(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.has_mode_switch() {
            return None;
        }
        let t = self.theme;
        let d = &t.definition;
        let assisted = self.is_assisted();
        let enabled = !self.is_assisted_pending() && !self.changes.committing && !self.ai.is_generating();
        let help = if assisted { "Commit with AI: the selected changes become focused commits" } else { "Commit with the message you write" };
        let mut control = div().h(px(metrics::control::REGULAR)).p(px(2.)).flex().flex_shrink_0().rounded_full().bg(t.col(d.field)).when(!enabled, |c| c.opacity(0.45));
        for (id, label, glyph, mode) in [("manual-mode", "Manual", Icon::Pencil, false), ("assisted-mode", "Assisted", Icon::Sparkles, true)] {
            let selected = assisted == mode;
            let color = t.col(if selected { d.text } else { d.text2 });
            control = control.child(
                sans(div(), &t, text_style::BODY, 600)
                    .id(id)
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .rounded_full()
                    .text_color(color)
                    .when(selected, |s| s.bg(t.col(d.segment_selection)).shadow(card_shadow(&t)))
                    .tooltip(crate::tooltip::tooltip(&t, help))
                    .when(enabled, |s| s.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.set_commits_with_ai(mode, cx))))
                    .child(icon(glyph, 13., color))
                    .child(label),
            );
        }
        Some(control)
    }

    /// The message fields, with room for what Assisted would show in their
    /// place, measured from a hidden copy of it.
    pub(crate) fn sized_message_fields(&self, fields: Div, cx: &mut Context<Self>) -> Div {
        let heights = &self.ai.assisted;
        let fields = fields.relative().child(measure(heights.fields_height.clone()));
        if !self.has_mode_switch() {
            return fields;
        }
        let intro = div().absolute().top_0().left_0().w_full().invisible().child(measure(heights.intro_height.clone())).child(self.assisted_status(cx));
        fields.min_h(px(heights.intro_height.get())).child(intro)
    }

    /// The run's status, as tall as the message fields it stands in for.
    pub(crate) fn assisted_card_content(&self, cx: &mut Context<Self>) -> Div {
        let height = self.ai.assisted.fields_height.get();
        div().min_h(px(if height > 0. { height } else { EMPTY_FIELDS })).child(self.assisted_status(cx))
    }

    fn assisted_status(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let state = &self.ai.assisted.state;
        let setup = self.ai.settings.status(FEATURE);
        let (title, detail) = match state {
            State::Idle => {
                let detail = match &setup {
                    Status::NeedsProvider => "Add an AI provider to plan commits with your own API key.".to_string(),
                    Status::NeedsModelChoice => "Choose the model that plans commits.".to_string(),
                    _ => {
                        let model = self.ai.settings.model(FEATURE).map_or("The model".to_string(), |(_, m)| m.name.clone());
                        format!("{model} splits the selected changes into focused commits and writes their messages. Nothing is committed until every commit checks out.")
                    }
                };
                ("Commit with AI".to_string(), detail)
            }
            State::Running(phase) => match phase {
                Phase::Preparing => ("Reading the selected changes…".into(), "The changes are frozen as they are now.".into()),
                Phase::Planning { changes, .. } => {
                    ("Planning commits…".into(), format!("Asking the model to group {changes} {}.", if *changes == 1 { "change" } else { "changes" }))
                }
                Phase::Summarizing => ("Writing one commit message…".into(), "The planned commits can't be made in that order, so they become one.".into()),
                Phase::Validating => ("Checking the plan…".into(), "Every commit is checked before any is made.".into()),
                Phase::Committing { index, total, title } => (format!("Making commit {} of {total}…", index + 1), title.clone()),
                Phase::Finishing => ("Finishing…".into(), "Checking the commits before keeping them.".into()),
                Phase::RollingBack => ("Undoing the assisted commit…".into(), "Taking the new commits off the branch. Your files stay as they are.".into()),
                Phase::Pushing => ("Pushing…".into(), "The commits are made.".into()),
            },
            State::Failed { message, .. } => ("Couldn't commit with AI".into(), message.clone()),
            State::RecoveryNeeded(message, _) => ("Couldn't undo the assisted commit".into(), message.clone()),
            State::PushFailed(message) => ("Committed, but couldn't push".into(), message.clone()),
        };
        let warning = match state {
            State::Running(Phase::Planning { left_out: 1, .. }) => {
                Some("1 file is binary or too large, so the model sees only its name and whether it was added, modified, or deleted.".to_string())
            }
            State::Running(Phase::Planning { left_out, .. }) if *left_out > 1 => Some(format!(
                "{left_out} files are binary or too large, so the model sees only their names and whether they were added, modified, or deleted."
            )),
            _ => None,
        };
        let is_error = matches!(state, State::Failed { .. } | State::RecoveryNeeded(..) | State::PushFailed(_));
        let mark = match state {
            State::Running(_) => self.spinner(MARK),
            _ if is_error => icon(Icon::Alert, MARK, t.col(d.delete)).into_any_element(),
            _ => icon(Icon::Sparkles, MARK, t.col(d.palette.accent)).into_any_element(),
        };
        let dismiss = |cx: &mut Context<Self>| {
            self.small_button("dismiss-assisted", "Dismiss").on_click(cx.listener(|this, _, _, cx| {
                this.ai.assisted.state = State::Idle;
                cx.notify();
            }))
        };
        let settings = |cx: &mut Context<Self>| {
            self.small_button("assisted-settings", "Open AI Settings…")
                .on_click(cx.listener(|this, _, _, cx| this.open_settings(Some(crate::settings::Pane::Ai), cx)))
        };
        let beside = match state {
            State::Running(_) if self.can_cancel_assisted() => {
                Some(self.small_button("cancel-assisted", "Cancel").on_click(cx.listener(|this, _, _, _| this.cancel_assisted())))
            }
            State::Failed { is_fixed_in_settings: false, .. } => Some(dismiss(cx)),
            _ => None,
        };
        let below = match state {
            State::Failed { is_fixed_in_settings: true, .. } => vec![settings(cx)],
            State::Idle if setup == Status::NeedsProvider => vec![settings(cx)],
            State::Idle if setup == Status::NeedsModelChoice => vec![self
                .small_button("choose-assisted-model", "Choose Model…")
                .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                    this.ask_for_model(event.position(), FEATURE, false);
                    cx.notify();
                }))],
            State::RecoveryNeeded(..) => vec![
                dismiss(cx),
                self.small_button("retry-undo", "Retry Undo").on_click(cx.listener(|this, _, _, cx| this.retry_assisted_undo(cx))),
            ],
            State::PushFailed(_) => vec![
                dismiss(cx),
                self.small_button("retry-push", "Retry Push").on_click(cx.listener(|this, _, _, cx| this.push_assisted(cx))),
            ],
            _ => Vec::new(),
        };
        let line = |text: String, color| sans(div().w_full(), &t, text_style::CALLOUT, 400).text_color(t.col(color)).child(text);
        div()
            .px(px(crate::changes::NOTE_CARD_PADDING))
            .py(px(12.))
            .flex()
            .items_start()
            .gap(px(8.))
            .child(div().size(px(MARK)).flex_shrink_0().child(mark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(sans(div().w_full(), &t, text_style::BODY, 600).text_color(t.col(if is_error { d.delete } else { d.text })).child(title))
                    .child(line(detail, d.text2))
                    .children(warning.map(|text| line(text, d.modified)))
                    .when(!below.is_empty(), |c| c.child(div().pt(px(8.)).flex().gap(px(8.)).children(below))),
            )
            .children(beside)
    }
}

/// Keeps its parent's height in `height`, and draws again when it changes.
fn measure(height: Rc<Cell<f32>>) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let measured = f32::from(bounds.size.height);
            if (height.replace(measured) - measured).abs() > 0.5 {
                window.on_next_frame(|window, _| window.refresh());
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;
    use espalier_ai::CommitGroup;
    use espalier_git::{get_status, FileToCommit, GitRuntime};
    use std::cell::RefCell;

    /// A file deleted and another in its place: the second can't be
    /// committed before the first.
    fn snapshot(dir: &std::path::Path) -> AssistedSnapshot {
        let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let git = |args: &[&str]| rt.git(args, dir, "test", &ExecOptions::default()).unwrap();
        git(&["init", "-b", "main"]);
        for (key, value) in [("user.name", "Joe"), ("user.email", "joe@example.com"), ("core.autocrlf", "false")] {
            git(&["config", key, value]);
        }
        std::fs::write(dir.join("a"), "a\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "--no-verify", "-m", "First"]);
        std::fs::remove_file(dir.join("a")).unwrap();
        std::fs::create_dir(dir.join("a")).unwrap();
        std::fs::write(dir.join("a/b"), "b\n").unwrap();
        let files: Vec<_> = get_status(&rt, dir, true).unwrap().unwrap().files.into_iter().map(|file| FileToCommit { file, lines: None }).collect();
        let run = AssistedRun { cancelled: &AtomicBool::new(false), progress: &|_| {} };
        AssistedSnapshot::capture(&rt, dir, &files, &CommitOptions::default(), &ExecOptions::default(), run).unwrap()
    }

    fn asked(snapshot: &AssistedSnapshot, answer: impl Fn(&[ChangeUnit], PlanningMode) -> PlanAnswer) -> (Result<ValidPlan, Stopped>, Vec<PlanningMode>) {
        let modes = RefCell::new(Vec::new());
        let run = AssistedRun { cancelled: &AtomicBool::new(false), progress: &|_| {} };
        let result = plan(snapshot, run, &|_| {}, &|units, mode| {
            modes.borrow_mut().push(mode);
            Ok(answer(units, mode))
        });
        (result, modes.into_inner())
    }

    #[test]
    fn a_plan_that_cant_be_made_in_order_becomes_one_commit() {
        let dir = tempfile::tempdir().unwrap();
        let snapshot = snapshot(dir.path());
        let group = |units: Vec<&ChangeUnit>| CommitGroup { title: "T".into(), description: None, units: units.iter().map(|u| u.id.clone()).collect() };
        let split = |units: &[ChangeUnit], added_first: bool| {
            let mut units: Vec<&ChangeUnit> = units.iter().collect();
            units.sort_by_key(|u| (u.path == "a") == added_first);
            PlanAnswer::Plan(units.into_iter().map(|u| group(vec![u])).collect())
        };
        use PlanningMode::{Plan, SingleCommit};

        let (result, modes) = asked(&snapshot, |units, _| split(units, false));
        assert!(result.is_ok() && modes == [Plan]);
        let (result, modes) = asked(&snapshot, |units, mode| if mode == Plan { split(units, true) } else { PlanAnswer::Plan(vec![group(units.iter().collect())]) });
        assert!(result.is_ok() && modes == [Plan, SingleCommit]);
        let (result, _) = asked(&snapshot, |units, _| split(units, true));
        assert!(matches!(result, Err(Stopped::Failed { .. })));
        let (result, modes) = asked(&snapshot, |_, _| PlanAnswer::UncertainBoundaries { title: "All".into(), description: None });
        assert!(result.is_ok() && modes == [Plan]);
        let (result, _) = asked(&snapshot, |_, _| PlanAnswer::Unsafe("No".into()));
        assert!(matches!(result, Err(Stopped::Failed { message, .. }) if message == "No"));
    }
}
