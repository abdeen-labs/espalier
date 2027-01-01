// Commit messages written by a model the user set up: the sparkle in the
// composer's footer, what it asks first, and the line that says why it
// failed (SparkleButton, AISetupPopover, ConsentSheet, RepositoryAIModel).

use crate::motion::Washed;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use espalier_ai::{
    generate_commit_message, repository_instructions, AiSettings, CommitMessage, Disclosure, Feature, HttpTransport, RetryPolicy, Status, Transport,
};
use espalier_git::{files_diff_text, ExecOptions};
use espalier_theme::text_style;
use gpui::{div, prelude::*, px, AnyElement, Context, Div, Pixels, Point, Window};

use crate::branches::{Question, Sheet, SHEET_STANDARD_WIDTH};
use crate::discarding::Confirmed;
use crate::icons::{icon, Icon};
use crate::style::{card_shadow, hsla, sans, ThemeExt};
use crate::views::MainWindow;

const FEATURE: Feature = Feature::CommitMessageGeneration;
const POPOVER_WIDTH: f32 = 300.;
const SPARKLE: f32 = 26.;

/// Where a popover of the model's opened, and what for.
pub(crate) type SparkleAt = (Point<Pixels>, SparklePopover, Feature);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SparklePopover {
    Setup,
    ChooseModel,
}

struct Failure {
    message: String,
    is_fixed_in_settings: bool,
}

pub struct AiState {
    pub settings: AiSettings,
    pub(crate) transport: Arc<dyn Transport>,
    /// The generation running; true in it cancels it.
    run: Option<Arc<AtomicBool>>,
    /// The message a model wrote, to tell it from an edited one.
    generated: Option<(String, String)>,
    failure: Option<Failure>,
    /// The sparkle's popover, over the point it was clicked at.
    pub(crate) popover: Option<SparkleAt>,
    /// Where the sparkle was last clicked.
    clicked: Option<Point<Pixels>>,
}

/// Answers from a file, for looking at debug builds without a provider.
#[cfg(debug_assertions)]
struct CannedTransport(std::path::PathBuf);

#[cfg(debug_assertions)]
impl Transport for CannedTransport {
    fn send(&self, request: &espalier_ai::WireRequest, _: std::time::Duration) -> Result<espalier_ai::WireResponse, espalier_ai::TransportError> {
        std::thread::sleep(std::time::Duration::from_secs(3));
        let status = std::fs::read_to_string(self.0.join("status.txt")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(200);
        let mut body = std::fs::read_to_string(self.0.join("answer.json")).map_err(|_| espalier_ai::TransportError::Unreachable)?;
        // A plan names the request's snapshot and changes: SNAPSHOT, and
        // UNIT0, UNIT1, and so on.
        let asked = String::from_utf8_lossy(&request.body).replace('\\', "");
        let ids = |key: &str| asked.split(&format!("\"{key}\":\"")).skip(1).filter_map(|s| s.split('"').next()).map(String::from).collect::<Vec<_>>();
        for (name, id) in ids("snapshotId").pop().into_iter().map(|id| ("SNAPSHOT".to_string(), id)).chain(ids("id").into_iter().enumerate().map(|(n, id)| (format!("UNIT{n}"), id))) {
            body = body.replace(&name, &id);
        }
        let body = body.into_bytes();
        Ok(espalier_ai::WireResponse { status, headers: Vec::new(), body })
    }
}

impl AiState {
    pub fn load() -> Self {
        let (settings, transport) = Self::sources();
        Self { settings, transport, run: None, generated: None, failure: None, popover: None, clicked: None }
    }

    fn sources() -> (AiSettings, Arc<dyn Transport>) {
        #[cfg(debug_assertions)]
        if let Some(dir) = std::env::var_os("ESPALIER_TEST_AI") {
            let dir = std::path::PathBuf::from(dir);
            let secrets = Box::<espalier_github::MemorySecrets>::default();
            return (AiSettings::load(Some(dir.join("ai.json")), secrets), Arc::new(CannedTransport(dir)));
        }
        let file = crate::store::data_dir().map(|d| d.join("ai.json"));
        (AiSettings::load(file, Box::new(espalier_github::CredentialManager)), Arc::new(HttpTransport::default()))
    }

