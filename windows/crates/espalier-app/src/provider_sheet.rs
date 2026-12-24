// Adding or editing an AI provider, and one of its models over it
// (ProviderSheet.swift, ModelSheet.swift). A model goes back to the
// provider; nothing is saved until the provider is.

use crate::motion::Washed;
use espalier_ai::{
    make_model, make_provider, model_problem, provider_problem, requires_new_secret, AuthKind, Effort, Model, Provider, ProviderForm, ProviderKind, WireApi,
};
use espalier_theme::text_style;
use gpui::{div, prelude::*, px, AnyElement, Context, Div, Entity, Focusable};

use crate::branches::{Sheet, SHEET_STANDARD_WIDTH};
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::style::{sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::MainWindow;

#[derive(Clone)]
pub struct ProviderSheet {
    existing: Option<Provider>,
    name: Entity<TextField>,
    url: Entity<TextField>,
    version: Entity<TextField>,
    timeout: Entity<TextField>,
    secret: Entity<TextField>,
    kind: ProviderKind,
    wire_api: WireApi,
    auth_kind: AuthKind,
    models: Vec<Model>,
    problem: Option<String>,
    /// Once saving was tried, the message follows the fields.
    has_tried: bool,
    model: Option<ModelSheet>,
}

#[derive(Clone)]
struct ModelSheet {
    index: Option<usize>,
    name: Entity<TextField>,
    id: Entity<TextField>,
    effort: Option<Effort>,
    problem: Option<String>,
    has_tried: bool,
}

/// A choice in one of the sheets' menus.
#[derive(Clone, Copy, Debug)]
pub enum ProviderChoice {
    Kind(ProviderKind),
    WireApi(WireApi),
    Auth(AuthKind),
    Effort(Option<Effort>),
    EditModel(usize),
    RemoveModel(usize),
}

const KINDS: [ProviderKind; 3] = [ProviderKind::OpenAi, ProviderKind::Azure, ProviderKind::Anthropic];

fn kind_title(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::OpenAi => "OpenAI / OpenAI-compatible",
        ProviderKind::Azure => "Azure",
        ProviderKind::Anthropic => "Anthropic",
    }
}

pub fn kind_short_title(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::OpenAi => "OpenAI-compatible",
        kind => kind_title(kind),
    }
}

fn url_placeholder(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::OpenAi => "https://api.openai.com/v1",
        ProviderKind::Azure => "https://<resource>.openai.azure.com/",
        ProviderKind::Anthropic => "https://api.anthropic.com",
    }
}

fn wire_title(wire: WireApi) -> &'static str {
    match wire {
        WireApi::Completions => "Chat completions (default)",
        WireApi::Responses => "Responses (GPT-5 series)",
    }
}

fn auth_title(kind: AuthKind) -> &'static str {
    match kind {
        AuthKind::ApiKey => "API key",
        AuthKind::Bearer => "Bearer token",
        AuthKind::None => "None",
    }
}

fn effort_title(effort: Option<Effort>) -> &'static str {
    effort.map_or("Default (provider's choice)", Effort::title)
}

impl ProviderSheet {
    fn form(&self, cx: &gpui::App) -> ProviderForm {
        let text = |field: &Entity<TextField>| field.read(cx).text().to_string();
        ProviderForm {
            name: text(&self.name),
            kind: self.kind,
            base_url: text(&self.url),
            wire_api: self.wire_api,
            azure_api_version: text(&self.version),
            auth_kind: self.auth_kind,
            secret: text(&self.secret),
            request_timeout_seconds: text(&self.timeout),
            models: self.models.clone(),
        }
    }

    fn check(&mut self, cx: &gpui::App) {
        if self.has_tried {
            self.problem = provider_problem(&self.form(cx), self.existing.as_ref());
        }
        let others = |index: Option<usize>| -> Vec<&str> { self.models.iter().enumerate().filter(|(ix, _)| Some(*ix) != index).map(|(_, m)| m.id.as_str()).collect() };
        if let Some(model) = self.model.as_ref().filter(|m| m.has_tried) {
            let problem = model_problem(model.id.read(cx).text(), &others(model.index));
            if let Some(model) = &mut self.model {
                model.problem = problem;
            }
        }
    }

    /// Closes the model's sheet; false when there's none.
    pub fn close_model(&mut self) -> bool {
        self.model.take().is_some()
    }
}

