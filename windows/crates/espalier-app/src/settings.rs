// The Settings window (SettingsView.swift, SettingsComponents.swift and the
// panes): a sidebar of panes, each a page of titled cards whose rows have a
// control at the end. Changes apply at once, and invalid values are never
// written.

use crate::motion::Washed;
use std::path::PathBuf;
use std::rc::Rc;

use espalier_ai::{AuthKind, Feature};
use espalier_git::{config_lock_file, global_config_path, global_settings, is_valid_author_name, sanitized_ref_name, set_global_value};
use espalier_git::{ExecOptions, GitError, GlobalSettings};
use espalier_theme::{metrics, text_style, BackgroundTint, Color, DesignPalette, DesignTheme, Dynamic, Look, Theme};
use gpui::{
    deferred, div, linear_color_stop, linear_gradient, prelude::*, px, size, AnyElement, App, Bounds, Context, Div, Entity, Focusable, MouseButton, Pixels,
    Point, SharedString, Stateful, TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowOptions,
};

use crate::rail::SidebarStyle;
use crate::formatting::{self, NumberFormat, DATE_FORMATS, TIME_FORMATS};
use crate::icons::{icon, Icon};
use crate::preferences::{AppAppearance, ChangesStrategy, Confirmations, Preferences};
use crate::style::{card_shadow, hsla, mono, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::MainWindow;

const HEIGHT: f32 = 680.;
const HEADER_HEIGHT: f32 = 52.;
const ROW_HEIGHT: f32 = 45.;
const ROW_PADDING: f32 = 9.;
const ROW_SPACING: f32 = 16.;
pub(crate) const CONTROL_WIDTH: f32 = 200.;
const TAB_SIZES: [usize; 9] = [1, 2, 3, 4, 5, 6, 8, 10, 12];
const SWATCH: f32 = 20.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Accounts,
    Git,
    Integrations,
    Appearance,
    Notifications,
    Prompts,
    Ai,
    Home,
    Advanced,
}

impl Pane {
    const ALL: [Self; 9] = [Self::Accounts, Self::Git, Self::Integrations, Self::Home, Self::Appearance, Self::Notifications, Self::Prompts, Self::Ai, Self::Advanced];

    fn title(self) -> &'static str {
        match self {
            Self::Accounts => "Accounts",
            Self::Git => "Git",
            Self::Integrations => "Integrations",
            Self::Appearance => "Appearance",
            Self::Notifications => "Notifications",
            Self::Prompts => "Prompts",
            Self::Ai => "AI",
            Self::Home => "Home",
            Self::Advanced => "Advanced",
        }
    }

    fn symbol(self) -> Icon {
        match self {
            Self::Home => Icon::House,
            Self::Advanced => Icon::Settings,
            Self::Accounts => Icon::Accounts,
            Self::Git => Icon::Branch,
            Self::Integrations => Icon::Integrations,
            Self::Appearance => Icon::Appearance,
            Self::Notifications => Icon::Notifications,
            Self::Prompts => Icon::Prompts,
            Self::Ai => Icon::Sparkles,
        }
    }

    fn color(self) -> Dynamic {
        match self {
            Self::Accounts => Dynamic::fixed(0x4767E0, 0x4A63D6),
            Self::Git => Dynamic::fixed(0xF0862A, 0xD9741A),
            Self::Integrations => Dynamic::fixed(0xE0A21B, 0xC48A10),
            Self::Appearance => Dynamic::fixed(0xD34B8E, 0xBA3D7C),
            Self::Notifications => Dynamic::fixed(0xE0533D, 0xC8432F),
            Self::Prompts => Dynamic::fixed(0x1C9C9A, 0x178685),
            Self::Home => Dynamic::fixed(0x3E9A57, 0x338448),
            Self::Advanced => Dynamic::fixed(0x6B7A90, 0x5B6A80),
            Self::Ai => Dynamic::fixed(0x9061D6, 0x7D52C2),
        }
    }
}

type Choose = Rc<dyn Fn(usize, &mut SettingsWindow, &mut Context<SettingsWindow>)>;

/// An open pop-up's choices, over the window.
struct PopUp {
    position: Point<Pixels>,
    titles: Vec<String>,
    /// Headings, by the choice each is above.
    headings: Vec<(usize, String)>,
    chosen: Option<usize>,
    width: f32,
    choose: Choose,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BranchChoice {
    Main,
    Master,
    Other,
}

/// The Git pane's values: git's own, and what's typed.
struct GitValues {
    loaded: Result<GlobalSettings, String>,
    branch: BranchChoice,
    /// A lock file in the way, and the values to write once it's gone.
    locked: Option<(PathBuf, Vec<(&'static str, String)>)>,
    problem: Option<String>,
}

pub struct SettingsWindow {
    pub(crate) main: Entity<MainWindow>,
    pane: Pane,
    popup: Option<PopUp>,
    git: GitValues,
    name: Entity<TextField>,
    email: Entity<TextField>,
    branch: Entity<TextField>,
    /// Each account's name and email fields, by its key.
    pub(crate) identities: std::collections::BTreeMap<String, [Entity<TextField>; 2]>,
    /// The email fields where Other was chosen, whatever is typed.
    pub(crate) other_emails: std::collections::HashSet<gpui::EntityId>,
    /// Why the last account couldn't be signed out.
    /// Has the keys while no field does.
    keys: gpui::FocusHandle,
    account_problem: Option<String>,
}

impl MainWindow {
    /// Opens Settings, at `pane` when it says, or brings it forward.
    pub(crate) fn open_settings(&mut self, pane: Option<Pane>, cx: &mut Context<Self>) {
        let main = cx.entity();
        let existing = self.settings_window;
        let is_test = crate::is_test_run();
        let width = if self.theme.definition.is_frost() { 720. } else { 760. };
        // Test runs keep to the leftmost screen, as the main window does.
        let display_id = if is_test { crate::leftmost_display(cx) } else { self.display_id };
        cx.spawn(async move |this, cx| {
            if let Some(handle) = existing {
                let shown = handle.update(cx, |settings: &mut SettingsWindow, window, cx| {
                    settings.pane = pane.unwrap_or(settings.pane);
                    if !is_test {
                        window.activate_window();
                    }
                    cx.notify();
                });
                if shown.is_ok() {
                    return;
                }
            }
            let options = cx.update(|cx| WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(display_id, size(px(width), px(HEIGHT)), cx))),
                display_id,
                focus: !is_test,
                is_resizable: false,
                titlebar: Some(TitlebarOptions { title: Some("Settings".into()), appears_transparent: true, traffic_light_position: None }),
                ..Default::default()
            });
            let opened = cx.open_window(options, move |window, cx| {
                crate::hold_size(size(px(width), px(HEIGHT)), window);
                cx.new(|cx| SettingsWindow::new(main, pane.unwrap_or(Pane::Git), window, cx))
            }).await;
            if let Ok(handle) = opened {
                let _ = this.update(cx, |this, _| this.settings_window = Some(handle));
            }
        })
        .detach();
    }
}

impl SettingsWindow {
    fn new(main: Entity<MainWindow>, pane: Pane, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let look = FieldLook::body(&main.read(cx).theme);
        cx.observe(&main, |this, main, cx| {
            let look = FieldLook::body(&main.read(cx).theme);
            for field in [&this.name, &this.email, &this.branch].into_iter().chain(this.identities.values().flatten()) {
                field.update(cx, |f, cx| f.set_look(look.clone(), cx));
            }
            cx.notify();
        })
        .detach();
        let fields = ["Your Name", "name@example.com", "Branch name"].map(|placeholder| Self::new_field(placeholder, &look, window, cx));
        let [name, email, branch] = fields;
        // Closing the window leaves its field too.
        window.on_window_should_close(cx, {
            let this = cx.entity();
            move |_, cx| {
                this.update(cx, |this, cx| {
                    for field in [this.name.clone(), this.email.clone(), this.branch.clone()].into_iter().chain(this.identities.values().flatten().cloned().collect::<Vec<_>>()) {
                        this.commit_field(&field, cx);
                    }
                });
                true
            }
        });
        let mut this = Self {
            main,
            pane,
            popup: None,
            git: GitValues { loaded: Err(String::new()), branch: BranchChoice::Main, locked: None, problem: None },
            name,
            email,
            branch,
            identities: Default::default(),
            other_emails: Default::default(),
            account_problem: None,
            keys: cx.focus_handle(),
        };
        window.focus(&this.keys, cx);
        this.load_git(cx);
        this
    }

    /// A field that's written on Enter, and on leaving it.
    pub(crate) fn new_field(placeholder: &'static str, look: &FieldLook, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextField> {
        let field = cx.new(|cx| TextField::new(cx, placeholder, false, look.clone()));
        cx.subscribe(&field, |this: &mut Self, field, event: &FieldEvent, cx| match event {
            FieldEvent::DeleteBeforeStart | FieldEvent::Key(_) => {}
            FieldEvent::Next | FieldEvent::Submit => this.commit_field(&field, cx),
            FieldEvent::Changed => cx.notify(),
        })
        .detach();
        let handle = field.read(cx).focus_handle(cx);
        let left = field.clone();
        cx.on_blur(&handle, window, move |this, _, cx| this.commit_field(&left, cx)).detach();
        field
    }

    fn theme(&self, cx: &App) -> Theme {
        self.main.read(cx).theme
    }

    pub(crate) fn preferences(&self, cx: &App) -> Preferences {
        self.main.read(cx).store.preferences.clone()
    }