    pub fn is_generating(&self) -> bool {
        self.run.is_some()
    }
}

/// How the sparkle shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sparkle {
    Ready,
    Disabled,
    Generating,
    Generated,
}

impl MainWindow {
    fn has_changes_to_describe(&self) -> bool {
        self.repo.changes.amending.is_some() || self.changed_files().iter().any(|f| self.repo.changes.check(&f.path) != crate::changes::Check::Off)
    }

    /// Whether Generate Commit Message does anything now.
    pub(crate) fn can_generate_message(&self) -> bool {
        self.store.preferences.ai_enabled
            && self.repo.snapshot.as_ref().is_ok_and(|s| s.in_progress.is_none())
            && self.repo.busy.is_none()
            && !self.repo.changes.committing
            && !self.is_assisted()
            && self.has_changes_to_describe()
    }

    /// The sparkle: writes the message, or stops writing it.
    pub(crate) fn generate_message(&mut self, cx: &mut Context<Self>) {
        if self.ai.is_generating() {
            self.cancel_generation(cx);
        } else {
            self.generate_unless_unsure(false, cx);
        }
    }

    /// Generates the message once a model is chosen, what's typed may be
    /// replaced, and the user agreed to what's sent. Each is asked in turn.
    pub(crate) fn generate_unless_unsure(&mut self, may_replace: bool, cx: &mut Context<Self>) {
        if self.ai.is_generating() || !self.store.preferences.ai_enabled || self.repo.snapshot.as_ref().map_or(true, |s| s.in_progress.is_some()) {
            return;
        }
        self.ai.failure = None;
        self.ai.popover = None;
        cx.notify();
        let status = self.ai.settings.status(FEATURE);
        let missing = match &status {
            Status::NeedsProvider => Some(SparklePopover::Setup),
            Status::NeedsModelChoice => Some(SparklePopover::ChooseModel),
            _ => None,
        };
        if let Some(popover) = missing {
            let at = self.ai.clicked.unwrap_or_else(|| gpui::point(px(self.popover_left() + 30.), px(self.window_height - 90.)));
            self.ai.popover = Some((at, popover, FEATURE));
            return;
        }
        if !self.can_generate_message() {
            return;
        }
        let is_typed = [&self.repo.changes.summary, &self.repo.changes.description].iter().any(|f| !f.read(cx).text().trim().is_empty());
        if is_typed && !may_replace {
            let question = Question {
                title: "Replace Commit Message?".into(),
                message: "The generated message will replace the one you've typed.".into(),
                button: "Replace".into(),
                action: Confirmed::ReplaceMessage,
            };
            return self.ask(question, cx);
        }
        if let Status::NeedsConsent(disclosure) = status {
            self.repo.sheet = Some(Sheet::AiConsent(disclosure, FEATURE));
            return;
        }
        self.start_generation(cx);
    }

    /// The consent sheet's Continue.
    pub(crate) fn agree_to_send(&mut self, disclosure: Disclosure, feature: Feature, cx: &mut Context<Self>) {
        match self.ai.settings.agree(&disclosure) {
            Ok(()) if feature == Feature::ConflictResolution => self.start_ai_conflicts(None, cx),
            Ok(()) if self.is_assisted() => self.commit_assisted(cx),
            Ok(()) => self.start_generation(cx),
            Err(message) if feature == Feature::ConflictResolution => self.repo.ai_conflicts.start_error = Some(message),
            Err(message) => self.ai.failure = Some(Failure { message, is_fixed_in_settings: false }),
        }
        cx.notify();
    }