impl MainWindow {
    fn sheet_field(&self, placeholder: &'static str, text: &str, is_secret: bool, cx: &mut Context<Self>) -> Entity<TextField> {
        let look = FieldLook::body(&self.theme);
        let field = cx.new(|cx| {
            let field = TextField::new(cx, placeholder, false, look);
            if is_secret { field.secret() } else { field }
        });
        field.update(cx, |f, cx| f.set_text(text, cx));
        cx.subscribe(&field, |this, _, event, cx| match event {
            FieldEvent::DeleteBeforeStart | FieldEvent::Key(_) => {}
            FieldEvent::Submit | FieldEvent::Next => this.confirm_sheet(cx),
            FieldEvent::Changed => {
                if let Some(Sheet::Provider(sheet)) = &mut this.repo.sheet {
                    sheet.check(cx);
                }
                cx.notify();
            }
        })
        .detach();
        field
    }

    /// Opens the sheet: for a new provider, or the one with this id.
    pub(crate) fn open_provider_sheet(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        let existing = id.and_then(|id| self.ai.settings.provider(id)).cloned();
        let of = |text: fn(&Provider) -> String| existing.as_ref().map(text).unwrap_or_default();
        let kind = existing.as_ref().map(|p| p.kind).unwrap_or_default();
        let name = self.sheet_field("My provider", &of(|p| p.name.clone()), false, cx);
        self.pending_focus = Some(name.focus_handle(cx));
        self.repo.sheet = Some(Sheet::Provider(Box::new(ProviderSheet {
            name,
            url: self.sheet_field(url_placeholder(kind), &of(|p| p.base_url.clone()), false, cx),
            version: self.sheet_field("2024-10-21", &of(|p| p.azure_api_version.clone().unwrap_or_default()), false, cx),
            timeout: self.sheet_field("Default", &of(|p| p.request_timeout_seconds.map(|s| s.to_string()).unwrap_or_default()), false, cx),
            secret: self.sheet_field("Required", "", true, cx),
            kind,
            wire_api: existing.as_ref().and_then(|p| p.wire_api).unwrap_or_default(),
            auth_kind: existing.as_ref().map(|p| p.auth_kind).unwrap_or_default(),
            models: existing.as_ref().map(|p| p.models.clone()).unwrap_or_default(),
            existing,
            problem: None,
            has_tried: false,
            model: None,
        })));
        cx.notify();
    }

    fn open_model_sheet(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let Some(Sheet::Provider(sheet)) = &self.repo.sheet else { return };
        let model = index.and_then(|ix| sheet.models.get(ix)).cloned().unwrap_or_default();
        let name = self.sheet_field("GPT-4o", &model.name, false, cx);
        let id = self.sheet_field("gpt-4o", &model.id, false, cx);
        self.pending_focus = Some(name.focus_handle(cx));
        if let Some(Sheet::Provider(sheet)) = &mut self.repo.sheet {
            sheet.model = Some(ModelSheet { index, name, id, effort: model.reasoning_effort, problem: None, has_tried: false });
        }
        cx.notify();
    }

    /// Add or Save, in whichever of the two sheets is in front.
    pub(crate) fn confirm_provider(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(Sheet::Provider(sheet)) = &mut self.repo.sheet else { return };
        if let Some(model) = &mut sheet.model {
            model.has_tried = true;
            sheet.check(cx);
            let Some(model) = sheet.model.take_if(|m| m.problem.is_none()) else { return };
            let made = make_model(model.id.read(cx).text(), model.name.read(cx).text(), model.effort);
            match model.index.and_then(|ix| sheet.models.get_mut(ix)) {
                Some(slot) => *slot = made,
                None => sheet.models.push(made),
            }
            sheet.check(cx);
            return;
        }
        sheet.has_tried = true;
        sheet.check(cx);
        if sheet.problem.is_some() {
            return;
        }
        let (provider, secret) = make_provider(&sheet.form(cx), sheet.existing.as_ref());
        match self.ai.settings.put(provider, secret) {
            Ok(()) => self.repo.sheet = None,
            Err(message) => sheet.problem = Some(message),
        }
    }

    pub(crate) fn choose_in_provider(&mut self, choice: ProviderChoice, cx: &mut Context<Self>) {
        if let ProviderChoice::EditModel(ix) = choice {
            return self.open_model_sheet(Some(ix), cx);
        }
        let Some(Sheet::Provider(sheet)) = &mut self.repo.sheet else { return };
        match choice {
            ProviderChoice::Kind(kind) => {
                sheet.kind = kind;
                sheet.url.update(cx, |f, cx| f.set_placeholder(url_placeholder(kind), cx));
            }
            ProviderChoice::WireApi(wire) => sheet.wire_api = wire,
            ProviderChoice::Auth(kind) => sheet.auth_kind = kind,
            ProviderChoice::Effort(effort) => {
                if let Some(model) = &mut sheet.model {
                    model.effort = effort;
                }
            }
            ProviderChoice::RemoveModel(ix) if ix < sheet.models.len() => {
                sheet.models.remove(ix);
            }
            _ => {}
        }
        sheet.check(cx);
        cx.notify();
    }

