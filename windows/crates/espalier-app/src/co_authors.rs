// The composer's co-authors: each a token with a button that removes it,
// then a field to add one, which completes logins from the repository's
// people. Enter, a comma, or leaving the field makes what was typed a
// co-author, and Backspace in the empty field removes the last one. A login
// is looked up on GitHub; one that isn't found says so.

use std::time::{Duration, Instant};

use espalier_git::parse_author;
use espalier_github::{matching_people, Api, Person};
use gpui::{div, prelude::*, px, AnyElement, Context, Entity};

use crate::icons::{icon, Icon};
use crate::style::{sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, ListKey, TextField};
use crate::views::MainWindow;

/// How long the repository's people are kept before they're read again.
const PEOPLE_LAST: Duration = Duration::from_secs(600);
const TOKEN_HEIGHT: f32 = 22.;
const FIELD_MINIMUM_WIDTH: f32 = 120.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CoAuthor {
    Known { name: String, email: String, login: Option<String> },
    /// A login being looked up, or one that wasn't found.
    Unknown { login: String, is_searching: bool },
}

impl CoAuthor {
    fn typed(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some((name, email)) = parse_author(text) {
            return Some(Self::Known { name, email, login: None });
        }
        let login = text.strip_prefix('@').unwrap_or(text);
        (!login.is_empty()).then(|| Self::Unknown { login: login.to_string(), is_searching: true })
    }

    fn login(&self) -> Option<&str> {
        match self {
            Self::Known { login, .. } => login.as_deref(),
            Self::Unknown { login, .. } => Some(login),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Known { name, login: None, .. } => name.clone(),
            Self::Known { login: Some(login), .. } | Self::Unknown { login, .. } => format!("@{login}"),
        }
    }

    fn full_text(&self) -> String {
        match self {
            Self::Known { name, login: Some(login), .. } => format!("@{login} ({name})"),
            Self::Known { name, email, login: None } => format!("{name} <{email}>"),
            Self::Unknown { login, is_searching: true } => format!("@{login}"),
            Self::Unknown { login, is_searching: false } => format!("@{login} (not found)"),
        }
    }
}

pub(crate) struct CoAuthors {
    pub shown: bool,
    pub authors: Vec<CoAuthor>,
    pub field: Entity<TextField>,
    /// The completions under the field, and the highlighted one.
    matches: Vec<Person>,
    highlighted: usize,
    /// The text a completion just put in the field, which isn't completed.
    accepted: Option<String>,
    /// The people of a repository, and when they were read.
    people: Option<((String, String), Instant, Vec<Person>)>,
}

fn look(theme: &espalier_theme::Theme) -> FieldLook {
    FieldLook { size: px(12. * theme.definition.fonts.text_scale), line_height: px(TOKEN_HEIGHT), ..FieldLook::body(theme) }
}

impl CoAuthors {
    pub fn new(theme: &espalier_theme::Theme, cx: &mut Context<MainWindow>) -> Self {
        let look = look(theme);
        let field = cx.new(|cx| TextField::new(cx, "Add co-author…", false, look));
        cx.subscribe(&field, |this, _, event, cx| this.co_author_event(event, cx)).detach();
        Self { shown: false, authors: Vec::new(), field, matches: Vec::new(), highlighted: 0, accepted: None, people: None }
    }

    pub fn restyle(&mut self, theme: &espalier_theme::Theme, cx: &mut Context<MainWindow>) {
        self.field.update(cx, |f, cx| f.set_look(look(theme), cx));
    }

    pub fn reset(&mut self, cx: &mut Context<MainWindow>) {
        self.shown = false;
        self.authors.clear();
        self.matches.clear();
        self.field.update(cx, |f, cx| f.set_text("", cx));
    }

    /// The trailers for the co-authors that are known.
    pub fn trailers(&self) -> Vec<(String, String)> {
        let known = self.authors.iter().filter_map(|a| match a {
            CoAuthor::Known { name, email, .. } => Some(("Co-Authored-By".to_string(), format!("{name} <{email}>"))),
            CoAuthor::Unknown { .. } => None,
        });
        if self.shown { known.collect() } else { Vec::new() }
    }