    pub(crate) fn change(&mut self, change: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        self.main.update(cx, |main, cx| main.change_preferences(change, cx));
    }

    // MARK: Git's configuration

    fn load_git(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = self.main.read(cx).runtime.clone() else {
            self.git.loaded = Err("Git isn't installed with Espalier.".into());
            return;
        };
        self.git.loaded = global_settings(&runtime, &home(), &ExecOptions::default()).map_err(|e| e.to_string());
        if let Ok(settings) = self.git.loaded.clone() {
            self.name.update(cx, |f, cx| f.set_text(settings.name.as_deref().unwrap_or_default(), cx));
            self.email.update(cx, |f, cx| f.set_text(settings.email.as_deref().unwrap_or_default(), cx));
            let (choice, other) = match settings.default_branch.as_str() {
                "main" => (BranchChoice::Main, ""),
                "master" => (BranchChoice::Master, ""),
                other => (BranchChoice::Other, other),
            };
            self.git.branch = choice;
            self.branch.update(cx, |f, cx| f.set_text(other, cx));
        }
    }

    /// Writes a field's value when it's valid and differs from git's. An
    /// empty name or email goes back to git's.
    pub(crate) fn commit_field(&mut self, field: &Entity<TextField>, cx: &mut Context<Self>) {
        let identity = self.identities.iter().find_map(|(key, fields)| fields.iter().position(|f| f == field).map(|ix| (key.clone(), ix == 1)));
        if let Some((key, is_email)) = identity {
            return self.commit_identity_field(&key, is_email, field, cx);
        }
        let Ok(settings) = self.git.loaded.clone() else { return };
        let typed = field.read(cx).text().to_string();
        if *field == self.name {
            let current = settings.name.unwrap_or_default();
            if typed.trim().is_empty() {
                field.update(cx, |f, cx| f.set_text(&current, cx));
            } else if is_valid_author_name(&typed) && typed != current {
                self.write_git("user.name", typed, cx);
            }
        } else if *field == self.email {
            let current = settings.email.unwrap_or_default();
            let trimmed = typed.trim().to_string();
            if trimmed.is_empty() {
                field.update(cx, |f, cx| f.set_text(&current, cx));
                return;
            }
            if trimmed != typed {
                field.update(cx, |f, cx| f.set_text(&trimmed, cx));
            }
            if trimmed != current {
                self.write_git("user.email", trimmed, cx);
            }
        } else if self.git.branch == BranchChoice::Other {
            let name = sanitized_ref_name(&typed);
            if name.is_empty() {
                return;
            }
            if name != typed {
                field.update(cx, |f, cx| f.set_text(&name, cx));
            }
            if name != settings.default_branch {
                self.write_git("init.defaultBranch", name, cx);
            }
        }
        cx.notify();
    }

    fn write_git(&mut self, key: &'static str, value: String, cx: &mut Context<Self>) {
        let Some(runtime) = self.main.read(cx).runtime.clone() else { return };
        self.git.problem = None;
        match set_global_value(&runtime, &home(), key, &value, &ExecOptions::default()) {
            Ok(()) => {
                if let Ok(settings) = &mut self.git.loaded {
                    match key {
                        "user.name" => settings.name = Some(value),
                        "user.email" => settings.email = Some(value),
                        _ => settings.default_branch = value,
                    }
                }
            }
            Err(error) => match config_lock_file(&error) {
                Some(path) => {
                    let mut waiting = self.git.locked.take().map(|(_, waiting)| waiting).unwrap_or_default();
                    waiting.retain(|(k, _)| *k != key);
                    waiting.push((key, value));
                    self.git.locked = Some((path, waiting));
                }
                None => self.git.problem = Some(failure(&error)),
            },
        }
        cx.notify();
    }