    // MARK: Drawing

    /// A label at the left of its control; without one, a note under them.
    pub(crate) fn form_row(&self, label: &str, control: impl IntoElement) -> Div {
        let label = if label.is_empty() { String::new() } else { format!("{label}:") };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(sans(div().w(px(130.)).flex_shrink_0().text_right(), &self.theme, text_style::BODY, 400).child(label))
            .child(div().flex_1().min_w_0().child(control))
    }

    fn form_note(&self, text: &str) -> Div {
        let t = &self.theme;
        self.form_row("", sans(div(), t, 12., 400).text_color(t.col(t.definition.text3)).child(text.to_string()))
    }

    pub(crate) fn capsule_field(&self, field: &Entity<TextField>) -> Div {
        let t = &self.theme;
        let (name, color) = (field.clone(), crate::style::hsla(t.accent().with_alpha(0.55)));
        // The focus ring, inside the capsule's edge.
        let ring = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                if name.read(cx).focus_handle(cx).is_focused(window) {
                    window.paint_quad(gpui::outline(bounds, color, gpui::BorderStyle::Solid).corner_radii(bounds.size.height / 2.).border_widths(px(2.)));
                }
            },
        );
        div()
            .relative()
            .h(px(28.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded_full()
            .bg(t.col(t.definition.field))
            .child(div().flex_1().min_w_0().child(field.clone()))
            .child(ring.absolute().inset_0())
    }

    /// A capsule showing the choice, which opens the others as a menu.
    fn capsule_menu(&self, id: &'static str, title: &str, choices: Vec<(&'static str, bool, ProviderChoice)>, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        div().flex().child(
            sans(div(), t, text_style::BODY, 500)
                .id(id)
                .h(px(28.))
                .pl(px(12.))
                .pr(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded_full()
                .cursor_pointer()
                .bg(t.col(d.field))
                .button_wash(t.col(d.hover))
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    let entries = choices.iter().map(|(title, is_chosen, choice)| MenuEntry::choice(title, "", *is_chosen, MenuAction::Provider(*choice))).collect();
                    this.open_menu(event.position(), entries, cx);
                }))
                .child(title.to_string())
                .child(icon(Icon::ChevronUpDown, 11., t.col(d.text2))),
        )
    }

    pub(crate) fn provider_layer(&self, sheet: &ProviderSheet, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(model) = &sheet.model {
            return self.model_layer(model, cx);
        }
        let t = self.theme;
        let d = &t.definition;
        let note = |text: &str| sans(div(), &t, 12., 400).text_color(t.col(d.text3)).child(text.to_string());
        let line = || div().h(px(1.)).flex_shrink_0().bg(t.col(d.line));
        let keeps_secret = !requires_new_secret(sheet.auth_kind, sheet.existing.as_ref());
        sheet.secret.update(cx, |f, cx| f.set_placeholder(if keeps_secret { "Unchanged" } else { "Required" }, cx));

        let kinds = KINDS.map(|k| (kind_title(k), k == sheet.kind, ProviderChoice::Kind(k))).to_vec();
        let wires = [WireApi::Completions, WireApi::Responses].map(|w| (wire_title(w), w == sheet.wire_api, ProviderChoice::WireApi(w))).to_vec();
        let auths = [AuthKind::ApiKey, AuthKind::Bearer, AuthKind::None].map(|a| (auth_title(a), a == sheet.auth_kind, ProviderChoice::Auth(a))).to_vec();
        let timeout = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.capsule_field(&sheet.timeout).w(px(100.)))
            .child(sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child("seconds"));
        let form = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(self.form_row("Name", self.capsule_field(&sheet.name)))
            .child(self.form_row("Type", self.capsule_menu("provider-type", kind_title(sheet.kind), kinds, cx)))
            .child(self.form_row("Base URL", self.capsule_field(&sheet.url)))
            .when(sheet.kind != ProviderKind::Anthropic, |f| f.child(self.form_row("API Format", self.capsule_menu("provider-format", wire_title(sheet.wire_api), wires, cx))))
            .when(sheet.kind == ProviderKind::Azure, |f| f.child(self.form_row("Azure API Version", self.capsule_field(&sheet.version))))
            .child(self.form_row("Request Timeout", timeout))
            .child(self.form_row("Authentication", self.capsule_menu("provider-auth", auth_title(sheet.auth_kind), auths, cx)))
            .child(match sheet.auth_kind {
                AuthKind::None => self.form_note("No credentials will be sent with requests to this provider."),
                AuthKind::Bearer => self.form_row("Bearer Token", self.capsule_field(&sheet.secret)),
                AuthKind::ApiKey => self.form_row("API Key", self.capsule_field(&sheet.secret)),
            });

        let mut models = div().id("provider-models").max_h(px(180.)).overflow_y_scroll().flex().flex_col();
        if sheet.models.is_empty() {
            models = models.child(line()).child(note("No models yet. Add at least one to use this provider.").py(px(9.)));
        }
        for (ix, model) in sheet.models.iter().enumerate() {
            let detail = model.reasoning_effort.map_or(model.id.clone(), |e| format!("{} · Reasoning: {}", model.id, e.title()));
            let entries = move || {
                vec![
                    MenuEntry::item("Edit…", MenuAction::Provider(ProviderChoice::EditModel(ix))),
                    MenuEntry::item("Remove", MenuAction::Provider(ProviderChoice::RemoveModel(ix))),
                ]
            };
            let more = div()
                .id(("model-actions", ix))
                .size(px(24.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .button_wash(t.col(d.hover))
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| this.open_menu(event.position(), entries(), cx)))
                .child(icon(Icon::Ellipsis, 14., t.col(d.text2)));
            models = models.child(line()).child(
                div()
                    .min_h(px(45.))
                    .py(px(7.))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(16.))
                    .child(div().flex_1().min_w_0().child(sans(div(), &t, text_style::BODY, 500).truncate().child(model.name.clone())).child(note(&detail).truncate()))
                    .child(more)
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| this.open_menu(event.position, entries(), cx)),
                    ),
            );
        }
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(form)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(sans(div(), &t, text_style::BODY, 700).text_color(t.col(d.text2)).pb(px(4.)).child("Models"))
                    .child(note("Tell Espalier which models this provider offers. Each one appears in the model pickers for AI features.").pb(px(8.)))
                    .child(models)
                    .child(line())
                    .child(
                        div()
                            .pt(px(9.))
                            .flex()
                            .justify_end()
                            .child(self.small_button("add-model", "Add Model…").on_click(cx.listener(|this, _, _, cx| this.open_model_sheet(None, cx)))),
                    ),
            )
            .children(sheet.problem.as_ref().map(|p| self.icon_line(Icon::StatusInvalid, d.delete, d.text2, p.clone())));
        let (title, save) = if sheet.existing.is_some() { ("Edit Provider", "Save") } else { ("Add Provider", "Add") };
        self.provider_card(title, save, content, cx)
    }

    fn model_layer(&self, model: &ModelSheet, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = &self.theme.definition;
        let mut efforts = vec![(effort_title(None), model.effort.is_none(), ProviderChoice::Effort(None))];
        efforts.extend(Effort::ALL.map(|e| (e.title(), model.effort == Some(e), ProviderChoice::Effort(Some(e)))));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(self.form_row("Display Name", self.capsule_field(&model.name)))
            .child(self.form_row("Model Identifier", self.capsule_field(&model.id)))
            .child(self.form_note("The display name is what the model pickers show. The identifier is the exact name your provider expects, such as gpt-4o or llama3."))
            .child(self.form_row("Reasoning Effort", self.capsule_menu("model-effort", effort_title(model.effort), efforts, cx)))
            .child(self.form_note("Reasoning models, such as o3 or GPT-5, think before they answer. Higher levels are slower but do better on complex tasks. Leave it on Default for other models, or to let the provider choose."))
            .children(model.problem.as_ref().map(|p| self.icon_line(Icon::StatusInvalid, d.delete, d.text2, p.clone())));
        let (title, save) = if model.index.is_some() { ("Edit Model", "Save") } else { ("Add Model", "Add") };
        self.provider_card(title, save, content, cx)
    }

    fn provider_card(&self, title: &str, save: &str, content: Div, cx: &mut Context<Self>) -> Option<AnyElement> {
        let confirm = cx.listener(|this, _, _, cx| this.confirm_provider(cx));
        self.modal_card(title.into(), None, SHEET_STANDARD_WIDTH, Some(content), Some("Cancel".into()), Some(save.into()), true, confirm, cx)
    }
}