    /// The logins that weren't found, or not yet.
    pub fn unknown(&self) -> Vec<String> {
        let unknown = self.authors.iter().filter(|a| matches!(a, CoAuthor::Unknown { .. }));
        if self.shown { unknown.filter_map(|a| a.login().map(String::from)).collect() } else { Vec::new() }
    }

    /// Shows the co-authors a commit's trailers name. One already here
    /// keeps its login.
    pub fn restore(&mut self, authors: Vec<(String, String)>) {
        if authors.is_empty() {
            return;
        }
        let old = std::mem::take(&mut self.authors);
        self.authors = authors
            .into_iter()
            .map(|(name, email)| {
                let same = old.iter().find(|a| matches!(a, CoAuthor::Known { name: n, email: e, login: Some(_) } if *n == name && *e == email));
                same.cloned().unwrap_or(CoAuthor::Known { name, email, login: None })
            })
            .collect();
        self.shown = true;
    }
}

impl MainWindow {
    /// Whether commits here can credit co-authors: on GitHub, outside a
    /// merge.
    pub(crate) fn takes_co_authors(&self) -> bool {
        self.github.link.is_some() && self.snapshot.as_ref().is_ok_and(|s| s.in_progress.is_none())
    }

    pub(crate) fn toggle_co_authors(&mut self, cx: &mut Context<Self>) {
        let co = &mut self.changes.co_authors;
        co.shown = !co.shown;
        co.matches.clear();
        if co.shown {
            self.pending_focus = Some(gpui::Focusable::focus_handle(co.field.read(cx), cx));
        }
        cx.notify();
    }

    fn co_author_event(&mut self, event: &FieldEvent, cx: &mut Context<Self>) {
        let count = self.changes.co_authors.matches.len();
        match event {
            FieldEvent::Changed => self.co_author_typed(cx),
            FieldEvent::Next | FieldEvent::Key(ListKey::Accept) if count > 0 => self.accept_match(self.changes.co_authors.highlighted, cx),
            FieldEvent::Next => self.finish_co_author(cx),
            FieldEvent::Submit => self.commit(cx),
            FieldEvent::Key(ListKey::Down) => self.changes.co_authors.highlighted = (self.changes.co_authors.highlighted + 1).min(count.saturating_sub(1)),
            FieldEvent::Key(ListKey::Up) => self.changes.co_authors.highlighted = self.changes.co_authors.highlighted.saturating_sub(1),
            FieldEvent::Key(ListKey::Close) => self.show_matches(Vec::new(), cx),
            FieldEvent::Key(ListKey::Accept) => {}
            FieldEvent::DeleteBeforeStart => {
                if self.changes.co_authors.field.read(cx).text().is_empty() {
                    self.changes.co_authors.authors.pop();
                }
            }
        }
        cx.notify();
    }

    /// Makes what's in the field a co-author.
    pub(crate) fn finish_co_author(&mut self, cx: &mut Context<Self>) {
        self.show_matches(Vec::new(), cx);
        let text = self.changes.co_authors.field.read(cx).text().to_string();
        if text.trim().is_empty() {
            return;
        }
        self.changes.co_authors.field.update(cx, |f, cx| f.set_text("", cx));
        self.add_co_author(&text, cx);
    }

    fn add_co_author(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(author) = CoAuthor::typed(text) else { return };
        self.changes.co_authors.authors.push(author.clone());
        if let CoAuthor::Unknown { login, .. } = author {
            self.find_co_author(login, cx);
        }
        cx.notify();
    }