    fn delete_lock_file(&mut self, cx: &mut Context<Self>) {
        let Some((path, waiting)) = self.git.locked.take() else { return };
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                self.git.problem = Some(format!("Couldn't delete the lock file: {error}"));
                self.git.locked = Some((path, waiting));
            }
            _ => {
                for (key, value) in waiting {
                    self.write_git(key, value, cx);
                }
            }
        }
        cx.notify();
    }

    fn edit_global_config(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = self.main.read(cx).runtime.clone() else { return };
        if let Err(message) = open_global_config(&runtime) {
            self.git.problem = Some(message);
        }
        cx.notify();
    }

    // MARK: Rows

    fn page(&self, t: &Theme, sections: Vec<Div>) -> Stateful<Div> {
        let is_cards = !t.definition.is_frost();
        let mut page = div()
            .id("settings-page")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(if is_cards { 24. } else { 20. }))
            .pt(px(6.))
            .pb(px(if is_cards { 24. } else { 20. }))
            .flex()
            .flex_col()
            .when(is_cards, |p| p.gap(px(22.)));
        for (ix, section) in sections.into_iter().enumerate() {
            let section = section.flex_shrink_0();
            page = page.child(if !is_cards && ix > 0 { section.border_t_1().border_color(t.col(t.definition.line)) } else { section });
        }
        page
    }

    pub(crate) fn section(&self, t: &Theme, title: Option<&str>, rows: Vec<Div>) -> Div {
        let d = &t.definition;
        let is_cards = !d.is_frost();
        let mut list = div().flex().flex_col();
        for (ix, row) in rows.into_iter().enumerate() {
            list = list.child(row.when(ix > 0, |r| r.border_t_1().border_color(t.col(d.line))));
        }
        let label = title.map(|title| {
            let label = if is_cards {
                sans(div(), t, text_style::BODY, 700).text_color(t.col(d.text2)).pl(px(4.)).pb(px(8.))
            } else {
                sans(div(), t, 11., 600).text_color(t.col(d.text3)).pt(px(18.)).pb(px(4.))
            };
            label.child(title.to_string())
        });
        let list = if is_cards {
            list.px(px(16.)).py(px(4.)).bg(t.col(d.background)).rounded(px(d.radii.card)).shadow(card_shadow(t))
        } else {
            list
        };
        div().flex().flex_col().children(label).child(list)
    }

    pub(crate) fn row(&self, t: &Theme, title: &str, description: Option<&str>, control: impl IntoElement) -> Div {
        self.tall_row(t, title, description, control, None)
    }

    /// A row with something under its control and text.
    pub(crate) fn tall_row(&self, t: &Theme, title: &str, description: Option<&str>, control: impl IntoElement, footer: Option<AnyElement>) -> Div {
        let d = &t.definition;
        let text = div()
            .flex_1()
            .min_w_0()
            .child(sans(div(), t, text_style::BODY, 500).child(title.to_string()))
            .children(description.map(|text| sans(div(), t, 12., 400).pt(px(2.)).text_color(t.col(d.text3)).child(text.to_string())));
        div()
            .min_h(px(ROW_HEIGHT))
            .py(px(ROW_PADDING))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(6.))
            .child(div().flex().items_center().gap(px(ROW_SPACING)).child(text).child(div().flex_shrink_0().child(control)))
            .children(footer)
    }

    pub(crate) fn toggle_row(
        &self,
        t: &Theme,
        title: &'static str,
        description: Option<&str>,
        is_on: bool,
        set: impl Fn(&mut Preferences, bool) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let set = Rc::new(set);
        self.switch_row(
            t,
            title,
            description,
            is_on,
            move |this, on, cx| {
                let set = set.clone();
                this.change(move |p| set(p, on), cx);
            },
            cx,
        )
    }

    /// A switch that `turn` acts on.
    fn switch_row(
        &self,
        t: &Theme,
        title: &'static str,
        description: Option<&str>,
        is_on: bool,
        turn: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let d = &t.definition;
        let (off, on) = (t.col(d.line2), t.col(d.palette.accent));
        let marks = t.col(d.palette.marks);
        let switch = div()
            .id(title)
            .w(px(32.))
            .h(px(19.))
            .rounded_full()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| turn(this, !is_on, cx)))
            .child(crate::motion::tween("switch", if is_on { 1. } else { 0. }, crate::motion::ARRIVE, move |at| {
                div().w(px(32.)).h(px(19.)).p(px(2.)).pl(px(2. + 13. * at)).rounded_full().bg(crate::motion::mix(off, on, at)).child(
                    div().size(px(15.)).rounded_full().bg(crate::motion::mix(gpui::white(), marks, at)).shadow(vec![gpui::BoxShadow {
                        color: gpui::black().opacity(0.25),
                        offset: gpui::point(px(0.), px(1.)),
                        blur_radius: px(1.),
                        spread_radius: px(0.),
                        inset: false,
                    }]),
                )
            }))
            .washes(gpui::transparent_black(), gpui::black().opacity(0.1));
        self.row(t, title, description, switch)
    }

    pub(crate) fn segments<T: Copy + PartialEq + 'static>(
        &self,
        t: &Theme,
        id: &'static str,
        chosen: T,
        choices: &[(&'static str, T)],
        choose: impl Fn(&mut Self, T, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let d = &t.definition;
        let pill = crate::motion::Pill::new(id, t.col(d.segment_selection), card_shadow(t));
        let mut control = div().h(px(metrics::control::REGULAR)).p(px(2.)).flex().gap(px(2.)).rounded_full().bg(t.col(d.field));
        for (ix, (label, value)) in choices.iter().copied().enumerate() {
            let (is_chosen, choose) = (value == chosen, choose.clone());
            control = control.child(
                sans(div(), t, text_style::BODY, 600)
                    .id(SharedString::from(format!("{id}-{label}")))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_color(t.col(if is_chosen { d.text } else { d.text2 }))
                    .when(is_chosen, |s| s.child(pill.mark(ix)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        choose(this, value, cx);
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        // Under the segments, whose marks say where it goes.
        div().relative().child(pill).child(control.bg(gpui::transparent_black())).rounded_full().bg(t.col(d.field))
    }

    /// A pop-up's capsule: the choice, and the list it opens on a click.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn pop_up(&self, t: &Theme, id: impl Into<gpui::ElementId>, width: f32, titles: Vec<String>, chosen: Option<usize>, choose: Choose, cx: &mut Context<Self>) -> Stateful<Div> {
        self.sectioned_pop_up(t, id, width, titles, Vec::new(), chosen, choose, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn sectioned_pop_up(
        &self,
        t: &Theme,
        id: impl Into<gpui::ElementId>,
        width: f32,
        titles: Vec<String>,
        headings: Vec<(usize, String)>,
        chosen: Option<usize>,
        choose: Choose,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let d = &t.definition;
        let title = chosen.and_then(|ix| titles.get(ix).cloned()).unwrap_or_default();
        sans(div(), t, text_style::BODY, 500)
            .id(id)
            .w(px(width))
            .h(px(metrics::control::REGULAR))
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
                this.popup = Some(PopUp { position: event.position(), titles: titles.clone(), headings: headings.clone(), chosen, width, choose: choose.clone() });
                cx.notify();
            }))
            .child(div().flex_1().min_w_0().truncate().child(title))
            .child(icon(Icon::ChevronUpDown, 11., t.col(d.text2)))
    }

    fn popup_layer(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let popup = self.popup.as_ref()?;
        let d = &t.definition;
        let height = ((popup.titles.len() + popup.headings.len()) as f32 * 26. + 12.).min(HEIGHT - 16.);
        let viewport = window.viewport_size();
        // Wider than its capsule when a choice needs it.
        let longest = popup.titles.iter().map(|title| title.chars().count()).max().unwrap_or(0) as f32;
        let width = popup.width.max(longest * 7.2 + 48.).min(HEIGHT - 48.);
        let left = popup.position.x.min(viewport.width - px(width + 24.)).max(px(8.));
        let top = popup.position.y.min(viewport.height - px(height + 8.)).max(px(8.));
        let mut list = div()
            .id("popup-list")
            .absolute()
            .left(left)
            .top(top)
            .w(px(width))
            .max_h(px(height))
            .overflow_y_scroll()
            .p(px(5.))
            .rounded(px(d.radii.small + 3.))
            .bg(t.col(d.background))
            .border_1()
            .border_color(t.col(d.line))
            .shadow(card_shadow(t))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (ix, title) in popup.titles.iter().enumerate() {
            let choose = popup.choose.clone();
            if let Some((_, heading)) = popup.headings.iter().find(|(at, _)| *at == ix) {
                list = list.child(
                    sans(div(), t, 11., 600).h(px(26.)).flex_shrink_0().px(px(8.)).flex().items_center().text_color(t.col(d.text3)).child(div().truncate().child(heading.clone())),
                );
            }
            list = list.child(
                sans(div(), t, text_style::BODY, 400)
                    .id(ix)
                    .h(px(26.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(d.radii.small))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.col(d.selection)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.popup = None;
                        choose(ix, this, cx);
                        cx.notify();
                    }))
                    .child(div().w(px(12.)).flex_shrink_0().children((popup.chosen == Some(ix)).then(|| icon(Icon::Check, 12., t.col(d.palette.accent)))))
                    .child(div().flex_1().min_w_0().truncate().when(title == "Remove…", |l| l.text_color(t.col(d.destructive[1]))).child(title.clone())),
            );
        }
        let close = cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
            this.popup = None;
            cx.notify();
        });
        let layer = div().absolute().inset_0().occlude().on_mouse_down(MouseButton::Left, close).child(list);
        Some(deferred(crate::motion::layer("popup-layer", layer.into_any_element(), crate::motion::MENU_ARRIVE, 0., None)).into_any_element())
    }

    pub(crate) fn field(&self, t: &Theme, field: &Entity<TextField>, window: &Window, cx: &App) -> Div {
        let d = &t.definition;
        let is_focused = field.read(cx).focus_handle(cx).is_focused(window);
        div()
            .w(px(CONTROL_WIDTH))
            .h(px(metrics::control::REGULAR))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded_full()
            .bg(t.col(d.field))
            .when(is_focused, |f| {
                f.shadow(vec![gpui::BoxShadow {
                    color: hsla(t.accent().with_alpha(0.55)),
                    offset: gpui::point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(2.),
                    inset: false,
                }])
            })
            .child(div().flex_1().min_w_0().child(field.clone()))
    }

    pub(crate) fn message(&self, t: &Theme, is_error: bool, text: String) -> AnyElement {
        let d = &t.definition;
        let (glyph, color) = if is_error { (Icon::StatusInvalid, d.destructive[1]) } else { (Icon::StatusWarning, d.modified) };
        div()
            .flex()
            .gap(px(6.))
            .child(div().pt(px(1.)).flex_shrink_0().child(icon(glyph, 13., t.col(color))))
            .child(sans(div().flex_1().min_w_0(), t, 12., 400).text_color(t.col(d.text2)).child(text))
            .into_any_element()
    }

    pub(crate) fn button(&self, t: &Theme, id: impl Into<gpui::ElementId>, label: &'static str) -> Stateful<Div> {
        let d = &t.definition;
        sans(div(), t, 12., d.quiet_button_weight)
            .id(id)
            .h(px(metrics::control::SMALL))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded_full()
            .cursor_pointer()
            .bg(t.col(d.field))
            .button_wash(t.col(d.hover))
            .child(label)
    }

    // MARK: Panes

    fn git_pane(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        let mut sections = Vec::new();
        if let Some((path, _)) = &self.git.locked {
            let message = format!(
                "Couldn't update your Git configuration because a lock file already exists at {}.\n\nAnother tool may be changing the configuration, or a Git process may have quit without removing the lock file. Delete the lock file and try again?",
                path.display()
            );
            let button = self.button(t, "delete-lock", "Delete Lock File and Try Again").on_click(cx.listener(|this, _, _, cx| this.delete_lock_file(cx)));
            sections.push(self.section(t, None, vec![self.message_row(t, false, message, Some(button))]));
        }
        if let Some(problem) = &self.git.problem {
            sections.push(self.section(t, None, vec![self.message_row(t, true, problem.clone(), None)]));
        }
        let author = match &self.git.loaded {
            Err(message) => {
                let again = self.button(t, "load-again", "Try Again").on_click(cx.listener(|this, _, _, cx| {
                    this.load_git(cx);
                    cx.notify();
                }));
                vec![self.message_row(t, true, message.clone(), Some(again))]
            }
            Ok(_) => {
                let invalid = !is_valid_author_name(self.name.read(cx).text());
                let problem = invalid.then_some("The name is made only of characters Git doesn't allow.");
                let accounts = self.main.read(cx).github.accounts.accounts().to_vec();
                self.author_rows(t, [&self.name, &self.email], problem, &accounts, true, window, cx)
            }
        };
        sections.push(self.section(t, Some("Author"), self.identity_rows(t, author, window, cx)));

        let choices = [("main", BranchChoice::Main), ("master", BranchChoice::Master), ("Other…", BranchChoice::Other)];
        let segments = self.segments(
            t,
            "default-branch",
            self.git.branch,
            &choices,
            |this, choice, cx| {
                this.git.branch = choice;
                let current = this.git.loaded.as_ref().map(|s| s.default_branch.clone()).unwrap_or_default();
                let name = match choice {
                    BranchChoice::Main => "main",
                    BranchChoice::Master => "master",
                    BranchChoice::Other => return,
                };
                if this.git.loaded.is_ok() && current != name {
                    this.write_git("init.defaultBranch", name.into(), cx);
                }
            },
            cx,
        );
        let mut branch = vec![self.row(t, "Name for new repositories", Some("GitHub uses main. Some tools still expect master."), segments)];
        if self.git.branch == BranchChoice::Other {
            let typed = self.branch.read(cx).text().to_string();
            let name = sanitized_ref_name(&typed);
            let note = (name != typed).then(|| {
                let (is_error, text) = if name.is_empty() { (true, format!("{typed} is not a valid name.")) } else { (false, format!("Will be saved as {name}.")) };
                self.message(t, is_error, text)
            });
            branch.push(self.tall_row(t, "Branch name", None, self.field(t, &self.branch, window, cx), note));
        }
        sections.push(self.section(t, Some("Default branch"), branch));
        let manager = self.preferences(cx).uses_credential_manager;
        let credentials = self.switch_row(
            t,
            "Use Git Credential Manager",
            Some("Signs you in to private repositories on other hosts, like GitLab, Bitbucket, and Azure DevOps."),
            manager,
            |this, on, cx| this.change(|p| p.uses_credential_manager = on, cx),
            cx,
        );
        sections.push(self.section(t, Some("Credentials"), vec![credentials]));
        let edit = self.button(t, "edit-config", "Edit Global Git Config…").on_click(cx.listener(|this, _, _, cx| this.edit_global_config(cx)));
        sections.push(self.section(t, Some("Global config"), vec![self.row(t, "These settings edit your global Git config file", None, edit)]));
        sections
    }

    pub(crate) fn message_row(&self, t: &Theme, is_error: bool, message: String, button: Option<Stateful<Div>>) -> Div {
        div()
            .min_h(px(ROW_HEIGHT))
            .py(px(ROW_PADDING))
            .flex()
            .items_center()
            .gap(px(ROW_SPACING))
            .child(div().flex_1().min_w_0().child(self.message(t, is_error, message)))
            .children(button)
    }

    // MARK: Accounts

    fn accounts_pane(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<Div> {
        let github = &self.main.read(cx).github;
        type Kind = fn(&espalier_github::Account) -> bool;
        let sort = |accounts: &[espalier_github::Account], kind: Kind| accounts.iter().filter(|a| kind(a)).cloned().collect::<Vec<_>>();
        let kinds: [Kind; 2] = [|a| !crate::sign_in::is_enterprise(a), crate::sign_in::is_enterprise];
        let groups = kinds.map(|kind| {
            (sort(github.accounts.accounts(), kind), sort(github.accounts.unreadable(), kind), sort(&github.invalidated, kind))
        });
        let signed_out = github.signed_out.clone();
        let avatar = |account: &espalier_github::Account, cx: &App| {
            let user = espalier_github::AvatarUser {
                name: account.friendly_name().into(),
                email: account.emails.first().cloned().unwrap_or_default(),
                url: Some(account.avatar_url.clone()).filter(|url| !url.is_empty()),
                endpoint: Some(account.endpoint.clone()),
            };
            self.main.read(cx).avatar_of(user, 32.)
        };
        let mut sections = Vec::new();
        for (enterprise, (accounts, unreadable, invalidated)) in [false, true].into_iter().zip(groups) {
            let is_empty = accounts.is_empty() && unreadable.is_empty() && invalidated.is_empty();
            let mut rows = Vec::new();
            for account in accounts {
                let key = account.key();
                let button = self.account_button(t, "sign-out", "Sign Out", &key).on_click(cx.listener({
                    let key = key.clone();
                    move |this, _, _, cx| this.sign_out(&key, cx)
                }));
                let repositories = self.account_button(t, "repositories", "Repositories…", &key).on_click(cx.listener(move |this, _, _, cx| {
                    this.in_main_window(|main, cx| main.open_account_repositories(&key, cx), cx);
                }));
                rows.push(self.account_row(t, avatar(&account, cx), &account, vec![repositories, button], None));
            }
            for account in unreadable {
                let key = account.key();
                let out = self.account_button(t, "sign-out", "Sign Out", &key).on_click(cx.listener({
                    let key = key.clone();
                    move |this, _, _, cx| this.sign_out(&key, cx)
                }));
                let again = self.account_button(t, "try-again", "Try Again", &key).on_click(cx.listener(|this, _, _, cx| {
                    this.main.update(cx, |main, cx| {
                        main.github.accounts.retry();
                        main.github.accounts_changed();
                        cx.notify();
                    });
                }));
                let warning = "Couldn't read this account's token from Windows' Credential Manager. Try again, or sign out and sign in again.";
                rows.push(self.account_row(t, avatar(&account, cx), &account, vec![out, again], Some(warning)));
            }
            for account in invalidated {
                let key = account.key();
                let remove = self.account_button(t, "remove", "Remove", &key).on_click(cx.listener({
                    let key = key.clone();
                    move |this, _, _, cx| {
                        this.main.update(cx, |main, cx| {
                            main.github.invalidated.retain(|a| a.key() != key);
                            cx.notify();
                        });
                    }
                }));
                let again = self.account_button(t, "sign-in-again", "Sign In Again…", &key).on_click(cx.listener({
                    let account = account.clone();
                    move |this, _, _, cx| this.sign_in(enterprise, Some(account.clone()), cx)
                }));
                let warning = "Your account token is no longer valid, so you were signed out.";
                rows.push(self.account_row(t, avatar(&account, cx), &account, vec![remove, again], Some(warning)));
            }
            let (id, title, description, add) = if enterprise {
                ("add-enterprise", "GitHub Enterprise", "Sign in to your GitHub Enterprise account to access your repositories.", "Add GitHub Enterprise Account…")
            } else {
                ("add-dot-com", "GitHub.com", "Sign in to your GitHub.com account to access your repositories.", "Add GitHub.com Account…")
            };
            let sign_in = |label: &'static str, cx: &mut Context<Self>| self.button(t, id, label).on_click(cx.listener(move |this, _, _, cx| this.sign_in(enterprise, None, cx)));
            rows.push(if is_empty {
                let button = sign_in("Sign In…", cx);
                self.row(t, "Not signed in", Some(description), button)
            } else {
                div().min_h(px(ROW_HEIGHT)).py(px(ROW_PADDING)).flex().items_center().justify_end().child(sign_in(add, cx))
            });
            if let Some(account) = signed_out.as_ref().filter(|a| crate::sign_in::is_enterprise(a) == enterprise) {
                rows.push(self.signed_out_note(t, account));
            }
            sections.push(self.section(t, Some(title), rows));
        }
        if let Some(problem) = &self.account_problem {
            sections.push(self.section(t, None, vec![self.message_row(t, true, problem.clone(), None)]));
        }
        sections
    }

    fn account_button(&self, t: &Theme, id: &'static str, label: &'static str, key: &str) -> Stateful<Div> {
        self.button(t, SharedString::from(format!("{id}:{key}")), label)
    }

    fn account_row(&self, t: &Theme, avatar: Div, account: &espalier_github::Account, buttons: Vec<Stateful<Div>>, warning: Option<&str>) -> Div {
        let d = &t.definition;
        let name = account.friendly_name();
        let host = if crate::sign_in::is_enterprise(account) { format!("@{} on {}", account.login, account.host()) } else { format!("@{}", account.login) };
        let line = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(avatar)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(sans(div().truncate(), t, text_style::BODY, 500).child(name.to_string()))
                    .child(sans(div().truncate(), t, 12., 400).pt(px(2.)).text_color(t.col(d.text3)).child(host)),
            )
            .child(div().flex().flex_shrink_0().gap(px(8.)).children(buttons));
        div()
            .min_h(px(ROW_HEIGHT))
            .py(px(ROW_PADDING))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(6.))
            .child(line)
            .children(warning.map(|text| self.message(t, false, text.into())))
    }

    /// After signing out: where Espalier's access can be taken back.
    fn signed_out_note(&self, t: &Theme, account: &espalier_github::Account) -> Div {
        let d = &t.definition;
        let url = crate::github::revoke_url(account);
        let (before, link) = ("To revoke Espalier's access, open your ", "GitHub application settings");
        let text = format!("{before}{link}.");
        let range = before.len()..before.len() + link.len();
        let styled = gpui::StyledText::new(text).with_highlights([(range.clone(), gpui::HighlightStyle { color: Some(t.col(d.palette.accent)), ..Default::default() })]);
        div()
            .min_h(px(ROW_HEIGHT))
            .py(px(ROW_PADDING))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(icon(Icon::Info, 13., t.col(d.text2)))
            .child(
                sans(div().flex_1().min_w_0(), t, 12., 400)
                    .text_color(t.col(d.text2))
                    .child(gpui::InteractiveText::new("revoke-access", styled).on_click(vec![range], move |_, _, cx| cx.open_url(&url))),
            )
    }

    fn sign_out(&mut self, key: &str, cx: &mut Context<Self>) {
        self.account_problem = None;
        let mut problem = None;
        let mut asks = false;
        self.main.update(cx, |main, cx| {
            problem = main.request_sign_out(key, cx).err();
            asks = main.repo.sheet.is_some();
        });
        self.account_problem = problem;
        // The question is on the main window.
        if asks {
            self.in_main_window(|_, _| {}, cx);
        }
        cx.notify();
    }

    /// Opens the sign-in sheet, which is on the main window.
    /// Does something in the main window, where its sheet opens.
    fn in_main_window(&mut self, act: impl FnOnce(&mut MainWindow, &mut Context<MainWindow>), cx: &mut Context<Self>) {
        self.main.update(cx, act);
        if crate::is_test_run() {
            return;
        }
        for window in cx.windows().into_iter().filter_map(|w| w.downcast::<MainWindow>()) {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
    }

    fn note_row(&self, t: &Theme, text: &str) -> Div {
        div().py(px(ROW_PADDING)).child(sans(div(), t, 12., 400).text_color(t.col(t.definition.text3)).child(text.to_string()))
    }

    /// A row's ellipsis button, with its menu (RowActionsMenu.swift).
    fn row_actions(&self, t: &Theme, id: SharedString, titles: Vec<String>, act: Choose, cx: &mut Context<Self>) -> Stateful<Div> {
        let d = &t.definition;
        div()
            .id(id)
            .size(px(26.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .button_wash(t.col(d.hover))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                this.popup = Some(PopUp { position: event.position(), titles: titles.clone(), headings: Vec::new(), chosen: None, width: 160., choose: act.clone() });
                cx.notify();
            }))
            .child(icon(Icon::Ellipsis, 15., t.col(d.text2)))
    }

    /// The same menu from a right click on the row.
    fn open_row_actions(titles: Vec<String>, act: Choose, cx: &mut Context<Self>) -> Box<dyn Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App)> {
        Box::new(cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
            this.popup = Some(PopUp { position: event.position, titles: titles.clone(), headings: Vec::new(), chosen: None, width: 160., choose: act.clone() });
            cx.notify();
        }))
    }

    fn ai_pane(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<Div> {
        let d = &t.definition;
        let p = self.preferences(cx);
        let switch = self.toggle_row(
            t,
            "Use AI features",
            Some("Generate commit messages and resolve conflicts with models from providers you set up. When off, Espalier shows no AI features and sends nothing to any provider."),
            p.ai_enabled,
            |p, on| p.ai_enabled = on,
            cx,
        );
        if !p.ai_enabled {
            return vec![self.section(t, None, vec![switch])];
        }
        let settings = &self.main.read(cx).ai.settings;
        let providers = settings.providers().to_vec();
        let models: Vec<(String, String)> = settings
            .models()
            .map(|(p, m)| (p.id.clone(), m.reasoning_effort.map_or(m.name.clone(), |e| format!("{} ({})", m.name, e.title()))))
            .collect();
        let chosen = Feature::ALL.map(|f| settings.model(f).and_then(|(p, m)| settings.models().position(|(q, n)| p.id == q.id && m.id == n.id)));
        let agreed: Vec<(espalier_ai::Provider, Vec<Feature>)> =
            providers.iter().map(|p| (p.clone(), settings.agreed(p))).filter(|(_, features)| !features.is_empty()).collect();

        let mut rows = Vec::new();
        if providers.is_empty() {
            rows.push(self.note_row(t, "Add a provider to use your own API keys with OpenAI-compatible endpoints, Azure, Anthropic, or local providers like Ollama."));
        }
        for provider in &providers {
            let count = provider.models.len();
            let detail = format!("{} · {}", crate::provider_sheet::kind_short_title(provider.kind), if count == 1 { "1 model".into() } else { format!("{} models", formatting::count(count)) });
            let (id, name, auth) = (provider.id.clone(), provider.name.clone(), provider.auth_kind);
            let act: Choose = Rc::new(move |ix, this, cx| {
                let (id, name) = (id.clone(), name.clone());
                this.in_main_window(
                    move |main, cx| {
                        if ix == 0 {
                            return main.open_provider_sheet(Some(&id), cx);
                        }
                        let message = match auth {
                            AuthKind::ApiKey => "Its API key will also be removed from Windows' Credential Manager.",
                            AuthKind::Bearer => "Its bearer token will also be removed from Windows' Credential Manager.",
                            AuthKind::None => "Models that use it will no longer be available.",
                        };
                        let action = crate::discarding::Confirmed::RemoveAiProvider(id);
                        main.ask(crate::branches::Question { title: format!("Remove \"{name}\"?"), message: message.into(), button: "Remove".into(), action }, cx);
                    },
                    cx,
                );
            });
            let id = SharedString::from(format!("provider-{}", provider.id));
            let more = self.row_actions(t, id.clone(), vec!["Edit…".into(), "Remove…".into()], act.clone(), cx);
            let badge = espalier_ai::is_local_address(&provider.base_url)
                .then(|| sans(div(), t, 11., 500).px(px(7.)).py(px(1.)).rounded_full().bg(t.col(d.field)).text_color(t.col(d.text2)).child("Local"));
            rows.push(
                div()
                    .min_h(px(ROW_HEIGHT))
                    .py(px(ROW_PADDING))
                    .flex()
                    .items_center()
                    .gap(px(ROW_SPACING))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().flex().items_center().gap(px(8.)).child(sans(div(), t, text_style::BODY, 500).truncate().child(provider.name.clone())).children(badge))
                            .child(sans(div(), t, 12., 400).pt(px(2.)).text_color(t.col(d.text3)).child(detail)),
                    )
                    .child(more)
                    .on_mouse_down(gpui::MouseButton::Right, Self::open_row_actions(vec!["Edit…".into(), "Remove…".into()], act, cx)),
            );
        }
        let add = self.button(t, "add-provider", "Add Provider…").on_click(cx.listener(|this, _, _, cx| this.in_main_window(|main, cx| main.open_provider_sheet(None, cx), cx)));
        rows.push(div().min_h(px(ROW_HEIGHT)).py(px(ROW_PADDING)).flex().items_center().justify_end().child(add));

        let mut choices = Vec::new();
        if models.is_empty() {
            choices.push(self.note_row(t, "Add a provider with at least one model to choose the models AI features use."));
        } else {
            let mut headings: Vec<(usize, String)> = Vec::new();
            for (ix, (provider, _)) in models.iter().enumerate() {
                if ix == 0 || models[ix - 1].0 != *provider {
                    headings.push((ix, providers.iter().find(|p| p.id == *provider).map(|p| p.name.clone()).unwrap_or_default()));
                }
            }
            let pickers = [("ai-commit-model", "Commit messages", None), ("ai-conflict-model", "Conflict resolution", Some("Model changes apply to future conflict resolutions."))];
            for ((feature, chosen), (id, title, description)) in Feature::ALL.into_iter().zip(chosen).zip(pickers) {
                // "None" shows until one of several is chosen.
                let offset = usize::from(chosen.is_none());
                let mut titles: Vec<String> = chosen.is_none().then(|| "None".to_string()).into_iter().collect();
                titles.extend(models.iter().map(|(_, title)| title.clone()));
                let headings = headings.iter().map(|(ix, heading)| (ix + offset, heading.clone())).collect();
                let choose: Choose = Rc::new(move |ix, this, cx| {
                    let Some(ix) = ix.checked_sub(offset) else { return };
                    this.main.update(cx, |main, cx| {
                        if let Err(message) = main.ai.settings.choose_model(feature, ix) {
                            main.repo.notice = Some(crate::branches::Notice::error(message));
                        }
                        cx.notify();
                    });
                });
                let picker = self.sectioned_pop_up(t, id, CONTROL_WIDTH, titles, headings, chosen.or(Some(0)), choose, cx);
                choices.push(self.row(t, title, description, picker));
            }
        }
        choices.push(self.toggle_row(t, "Always use AI when conflicts are detected", None, p.always_uses_ai_for_conflicts, |p, on| p.always_uses_ai_for_conflicts = on, cx));

        let mut sharing = vec![self.note_row(t, "Espalier sends diffs and file contents only to the providers you choose, and asks before the first request to each one.")];
        if agreed.is_empty() {
            sharing.push(self.note_row(t, "You haven't allowed any provider to receive your data."));
        }
        for (provider, features) in agreed {
            let titles = match features.as_slice() {
                [Feature::CommitMessageGeneration, _] => "Commit messages, conflict resolution",
                [Feature::CommitMessageGeneration] => "Commit messages",
                _ => "Conflict resolution",
            };
            let host = espalier_ai::Disclosure::of(features[0], &provider).host;
            let id = provider.id.clone();
            let revoke = self.button(t, SharedString::from(format!("revoke-{id}")), "Revoke").on_click(cx.listener(move |this, _, _, cx| {
                this.main.update(cx, |main, cx| {
                    if let Err(message) = main.ai.settings.revoke(&id) {
                        main.repo.notice = Some(crate::branches::Notice::error(message));
                    }
                    cx.notify();
                });
            }));
            sharing.push(self.row(t, &provider.name, Some(&format!("{titles} · {host}")), revoke));
        }
        vec![
            self.section(t, None, vec![switch]),
            self.section(t, Some("Providers"), rows),
            self.section(t, Some("Models"), choices),
            self.section(t, Some("Data sharing"), sharing),
        ]
    }

    fn sign_in(&mut self, enterprise: bool, again: Option<espalier_github::Account>, cx: &mut Context<Self>) {
        self.account_problem = None;
        self.in_main_window(
            |main, cx| {
                main.open_sign_in(enterprise, again.as_ref(), cx);
                main.offer_repositories_after_sign_in();
            },
            cx,
        );
    }

    fn integrations_pane(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<Div> {
        use crate::custom_tools::ToolKind;
        use crate::integrations::{editors, shells};
        let p = self.preferences(cx);
        let mut sections = Vec::new();
        for kind in [ToolKind::Editor, ToolKind::Shell] {
            let is_editor = kind == ToolKind::Editor;
            let tools = if is_editor { editors() } else { shells() };
            let (picked, custom, uses_custom) = if is_editor { (&p.editor, &p.custom_editor, p.uses_custom_editor) } else { (&p.shell, &p.custom_shell, p.uses_custom_shell) };
            let names: Vec<String> = tools.iter().map(|t| t.name.clone()).collect();
            let mut titles = names.clone();
            let mut chosen = (!titles.is_empty()).then_some(0);
            if let Some(name) = picked {
                // The one picked shows even when it's gone; Settings never
                // changes it.
                chosen = titles.iter().position(|t| t == name).or_else(|| {
                    titles.push(format!("{name} (Not Installed)"));
                    Some(titles.len() - 1)
                });
            }
            let listed = titles.len();
            if let Some(custom) = custom {
                titles.push(format!("Custom: {}", custom.name()));
                if uses_custom {
                    chosen = Some(listed);
                }
            }
            titles.push(if is_editor { "Configure Custom Editor…" } else { "Configure Custom Shell…" }.into());
            let (configure, saved) = (titles.len() - 1, custom.clone());
            let choose: Choose = Rc::new(move |ix, this, cx| {
                // A saved one whose program is gone opens the sheet again.
                if ix == configure || (ix == listed && !saved.as_ref().is_some_and(|c| c.is_valid())) {
                    this.in_main_window(move |main, cx| main.open_custom_tool(kind, cx), cx);
                    return;
                }
                let name = names.get(ix).cloned();
                if name.is_none() && ix != listed {
                    return;
                }
                this.change(
                    move |p| {
                        let (picked, uses_custom) = if is_editor { (&mut p.editor, &mut p.uses_custom_editor) } else { (&mut p.shell, &mut p.uses_custom_shell) };
                        *uses_custom = ix == listed && name.is_none();
                        if name.is_some() {
                            *picked = name;
                        }
                    },
                    cx,
                );
            });
            let (id, title, description) = if is_editor { ("editor", "Editor", "Used by Open in External Editor.") } else { ("shell", "Shell", "Used by Open in Terminal.") };
            let mut rows = vec![self.row(t, title, Some(description), self.pop_up(t, id, CONTROL_WIDTH, titles, chosen, choose, cx))];
            if let Some(custom) = custom.as_ref().filter(|_| uses_custom) {
                let command = format!("{} {}", custom.path, custom.arguments);
                let text = mono(div().max_w(px(380.)).text_right(), t, 11.5, 400).text_color(t.col(t.definition.text2)).child(crate::selectable::selectable(t, id, command));
                rows.push(self.row(t, "Command", None, text));
            }
            if is_editor && tools.is_empty() {
                let d = &t.definition;
                let install = sans(div(), t, 12., 500).id("install-editor").cursor_pointer().dims().text_color(t.col(d.link)).child("Install Visual Studio Code?");
                let install = install.on_click(cx.listener(|_, _, _, cx| cx.open_url("https://code.visualstudio.com")));
                let note = sans(div(), t, 12., 400).text_color(t.col(d.text3)).child("No other editors found.");
                rows.push(div().min_h(px(ROW_HEIGHT)).flex().items_center().gap(px(4.)).child(note).child(install));
            }
            sections.push(self.section(t, Some(if is_editor { "External editor" } else { "Terminal" }), rows));
        }
        let links = self.switch_row(
            t,
            "Open GitHub Desktop links in Espalier",
            Some("When you click Open with GitHub Desktop on GitHub, the repository opens here."),
            p.opens_desktop_links,
            |this, on, cx| this.in_main_window(move |main, cx| main.set_opens_desktop_links(on, cx), cx),
            cx,
        );
        sections.push(self.section(t, Some("Links"), vec![links]));
        sections
    }

    fn appearance_pane(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<Div> {
        let p = self.preferences(cx);
        let look = p.look;
        let system = crate::preferences::system_accent();
        let mut themes = div().flex().gap(px(12.)).py(px(3.));
        for theme in DesignTheme::ALL {
            let preview = Theme::new(Look { theme, ..look }.definition(system), t.appearance);
            themes = themes.child(self.theme_card(t, theme, look.theme == theme, &preview, cx));
        }
        let theme_row = self.tall_row(t, "Theme", None, div(), Some(themes.into_any_element()));

        let palettes = DesignPalette::ALL.map(|palette| {
            let fill = t.c(Look { palette, ..look }.definition(system).palette_swatch(palette));
            self.swatch(t, format!("palette-{}", palette.title()), fill, palette == look.palette, move |p| p.look.palette = palette, cx)
        });
        let backgrounds = BackgroundTint::ALL.map(|background| {
            let fill = Look { background, ..look }.definition(system).background_swatch();
            self.swatch(t, format!("background-{}", background.title()), fill, background == look.background, move |p| p.look.background = background, cx)
        });
        let summary = if look.palette == DesignPalette::System { "Your accent color in Windows".to_string() } else { look.palette.summary() };
        let appearances = [("System", AppAppearance::System), ("Light", AppAppearance::Light), ("Dark", AppAppearance::Dark)];
        let colors = vec![
            self.row(t, "Palette", Some(&summary), div().flex().gap(px(10.)).p(px(3.)).children(palettes)),
            self.row(t, "Background", Some(look.background.title()), div().flex().gap(px(10.)).p(px(3.)).children(backgrounds)),
            self.row(
                t,
                "Appearance",
                None,
                self.segments(t, "appearance", p.appearance, &appearances, |this, value, cx| this.change(|p| p.appearance = value, cx), cx),
            ),
        ];

        let tab = self.main.read(cx).store.diff.tab_size;
        let mut sizes = TAB_SIZES.to_vec();
        if !sizes.contains(&tab) {
            sizes.push(tab);
            sizes.sort_unstable();
        }
        let titles = sizes.iter().map(|s| if *s == 4 { "4 (default)".to_string() } else { s.to_string() }).collect();
        let chosen = sizes.iter().position(|s| *s == tab);
        let choose_tab: Choose = Rc::new(move |ix, this, cx| {
            let size = sizes[ix];
            this.main.update(cx, |main, cx| main.change_diff_preferences(|d| d.tab_size = size, cx));
        });
        let code = vec![
            self.row(t, "Text size", Some("View ▸ Bigger (Ctrl+=) and Smaller (Ctrl+−) change it too."), self.stepper(t, &p, cx)),
            self.row(t, "Diff tab size", None, self.pop_up(t, "tab-size", CONTROL_WIDTH, titles, chosen, choose_tab, cx)),
        ];

        let shown = p.formatting();
        let titled = |formats: &[&'static str]| formats.iter().map(|f| format!("{} ({f})", formatting::example(f))).collect::<Vec<_>>();
        let dates = self.pop_up(
            t,
            "date-format",
            290.,
            titled(&DATE_FORMATS),
            DATE_FORMATS.iter().position(|f| *f == shown.date),
            Rc::new(|ix, this, cx| this.change(|p| p.date_format = Some(DATE_FORMATS[ix].into()), cx)),
            cx,
        );
        let times = self.pop_up(
            t,
            "time-format",
            220.,
            titled(&TIME_FORMATS),
            TIME_FORMATS.iter().position(|f| *f == shown.time),
            Rc::new(|ix, this, cx| this.change(|p| p.time_format = Some(TIME_FORMATS[ix].into()), cx)),
            cx,
        );
        let numbers = self.pop_up(
            t,
            "number-format",
            CONTROL_WIDTH,
            NumberFormat::ALL.map(NumberFormat::example).to_vec(),
            NumberFormat::ALL.iter().position(|f| *f == shown.number),
            Rc::new(|ix, this, cx| this.change(|p| p.number_format = Some(NumberFormat::ALL[ix]), cx)),
            cx,
        );
        let formats = vec![
            self.toggle_row(t, "Prefer absolute dates over relative", None, p.prefers_absolute_dates, |p, on| p.prefers_absolute_dates = on, cx),
            self.row(t, "Date format", None, dates),
            self.row(t, "Time format", None, times),
            self.row(t, "Number format", None, numbers),
        ];
        let accessibility = vec![self.toggle_row(
            t,
            "Underline links",
            Some("Underlines links in commit messages, comments, and other text, so they're easier to tell apart."),
            p.underlines_links,
            |p, on| p.underlines_links = on,
            cx,
        )];
        let style = match p.sidebar_style {
            SidebarStyle::Hidden => "Windows open without the sidebar, with Changes and History in the toolbar. View ▸ Show Sidebar shows it.",
            SidebarStyle::Icons => "A narrow bar of icons. Branches, pull requests, tags, and stashes open beside it.",
        };
        let styles = [("Hidden", SidebarStyle::Hidden), ("Icons", SidebarStyle::Icons)];
        // Either style starts with the column hidden.
        let choose_style = |this: &mut Self, value, cx: &mut Context<Self>| {
            this.change(|p| p.sidebar_style = value, cx);
            this.main.update(cx, |main, cx| {
                main.shows_sidebar = false;
                main.close_rail_popover(cx);
                cx.notify();
            });
        };
        let sidebar = vec![
            self.row(t, "Style", Some(style), self.segments(t, "sidebar-style", p.sidebar_style, &styles, choose_style, cx)),
            self.toggle_row(
                t,
                "Always show worktree list",
                Some("Shows Worktrees in the sidebar even when a repository has just one."),
                p.always_shows_worktrees,
                |p, on| p.always_shows_worktrees = on,
                cx,
            ),
        ];
        vec![
            self.section(t, Some("Look"), vec![theme_row]),
            self.section(t, Some("Colors"), colors),
            self.section(t, Some("Code"), code),
            self.section(t, Some("Dates and numbers"), formats),
            self.section(t, Some("Accessibility"), accessibility),
            self.section(t, Some("Sidebar"), sidebar),
        ]
    }

    fn swatch(&self, t: &Theme, id: String, fill: Color, is_chosen: bool, choose: impl Fn(&mut Preferences) + 'static, cx: &mut Context<Self>) -> Stateful<Div> {
        let d = &t.definition;
        div()
            .id(SharedString::from(id))
            .size(px(SWATCH))
            .rounded_full()
            .bg(hsla(fill))
            .border_1()
            .border_color(t.col(d.line))
            .cursor_pointer().dims()
            .when(is_chosen, |s| s.shadow(self.ring(t)))
            .on_click(cx.listener(move |this, _, _, cx| this.change(&choose, cx)))
    }

    /// The chosen one's ring: the accent, a point off its edge.
    fn ring(&self, t: &Theme) -> Vec<gpui::BoxShadow> {
        let ring = |color, spread| gpui::BoxShadow { color, offset: gpui::point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(spread), inset: false };
        vec![ring(t.col(t.definition.palette.accent), 3.), ring(t.col(t.definition.background), 1.)]
    }

    /// A small preview of a theme with its name under it.
    fn theme_card(&self, t: &Theme, theme: DesignTheme, is_chosen: bool, shown: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let d = &shown.definition;
        let bar = |color: Dynamic, width: f32| div().w(px(width)).h(px(3.)).rounded_full().bg(shown.col(color).opacity(0.7));
        let dot = |color: Dynamic| div().size(px(5.)).rounded_full().bg(shown.col(color));
        let sidebar = div()
            .w(px(38.))
            .h_full()
            .p(px(5.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .bg(shown.col(if d.is_frost() { d.backdrop } else { d.sidebar }))
            .child(div().h(px(11.)).rounded(px(4.)).pl(px(5.)).flex().items_center().bg(shown.col(d.sidebar_selection)).child(bar(d.sidebar_selection_text, 14.)))
            .child(div().pl(px(5.)).child(bar(d.text3, 18.)))
            .child(div().pl(px(5.)).child(bar(d.text3, 12.)));
        let content = div()
            .flex_1()
            .my(px(4.))
            .mr(px(4.))
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .rounded(px(if d.is_frost() { 4. } else { 5. }))
            .bg(shown.col(d.background))
            .when(d.is_frost(), |c| c.border_1().border_color(shown.col(d.line)))
            .child(
                div()
                    .h(px(12.))
                    .pl(px(5.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(4.))
                    .bg(shown.col(d.selection))
                    .child(dot(d.palette.accent))
                    .child(bar(d.text2, 26.)),
            )
            .child(div().pl(px(5.)).flex().items_center().gap(px(4.)).child(dot(d.trunk())).child(bar(d.text3, 22.)))
            .child(
                div()
                    .w(px(34.))
                    .h(px(12.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(shown.col(d.palette.prominent))
                    .child(bar(d.palette.prominent_text, 14.)),
            );
        div()
            .id(theme.title())
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .cursor_pointer().dims()
            .on_click(cx.listener(move |this, _, _, cx| this.change(|p| p.look.theme = theme, cx)))
            .child(
                div()
                    .w_full()
                    .h(px(64.))
                    .flex()
                    .rounded(px(10.))
                    .overflow_hidden()
                    .bg(shown.col(d.backdrop))
                    .border_1()
                    .border_color(t.col(t.definition.line))
                    .when(is_chosen, |c| c.shadow(self.ring(t)))
                    .child(sidebar)
                    .child(content),
            )
            .child(
                sans(div(), t, 12., if is_chosen { 600 } else { 400 })
                    .text_color(t.col(if is_chosen { t.definition.text } else { t.definition.text2 }))
                    .child(theme.title()),
            )
    }

    fn stepper(&self, t: &Theme, p: &Preferences, cx: &mut Context<Self>) -> Div {
        let d = &t.definition;
        let half = |id: &'static str, glyph: Icon, next: Option<f32>, cx: &mut Context<Self>| {
            div()
                .id(id)
                .w(px(28.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .when(next.is_none(), |h| h.opacity(0.4))
                .when_some(next, |h, next| {
                    h.cursor_pointer().button_wash(t.col(d.hover)).on_click(cx.listener(move |this, _, _, cx| this.change(|p| p.code_size = next, cx)))
                })
                .child(icon(glyph, 10., t.col(d.text2)))
        };
        div()
            .h(px(metrics::control::REGULAR))
            .flex()
            .items_center()
            .rounded_full()
            .bg(t.col(d.field))
            .child(half("smaller", Icon::Minimize, p.code_size_stepped(false), cx))
            .child(mono(div().w(px(44.)).text_center(), t, 12., 500).child(format!("{:.0}%", p.code_size * 100.)))
            .child(half("bigger", Icon::Plus, p.code_size_stepped(true), cx))
    }

    fn home_pane(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<Div> {
        use espalier_core::work::{Activity, Arrangement, Reason};
        let d = t.definition;
        let p = self.preferences(cx);
        let open = self.toggle_row(
            t,
            "Open to Home",
            Some("Windows open to Home, an overview of the work in your repositories, and the toolbar has a button for it."),
            p.shows_home,
            |p, on| p.shows_home = on,
            cx,
        );

        let mut folders = Vec::new();
        for (ix, folder) in p.watched_folders.iter().enumerate() {
            let text = div()
                .flex_1()
                .min_w_0()
                .child(sans(div().truncate(), t, text_style::BODY, 500).child(self.main.read(cx).folder_name(folder)))
                .child(sans(div().truncate(), t, 12., 400).pt(px(2.)).text_color(t.col(d.text3)).child(crate::work::short_path(folder)));
            let shown = folder.clone();
            let act: Choose = Rc::new(move |ix, this, cx| {
                if ix == 0 {
                    return cx.reveal_path(&shown);
                }
                this.main.update(cx, |main, cx| main.stop_watching(&shown, cx));
                cx.notify();
            });
            let titles = || vec!["Show in Explorer".to_string(), "Stop Watching".to_string()];
            folders.push(
                div()
                    .min_h(px(ROW_HEIGHT))
                    .py(px(ROW_PADDING))
                    .flex()
                    .items_center()
                    .gap(px(ROW_SPACING))
                    .child(text)
                    .child(self.row_actions(t, SharedString::from(format!("folder-{ix}")), titles(), act.clone(), cx))
                    .on_mouse_down(gpui::MouseButton::Right, Self::open_row_actions(titles(), act, cx)),
            );
        }
        let main = self.main.read(cx);
        if main.work.is_scanning {
            folders.push(self.note_row(t, "Looking for repositories…"));
        } else if let Some((is_success, report)) = &main.work.scan_report {
            let (glyph, color) = if *is_success { (Icon::StatusClean, Dynamic::fixed(0x3E9A57, 0x338448)) } else { (Icon::Info, d.text3) };
            folders.push(
                div()
                    .py(px(ROW_PADDING))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon(glyph, 13., t.col(color)))
                    .child(sans(div(), t, 12., 400).text_color(t.col(d.text2)).child(report.clone())),
            );
        }
        folders.push(self.note_row(
            t,
            if p.watched_folders.is_empty() {
                "You're not watching any folders. Espalier adds the repositories it finds in a folder you watch, and keeps looking as new ones appear."
            } else {
                "Espalier adds the repositories it finds in these folders, and keeps looking as new ones appear. A repository you remove from the list stays removed until you add it again."
            },
        ));
        folders.push(div().py(px(ROW_PADDING)).flex().child(
            self.button(t, "watch-folder", "Watch Folder…").on_click(cx.listener(|this, _, _, cx| this.main.update(cx, |main, cx| main.choose_watched_folder(cx)))),
        ));

        let arrange = self.row(
            t,
            "Arrange the shelf by",
            None,
            self.segments(
                t,
                "arrangement",
                p.work.arrangement,
                &[("Recent Activity", Arrangement::RecentActivity), ("Needs You", Arrangement::NeedsYou)],
                |this, arrangement, cx| this.change(|p| p.work.arrangement = arrangement, cx),
                cx,
            ),
        );
        let activity = [
            ("Files change", Activity::Files),
            ("A commit or a branch switch", Activity::Head),
            ("New commits arrive from the server", Activity::Server),
            ("News about its pull request", Activity::PullRequest),
        ]
        .map(|(title, kind)| {
            self.check_row(t, title, p.work.activity.contains(&kind), move |p| {
                if !p.work.activity.remove(&kind) {
                    p.work.activity.insert(kind);
                }
            }, cx)
        });
        let reasons = [
            ("Uncommitted changes", Reason::UncommittedChanges),
            ("Commits to push", Reason::CommitsToPush),
            ("A rebase or merge that stopped", Reason::StoppedOperation),
            ("Checks failing or a review waiting on its pull request", Reason::PullRequestAttention),
            ("A merged branch to clean up", Reason::MergedReadyToCleanUp),
            ("Commits to pull", Reason::CommitsToPull),
            ("A pushed branch with no pull request", Reason::BranchWithoutPullRequest),
        ]
        .map(|(title, reason)| {
            self.check_row(t, title, p.work.reasons.contains(&reason), move |p| {
                if !p.work.reasons.remove(&reason) {
                    p.work.reasons.insert(reason);
                }
            }, cx)
        });
        let checklist = |title: &str, rows: Vec<Stateful<Div>>| {
            div().py(px(ROW_PADDING)).flex().flex_col().gap(px(6.)).child(sans(div(), t, text_style::BODY, 500).child(title.to_string())).children(rows)
        };
        vec![
            self.section(t, None, vec![open]),
            self.section(t, Some("Watched folders"), folders),
            self.section(
                t,
                Some("Arranging work"),
                vec![arrange, checklist("Recent Activity moves work up when", activity.into()), checklist("Needs You includes", reasons.into())],
            ),
        ]
    }

    /// A checkbox and its title.
    fn check_row(&self, t: &Theme, title: &'static str, is_on: bool, toggle: impl Fn(&mut Preferences) + 'static, cx: &mut Context<Self>) -> Stateful<Div> {
        let check = if is_on { crate::changes::Check::On } else { crate::changes::Check::Off };
        div()
            .id(title)
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer().dims()
            .on_click(cx.listener(move |this, _, _, cx| this.change(&toggle, cx)))
            .child(crate::changes::checkbox(t, check, true))
            .child(sans(div(), t, text_style::BODY, 400).child(title))
    }

    fn advanced_pane(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<Div> {
        let p = self.preferences(cx);
        let status = self.toggle_row(
            t,
            "Show status icons in the repository list",
            Some("The icons show which repositories have local or remote changes, so repositories that aren't selected are fetched now and then. Turning this off doesn't stop fetching the selected repository, and may help with many repositories."),
            p.shows_status_icons,
            |p, on| p.shows_status_icons = on,
            cx,
        );
        let install = self.button(t, "install-tool", "Install Command Line Tool…").on_click(cx.listener(|this, _, _, cx| this.in_main_window(|main, cx| main.install_command_line_tool(cx), cx)));
        let logs = self.button(t, "show-logs", "Show Logs in Explorer").on_click(cx.listener(|this, _, _, cx| this.in_main_window(|main, cx| main.show_logs(cx), cx)));
        let tools = vec![
            self.row(t, "Command line tool", Some("Open and clone repositories from a terminal with the espalier command."), install),
            self.row(t, "Logs", Some("Espalier keeps a log of this session in a file, for bug reports."), logs),
        ];
        vec![self.section(t, Some("Background updates"), vec![status]), self.section(t, Some("Tools"), tools)]
    }

    fn notifications_pane(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<Div> {
        let d = &t.definition;
        let is_on = self.preferences(cx).notifies;
        let about = "When something important happens in the current repository: checks failing, or a review or comment on your pull request.";
        let mut rows = vec![self.toggle_row(t, "Enable notifications", Some(about), is_on, |p, on| p.notifies = on, cx)];
        if let Some(is_allowed) = crate::notifying::is_allowed().filter(|_| is_on) {
            let (glyph, color, text) = if is_allowed {
                (Icon::StatusClean, d.add, "Notifications are allowed. You can change how they look in Windows Settings.")
            } else {
                (Icon::StatusWarning, d.modified, "Espalier isn't allowed to show notifications. Turn them on in Windows Settings.")
            };
            let message = div()
                .flex_1()
                .min_w_0()
                .flex()
                .gap(px(6.))
                .child(div().pt(px(1.)).flex_shrink_0().child(icon(glyph, 13., t.col(color))))
                .child(sans(div().flex_1().min_w_0(), t, 12., 400).text_color(t.col(d.text2)).child(text));
            let open = self.button(t, "notifications-settings", "Open Notifications Settings…").flex_shrink_0().on_click(cx.listener(|_, _, _, cx| cx.open_url("ms-settings:notifications")));
            rows.push(div().min_h(px(ROW_HEIGHT)).py(px(ROW_PADDING)).flex().items_center().gap(px(ROW_SPACING)).child(message).child(open));
        }
        vec![self.section(t, None, rows)]
    }

    fn prompts_pane(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<Div> {
        let p = self.preferences(cx);
        type Flag = fn(&mut Confirmations) -> &mut bool;
        let rows: [(&'static str, Flag); 11] = [
            ("Removing repositories", |c| &mut c.remove_repository),
            ("Discarding changes", |c| &mut c.discard),
            ("Discarding changes permanently", |c| &mut c.discard_permanently),
            ("Discarding a stash", |c| &mut c.discard_stash),
            ("Checking out a commit", |c| &mut c.checkout_commit),
            ("Force pushing", |c| &mut c.force_push),
            ("Undoing a commit", |c| &mut c.undo_commit),
            ("Replacing a message with a generated one", |c| &mut c.override_message),
            ("Removing worktrees", |c| &mut c.remove_worktree),
            ("Committing changes hidden by a filter", |c| &mut c.commit_filtered),
            ("Quitting with an unfinished commit message", |c| &mut c.quit_with_message),
        ];
        let mut confirm = p.confirm;
        let asks = rows.map(|(title, flag)| {
            let is_on = *flag(&mut confirm);
            self.toggle_row(t, title, None, is_on, move |p, on| *flag(&mut p.confirm) = on, cx)
        });
        let strategies = [
            ("Ask me where my changes should go", ChangesStrategy::Ask),
            ("Always bring my changes to the new branch", ChangesStrategy::Bring),
            ("Always stash them on the current branch", ChangesStrategy::Stash),
        ];
        let d = t.definition;
        let radios = strategies.map(|(title, strategy)| {
            let is_chosen = p.changes_strategy == strategy;
            let mark = div().size(px(18.)).flex_shrink_0().rounded_full().flex().items_center().justify_center();
            let mark = if is_chosen {
                mark.bg(t.col(d.palette.accent)).child(div().size(px(7.)).rounded_full().bg(t.col(d.palette.marks)))
            } else {
                mark.bg(t.col(d.background)).border(px(1.5)).border_color(t.col(d.line2))
            };
            div().child(
                div()
                    .id(title)
                    .min_h(px(39.))
                    .py(px(ROW_PADDING))
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.change(|p| p.changes_strategy = strategy, cx)))
                    .child(mark)
                    .child(sans(div(), t, text_style::BODY, if is_chosen { 600 } else { 500 }).child(title)),
            )
        });
        let length = self.toggle_row(
            t,
            "Warn when a summary is long",
            Some("Shows a hint while a commit's summary runs past 50 characters."),
            p.warns_of_long_summaries,
            |p, on| p.warns_of_long_summaries = on,
            cx,
        );
        vec![
            self.section(t, Some("Ask before"), asks.into()),
            self.section(t, Some("Switching branches with changes"), radios.into()),
            self.section(t, Some("Commit messages"), vec![length]),
        ]
    }

    fn sidebar(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let d = &t.definition;
        let is_tiled = !d.is_frost();
        let mut list = div()
            .w(px(if is_tiled { 200. } else { 180. }))
            .h_full()
            .flex_shrink_0()
            .px(px(metrics::sidebar::ROW_INSET))
            .flex()
            .flex_col()
            .gap(px(2.))
            .bg(t.col(d.sidebar))
            .when(!is_tiled, |s| s.border_r_1().border_color(t.col(d.line)))
            .child(div().h(px(HEADER_HEIGHT + 2.)).flex_shrink_0().window_control_area(WindowControlArea::Drag));
        for pane in Pane::ALL {
            let is_selected = pane == self.pane;
            let color = t.c(pane.color());
            let tile = div()
                .size(px(22.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(22. * 0.31))
                .bg(linear_gradient(180., linear_color_stop(hsla(color.blended(0.18, Color::WHITE)), 0.), linear_color_stop(hsla(color), 1.)))
                .child(icon(pane.symbol(), 22. * 0.53 + 1., gpui::white()));
            let symbol = icon(pane.symbol(), 16., t.col(if is_selected { d.sidebar_selection_icon } else { d.text2 }));
            list = list.child(
                sans(div(), t, text_style::BODY, if is_selected { 600 } else { 500 })
                    .id(pane.title())
                    .h(px(if is_tiled { 34. } else { 30. }))
                    .px(px(if is_tiled { 6. } else { 8. }))
                    .flex()
                    .items_center()
                    .gap(px(if is_tiled { 10. } else { 8. }))
                    .rounded(px(d.radii.row))
                    .cursor_pointer()
                    .when(is_selected, |r| r.bg(t.col(d.sidebar_selection)).text_color(t.col(d.sidebar_selection_text)))
                    .when(!is_selected, |r| r.row_wash(t.col(d.hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pane = pane;
                        cx.notify();
                    }))
                    .map(|r| if is_tiled { r.child(tile) } else { r.child(symbol) })
                    .child(pane.title()),
            );
        }
        list
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme(cx);
        let d = t.definition;
        self.follow_identity_fields(window, cx);
        let sections = match self.pane {
            Pane::Accounts => self.accounts_pane(&t, cx),
            Pane::Git => self.git_pane(&t, window, cx),
            Pane::Integrations => self.integrations_pane(&t, cx),
            Pane::Appearance => self.appearance_pane(&t, cx),
            Pane::Notifications => self.notifications_pane(&t, cx),
            Pane::Prompts => self.prompts_pane(&t, cx),
            Pane::Ai => self.ai_pane(&t, cx),
            Pane::Home => self.home_pane(&t, cx),
            Pane::Advanced => self.advanced_pane(&t, cx),
        };
        let is_cards = !d.is_frost();
        let title = if is_cards { sans(div(), &t, text_style::TITLE, 700) } else { sans(div(), &t, text_style::HEADLINE, 600) };
        let header = div()
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .pl(px(if is_cards { 24. } else { 20. }))
            .flex()
            .items_center()
            .when(!is_cards, |h| h.border_b_1().border_color(t.col(d.line)))
            .child(div().flex_1().h_full().flex().items_center().window_control_area(WindowControlArea::Drag).child(title.child(self.pane.title())))
            .child(
                div()
                    .id("close-settings")
                    .w(px(46.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .window_control_area(WindowControlArea::Close)
                    .button_wash(t.col(d.hover))
                    .child(icon(Icon::Close, 14., t.col(d.text2))),
            );
        let popup = self.popup_layer(&t, window, cx);
        sans(div(), &t, text_style::BODY, 500)
            .size_full()
            .relative()
            .track_focus(&self.keys)
            .on_action(cx.listener(|this, _: &crate::commands::CloseFront, _, cx| {
                if this.popup.take().is_some() {
                    cx.notify();
                } else {
                    cx.propagate();
                }
            }))
            .flex()
            .text_color(t.col(d.text))
            .bg(t.col(if is_cards { d.backdrop } else { d.background }))
            .child(self.sidebar(&t, cx))
            .child(div().flex_1().min_w_0().flex().flex_col().child(header).child(self.page(&t, sections)))
            .children(popup)
    }
}

/// Opens the global configuration for editing.
pub(crate) fn open_global_config(runtime: &espalier_git::GitRuntime) -> Result<(), String> {
    let path = global_config_path(runtime, &home(), &ExecOptions::default()).map_err(|e| failure(&e))?;
    // Its name has no extension for Windows to open it by.
    std::process::Command::new("notepad.exe").arg(path).spawn().map(|_| ()).map_err(|e| format!("Couldn't open the file: {e}"))
}

pub(crate) fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

fn failure(error: &GitError) -> String {
    format!("Couldn't update your Git configuration. {}", crate::branches::describe_branch_error(error))
}