    fn start_generation(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else { return };
        let request = match self.ai.settings.request(FEATURE) {
            Ok(Some(request)) => request,
            Ok(None) => return,
            Err(message) => {
                self.ai.failure = Some(Failure { message, is_fixed_in_settings: true });
                return;
            }
        };
        let files = self.files_to_commit();
        let (path, transport) = (self.repo.path.clone(), self.ai.transport.clone());
        let amending = self.repo.changes.amending.clone();
        let tip = self.current_tip();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.ai.run = Some(cancelled.clone());
        self.set_message_read_only(true, cx);
        let task = {
            let (cancelled, amending) = (cancelled.clone(), amending.clone());
            cx.background_executor().spawn(async move {
                let failed = |message: String| Failure { message, is_fixed_in_settings: false };
                let diff = files_diff_text(&runtime, &path, &files, amending.as_deref(), &ExecOptions::default()).map_err(|e| failed(e.to_string()))?;
                let instructions = repository_instructions(&path);
                generate_commit_message(&*transport, RetryPolicy::default(), &request, &diff, &instructions, &cancelled)
                    .map_err(|e| Failure { is_fixed_in_settings: e.is_fixed_in_settings(), message: e.message })
            })
        };
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                // Cancelled, or another repository's by now.
                if !this.ai.run.as_ref().is_some_and(|run| Arc::ptr_eq(run, &cancelled)) {
                    return;
                }
                this.ai.run = None;
                this.set_message_read_only(false, cx);
                let still_meant = this.current_tip() == tip && this.repo.changes.amending == amending && this.ai.settings.status(FEATURE) == Status::Ready;
                match result {
                    Ok(message) if still_meant => this.take_generated(message, cx),
                    Ok(_) => {}
                    Err(failure) => this.ai.failure = Some(failure),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn take_generated(&mut self, message: CommitMessage, cx: &mut Context<Self>) {
        self.repo.changes.summary.update(cx, |f, cx| f.set_text(&message.title, cx));
        self.repo.changes.description.update(cx, |f, cx| f.set_text(&message.description, cx));
        self.ai.generated = Some((message.title, message.description));
    }

    pub(crate) fn current_tip(&self) -> Option<String> {
        self.repo.snapshot.as_ref().ok().and_then(|s| s.status.current_tip.clone())
    }

    fn set_message_read_only(&self, read_only: bool, cx: &mut Context<Self>) {
        for field in [&self.repo.changes.summary, &self.repo.changes.description] {
            field.update(cx, |f, cx| f.set_read_only(read_only, cx));
        }
    }

    pub(crate) fn cancel_generation(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = self.ai.run.take() {
            run.store(true, Ordering::Relaxed);
            self.set_message_read_only(false, cx);
            cx.notify();
        }
    }

    /// Stops and forgets what AI was doing: another repository opened, or
    /// AI was turned off.
    pub(crate) fn reset_generation(&mut self, cx: &mut Context<Self>) {
        self.cancel_generation(cx);
        self.ai.failure = None;
        self.ai.popover = None;
        self.ai.generated = None;
    }

    /// Asks for a provider or a model under the button clicked at `at`.
    pub(crate) fn ask_for_model(&mut self, at: Point<Pixels>, feature: Feature, needs_provider: bool) {
        self.ai.popover = Some((at, if needs_provider { SparklePopover::Setup } else { SparklePopover::ChooseModel }, feature));
    }

    pub(crate) fn close_sparkle_popover(&mut self) -> bool {
        self.ai.popover.take().is_some()
    }

    pub(crate) fn remove_ai_provider(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Err(message) = self.ai.settings.remove(id) {
            self.repo.notice = Some(crate::branches::Notice::error(message));
        }
        cx.notify();
    }

    // MARK: Drawing

    /// The message the model wrote, while it's the one in the composer.
    pub(crate) fn written_message(&self, cx: &gpui::App) -> Option<String> {
        let (summary, description) = self.ai.generated.as_ref()?;
        let typed = (self.repo.changes.summary.read(cx).text(), self.repo.changes.description.read(cx).text());
        ((summary.as_str(), description.as_str()) == typed).then(|| format!("{summary}\n{description}"))
    }

    /// The composer's sparkle, or None while AI is off or a merge is being
    /// committed.
    pub(crate) fn sparkle(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.store.preferences.ai_enabled || self.repo.snapshot.as_ref().map_or(true, |s| s.in_progress.is_some()) {
            return None;
        }
        let t = self.theme;
        let d = &t.definition;
        let accent = t.col(d.palette.accent);
        let model = self.ai.settings.model(FEATURE).map(|(_, m)| m.name.clone());
        let title = model.as_ref().map_or("Generate Commit Message".to_string(), |m| format!("Generate Commit Message with {m}"));
        let is_written_by_model = || {
            let typed = (self.repo.changes.summary.read(cx).text(), self.repo.changes.description.read(cx).text());
            self.ai.generated.as_ref().is_some_and(|(s, b)| (s.as_str(), b.as_str()) == typed)
        };
        let (state, help) = if self.ai.is_generating() {
            (Sparkle::Generating, "Cancel Generating Commit Details".to_string())
        } else if model.is_none() {
            (Sparkle::Ready, title)
        } else if !self.has_changes_to_describe() {
            (Sparkle::Disabled, format!("{title}. Select files to generate a commit message."))
        } else if !self.can_generate_message() {
            (Sparkle::Disabled, title)
        } else {
            (if is_written_by_model() { Sparkle::Generated } else { Sparkle::Ready }, title)
        };
        let button = div()
            .id("sparkle")
            .group("sparkle")
            .size(px(SPARKLE))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(d.radii.small));
        let button = match state {
            Sparkle::Generating => {
                use gpui::AnimationExt;
                let turn = gpui::Animation::new(std::time::Duration::from_millis(900)).repeat();
                let arc = icon(Icon::Busy, 14., accent)
                    .with_animation("generating", turn, |svg, at| svg.with_transformation(gpui::Transformation::rotate(gpui::percentage(at))));
                button
                    .child(div().group_hover("sparkle", |s| s.invisible()).child(arc))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .invisible()
                            .group_hover("sparkle", |s| s.visible())
                            .child(div().size(px(9.)).rounded(px(2.)).bg(accent)),
                    )
            }
            Sparkle::Generated => button.child(icon(Icon::Sparkles, 15., accent)),
            _ => button.child(icon(Icon::Sparkles, 15., t.col(d.text2))),
        };
        let button = if state == Sparkle::Disabled {
            button.opacity(0.4)
        } else {
            button.cursor_pointer().button_wash(t.col(d.hover)).on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                this.ai.clicked = Some(event.position());
                this.generate_message(cx);
            }))
        };
        Some(button.when(self.ai.popover.is_none(), |b| b.tooltip(crate::tooltip::tooltip(&t, help))).into_any_element())
    }

    /// Why no message was written, with the way out of it.
    pub(crate) fn generation_failure(&self, cx: &mut Context<Self>) -> Option<Div> {
        let failure = self.ai.failure.as_ref()?;
        let t = self.theme;
        let d = &t.definition;
        let red = d.delete;
        let recover = if failure.is_fixed_in_settings {
            self.small_button("open-ai-settings", "Open AI Settings…").on_click(cx.listener(|this, _, _, cx| this.open_settings(Some(crate::settings::Pane::Ai), cx)))
        } else {
            self.small_button("generate-again", "Try Again").on_click(cx.listener(|this, _, _, cx| this.generate_message(cx)))
        };
        let message = |color, weight| sans(div().flex_1().min_w_0(), &t, 12., weight).text_color(color).child(failure.message.clone());
        Some(if d.is_frost() {
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(div().pt(px(1.)).flex_shrink_0().child(icon(Icon::StatusInvalid, 13., t.col(red))))
                .child(message(t.col(red), 400))
                .child(recover)
        } else {
            div()
                .min_h(px(40.))
                .pl(px(9.))
                .pr(px(8.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(d.radii.card))
                .bg(hsla(t.c(red.at_alpha(0.12, 0.2))))
                .child(div().w(px(18.)).flex_shrink_0().flex().justify_center().child(icon(Icon::Sparkles, 14., t.col(red))))
                .child(message(t.col(d.text), 500))
                .child(recover)
        })
    }

    pub(crate) fn sparkle_popover(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, popover, feature) = self.ai.popover?;
        let is_conflict = feature == Feature::ConflictResolution;
        let t = self.theme;
        let d = &t.definition;
        let heading = |title: &str| sans(div(), &t, text_style::BODY, 700).text_color(t.col(d.text)).child(title.to_string());
        let text = |text: &str| sans(div(), &t, 12., 400).text_color(t.col(d.text2)).child(text.to_string());
        let content = match popover {
            SparklePopover::Setup => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().flex().items_center().gap(px(6.)).child(icon(Icon::Sparkles, 14., t.col(d.text))).child(heading(if is_conflict { "Resolve Conflicts with AI" } else { "Generate Commit Messages" })))
                .child(text("Add a provider to use your own API key with OpenAI-compatible endpoints, Azure, Anthropic, or local providers like Ollama."))
                .child(div().flex().justify_end().child(self.sheet_button(
                    "set-up-ai",
                    "Open AI Settings…".into(),
                    true,
                    cx.listener(|this, _, _, cx| {
                        this.ai.popover = None;
                        this.open_settings(Some(crate::settings::Pane::Ai), cx);
                        cx.notify();
                    }),
                ))),
            SparklePopover::ChooseModel => {
                let mut list = div().flex().flex_col();
                for (ix, (provider, model)) in self.ai.settings.models().enumerate() {
                    list = list.child(
                        div()
                            .id(ix)
                            .py(px(6.))
                            .px(px(4.))
                            .flex()
                            .gap(px(8.))
                            .rounded(px(d.radii.small))
                            .cursor_pointer()
                            .button_wash(t.col(d.hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ai.popover = None;
                                match this.ai.settings.choose_model(feature, ix) {
                                    Ok(()) if is_conflict => this.start_ai_conflicts(Some(at), cx),
                                    Err(message) if is_conflict => this.repo.ai_conflicts.start_error = Some(message),
                                    // The card says it's ready.
                                    Ok(()) if this.is_assisted() => {}
                                    Ok(()) => this.generate_unless_unsure(false, cx),
                                    Err(message) => this.ai.failure = Some(Failure { message, is_fixed_in_settings: false }),
                                }
                                cx.notify();
                            }))
                            .child(div().flex_1().min_w_0().truncate().child(model.name.clone()))
                            .child(div().flex_shrink_0().max_w(px(120.)).truncate().text_color(t.col(d.text2)).child(provider.name.clone()))
                            .when(ix > 0, |r| r.border_t_1().border_color(t.col(d.line))),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(heading(if is_conflict { "Choose a model" } else { "Choose a Model" }))
                    .children((!is_conflict).then(|| text("Pick the model that writes commit messages. You can change it in Settings ▸ AI.")))
                    .child(div().id("models").max_h(px(260.)).overflow_y_scroll().child(list))
            }
        };
        let viewport = window.viewport_size();
        let card = div()
            .id("sparkle-popover")
            .absolute()
            .left((at.x - px(24.)).min(viewport.width - px(POPOVER_WIDTH + 12.)).max(px(12.)))
            .map(|c| if is_conflict { c.top(at.y + px(20.)) } else { c.bottom((viewport.height - at.y + px(20.)).max(px(12.))) })
            .w(px(POPOVER_WIDTH))
            .p(px(16.))
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(content);
        let close = cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
            this.ai.popover = None;
            cx.notify();
        });
        Some(div().id("sparkle-popover-layer").absolute().inset_0().occlude().on_mouse_down(gpui::MouseButton::Left, close).child(card).into_any_element())
    }

    /// "Send Changes to X?": what's sent, and where.
    pub(crate) fn consent_layer(&self, disclosure: &Disclosure, feature: Feature, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let mut list = div().p(px(12.)).flex().flex_col().gap(px(4.)).rounded(px(d.radii.card)).bg(t.col(d.field));
        for item in &disclosure.sent {
            list = list.child(
                sans(div(), &t, 12., 400)
                    .flex()
                    .gap(px(8.))
                    .child(div().flex_shrink_0().text_color(t.col(d.text2)).child("•"))
                    .child(div().flex_1().min_w_0().child(*item)),
            );
        }
        let content = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(list)
            .child(sans(div(), &t, 11., 400).text_color(t.col(d.text3)).child(disclosure.advice.clone()));
        self.modal_card(
            format!("Send {} to {}?", if feature == Feature::ConflictResolution { "Conflicts" } else { "Changes" }, disclosure.provider_name),
            Some(disclosure.summary.clone()),
            SHEET_STANDARD_WIDTH,
            Some(content),
            Some("Cancel".into()),
            Some("Continue".into()),
            true,
            cx.listener(|this, _, _, cx| this.confirm_sheet(cx)),
            cx,
        )
    }
}