    fn co_author_typed(&mut self, cx: &mut Context<Self>) {
        let text = self.changes.co_authors.field.read(cx).text().to_string();
        // A comma ends a co-author.
        if let Some((done, rest)) = text.rsplit_once(',') {
            for part in done.split(',') {
                self.add_co_author(part, cx);
            }
            self.changes.co_authors.field.update(cx, |f, cx| f.set_text(rest, cx));
            return;
        }
        if self.changes.co_authors.accepted.take().is_some_and(|a| a == text) || text.trim().is_empty() {
            self.show_matches(Vec::new(), cx);
            return;
        }
        let path = self.path.clone();
        self.with_people(cx, move |this, people, cx| {
            // The text may have changed while they were read.
            let co = &this.changes.co_authors;
            if this.path != path || co.field.read(cx).text() != text {
                return;
            }
            let own = this.github.link.as_ref().and_then(|l| l.account.as_ref()).map(|a| a.login.clone());
            let query = text.trim();
            let found = matching_people(people, query.strip_prefix('@').unwrap_or(query))
                .into_iter()
                .filter(|p| Some(&p.login) != own.as_ref() && !co.authors.iter().any(|a| a.login() == Some(&p.login)))
                .cloned()
                .collect();
            this.show_matches(found, cx);
        });
    }

    fn show_matches(&mut self, matches: Vec<Person>, cx: &mut Context<Self>) {
        let co = &mut self.changes.co_authors;
        // The highlight stays with its person.
        let old = co.matches.get(co.highlighted).map(|p| p.login.clone());
        co.highlighted = matches.iter().position(|p| Some(&p.login) == old.as_ref()).unwrap_or(0);
        let is_open = !matches.is_empty();
        co.matches = matches;
        co.field.update(cx, |f, _| f.set_completing(is_open));
        cx.notify();
    }

    fn accept_match(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(person) = self.changes.co_authors.matches.get(ix) else { return };
        let has_at = self.changes.co_authors.field.read(cx).text().trim_start().starts_with('@');
        let text = format!("{}{}", if has_at { "@" } else { "" }, person.login);
        self.changes.co_authors.accepted = Some(text.clone());
        self.show_matches(Vec::new(), cx);
        self.changes.co_authors.field.update(cx, |f, cx| f.set_text(&text, cx));
    }

    /// Hands the repository's people to `then`, reading them first when
    /// it's been a while. There are none without an account.
    fn with_people(&mut self, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &[Person], &mut Context<Self>) + 'static) {
        let Some((target, account)) = self.github.link.as_ref().and_then(|l| Some((l.target.clone(), l.account.clone()?))) else {
            return then(self, &[], cx);
        };
        if let Some((_, _, people)) = self.changes.co_authors.people.as_ref().filter(|(t, at, _)| *t == target && at.elapsed() < PEOPLE_LAST) {
            let people = people.clone();
            return then(self, &people, cx);
        }
        let transport = self.github.transport.clone();
        let of = target.clone();
        let read = cx.background_executor().spawn(async move {
            let api = Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport };
            api.mentionable_users(&of.0, &of.1)
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |this, cx| {
                let people = read.unwrap_or_default();
                this.changes.co_authors.people = Some((target, Instant::now(), people.clone()));
                then(this, &people, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Finds who a login is: one of the repository's people, or anyone on
    /// its server.
    fn find_co_author(&mut self, login: String, cx: &mut Context<Self>) {
        self.with_people(cx, move |this, people, cx| {
            if let Some(person) = people.iter().find(|p| p.login.eq_ignore_ascii_case(&login)) {
                return this.found_co_author(&login, Some(person.clone()), cx);
            }
            let Some(account) = this.github.link.as_ref().and_then(|l| l.account.clone()) else {
                return this.found_co_author(&login, None, cx);
            };
            let transport = this.github.transport.clone();
            let name = login.clone();
            let read = cx.background_executor().spawn(async move {
                Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport }.user(&name)
            });
            cx.spawn(async move |this, cx| {
                let person = read.await.ok().flatten();
                this.update(cx, |this, cx| this.found_co_author(&login, person, cx)).ok();
            })
            .detach();
        });
    }

    fn found_co_author(&mut self, typed: &str, person: Option<Person>, cx: &mut Context<Self>) {
        for author in &mut self.changes.co_authors.authors {
            if matches!(author, CoAuthor::Unknown { login, is_searching: true } if login == typed) {
                *author = match &person {
                    Some(p) => CoAuthor::Known { name: p.name.clone().unwrap_or_else(|| p.login.clone()), email: p.email.clone(), login: Some(p.login.clone()) },
                    None => CoAuthor::Unknown { login: typed.to_string(), is_searching: false },
                };
            }
        }
        cx.notify();
    }

    /// The tokens and the field, wrapping onto more rows as they fill.
    pub(crate) fn co_authors_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let co = &self.changes.co_authors;
        if !co.shown || !self.takes_co_authors() {
            return None;
        }
        let t = self.theme;
        let d = &t.definition;
        let is_editable = !self.changes.committing && !self.ai.is_generating();
        let mut row = div().flex().flex_wrap().items_center().gap(px(4.));
        for (ix, author) in co.authors.iter().enumerate() {
            let is_missing = matches!(author, CoAuthor::Unknown { is_searching: false, .. });
            let is_searching = matches!(author, CoAuthor::Unknown { is_searching: true, .. });
            let color = if is_missing { d.modified } else { d.text };
            let mut token = sans(div(), &t, 12., 500)
                .id(("co-author", ix))
                .max_w_full()
                .h(px(TOKEN_HEIGHT))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded_full()
                .bg(t.col(d.quiet_control))
                .when(!d.is_frost(), |c| c.shadow(crate::style::card_shadow(&t)))
                .text_color(t.col(color))
                .tooltip(crate::tooltip::tooltip(&t, author.full_text()));
            if is_missing {
                token = token.child(icon(Icon::StatusWarning, 11., t.col(d.modified)));
            }
            token = token.child(div().min_w_0().truncate().child(author.label()));
            if is_searching {
                token = token.child(self.spinner(10.));
            }
            if is_editable {
                token = token.child(
                    div()
                        .id("remove")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if ix < this.changes.co_authors.authors.len() {
                                this.changes.co_authors.authors.remove(ix);
                            }
                            cx.notify();
                        }))
                        .child(icon(Icon::Close, 10., t.col(d.text3))),
                );
            }
            row = row.child(token);
        }
        let list = (!co.matches.is_empty()).then(|| self.matches_card(cx));
        row = row.child(
            div()
                .relative()
                .flex_1()
                .min_w(px(FIELD_MINIMUM_WIDTH))
                .h(px(TOKEN_HEIGHT))
                .child(co.field.clone())
                .children(list.map(|card| {
                    let at = gpui::anchored().snap_to_window_with_margin(px(8.)).child(card);
                    div().absolute().left(px(-12.)).top_full().child(gpui::deferred(at).with_priority(1))
                })),
        );
        Some(row.into_any_element())
    }

    /// The completions: logins, with names after them.
    fn matches_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let co = &self.changes.co_authors;
        let mut list = div().id("co-author-matches").max_h(px(24. * 8.)).overflow_y_scroll().flex().flex_col();
        for (ix, person) in co.matches.iter().enumerate() {
            let row = div()
                .id(ix)
                .h(px(24.))
                .flex_shrink_0()
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(d.radii.small))
                .when(ix == co.highlighted, |r| r.bg(t.col(d.selection)))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.changes.co_authors.highlighted != ix {
                        this.changes.co_authors.highlighted = ix;
                        cx.notify();
                    }
                }))
                // Focus stays in the field.
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.accept_match(ix, cx);
                }))
                .child(format!("@{}", person.login))
                .children(person.name.clone().map(|name| div().text_color(t.col(d.text3)).child(name)));
            list = list.child(row);
        }
        sans(div(), &t, 13., 400)
            .mt(px(4.))
            .p(px(4.))
            .occlude()
            .whitespace_nowrap()
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .text_color(t.col(d.text))
            .border_1()
            .border_color(t.col(d.raised_ring))
            .shadow(crate::style::card_shadow(&t))
            .child(list)
            .into_any_element()
    }
}
