// Repository Settings: the remotes with the repository's account, the root
// .gitignore, the repository's own author, and what a fork is for, with one
// Save (RepositorySettingsSheet.swift). Also the sheet that gives a
// repository an alias (AliasSheet.swift).

use crate::motion::Washed;
use std::path::{Path, PathBuf};

use espalier_git::{ExecOptions, GitError, GitRuntime, RepositoryAuthor};
use espalier_github::Account;
use espalier_theme::{metrics, text_style};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, Div, Entity, Focusable, SharedString, Window};

use crate::branches::Sheet;
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::store::same_path;
use crate::style::{card_shadow, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::MainWindow;

pub(crate) const WIDTH: f32 = 620.;
const PANE_HEIGHT: f32 = 240.;
const REMOTE_NAME_WIDTH: f32 = 120.;
/// The ignored files' editor fills the pane under its two lines.
const IGNORE_LINES: usize = 9;
const LEARN_MORE: &str = "https://git-scm.com/docs/gitignore";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPane {
    Remotes,
    IgnoredFiles,
    GitConfig,
    ForkBehavior,
}

impl SettingsPane {
    fn title(self) -> &'static str {
        match self {
            SettingsPane::Remotes => "Remotes",
            SettingsPane::IgnoredFiles => "Ignored Files",
            SettingsPane::GitConfig => "Git Config",
            SettingsPane::ForkBehavior => "Fork Behavior",
        }
    }
}

/// A remote's row; without `existing` it's one to add.
#[derive(Clone)]
struct RemoteDraft {
    existing: Option<String>,
    name: Entity<TextField>,
    url: Entity<TextField>,
}

#[derive(Clone)]
pub struct RepositorySettingsSheet {
    path: PathBuf,
    pane: SettingsPane,
    remotes: Vec<RemoteDraft>,
    removed: Vec<String>,
    ignore: Entity<TextField>,
    /// The .gitignore as it was read; None when it couldn't be.
    loaded_ignore: Option<String>,
    ignore_has_crlf: bool,
    author: Option<RepositoryAuthor>,
    is_local: bool,
    author_name: Entity<TextField>,
    author_email: Entity<TextField>,
    chose_other_email: bool,
    account: Option<String>,
    opening_account: Option<String>,
    /// A fork's parent and itself, as owner/name.
    fork: Option<(String, String)>,
    is_for_fork: bool,
    errors: Vec<String>,
    pub(crate) is_saving: bool,
}

/// A choice in one of the sheet's pop-ups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepositoryChoice {
    Account(Option<String>),
    Email(String),
    OtherEmail,
    /// In the composer's author popover.
    AuthorEmail(String),
    PublishAccount(Option<String>),
    Organization(Option<String>),
    CloneAccount { key: String, is_start: bool },
    CreateAccount(Option<String>),
    WelcomeEmail(String),
    GitIgnore(Option<String>),
    License(Option<String>),
}

/// What Save writes, read from the fields.
struct Changes {
    removed: Vec<String>,
    /// Each row's place, name and URL, and whether it's to add.
    remotes: Vec<(usize, String, String, bool)>,
    ignore: Option<String>,
    author: Option<(RepositoryAuthor, Option<(String, String)>)>,
}

#[derive(Default)]
struct Saved {
    removed: Vec<String>,
    added: Vec<usize>,
    ignore: bool,
    author: Option<RepositoryAuthor>,
    errors: Vec<String>,
}

impl Changes {
    /// Writes each in order; one that fails doesn't keep the others back.
    fn save(self, runtime: &GitRuntime, path: &Path, options: &ExecOptions) -> Saved {
        let mut saved = Saved::default();
        for name in self.removed {
            match espalier_git::remove_remote(runtime, path, &name, options) {
                Ok(()) => saved.removed.push(name),
                Err(error) => saved.errors.push(format!("Couldn't remove the remote {name}: {}", described(&error))),
            }
        }
        for (row, name, url, is_new) in self.remotes {
            if is_new {
                match espalier_git::add_remote(runtime, path, &name, &url, options) {
                    Ok(()) => saved.added.push(row),
                    Err(error) => saved.errors.push(format!("Couldn't add the remote {name}: {}", described(&error))),
                }
            } else if let Err(error) = espalier_git::set_remote_url(runtime, path, &name, &url, options) {
                saved.errors.push(format!("Couldn't set the URL of the remote {name}: {}", described(&error)));
            }
        }
        if let Some(text) = self.ignore {
            match espalier_git::save_git_ignore(runtime, path, &text, options) {
                Ok(()) => saved.ignore = true,
                Err(error) => saved.errors.push(format!("Couldn't save .gitignore: {}", described(&error))),
            }
        }
        if let Some((loaded, author)) = self.author {
            let values = author.as_ref().map(|(name, email)| (name.as_str(), email.as_str()));
            if let Err(error) = espalier_git::set_repository_author(runtime, path, values, &loaded, options) {
                saved.errors.push(described(&error));
            }
            // One of the two values may have been written.
            saved.author = espalier_git::repository_author(runtime, path, options).ok();
        }
        saved
    }
}

/// Git's words for what went wrong, without its prefix.
pub(crate) fn described(error: &GitError) -> String {
    match error {
        GitError::Failed { stderr, .. } if !stderr.trim().is_empty() => {
            let line = stderr.lines().rfind(|l| !l.trim().is_empty()).unwrap_or_default().trim();
            line.strip_prefix("fatal: ").or_else(|| line.strip_prefix("error: ")).unwrap_or(line).to_string()
        }
        other => other.to_string(),
    }
}

/// Why the remotes can't be saved. Rows are (name, URL, is new).
fn remotes_problem(rows: &[(String, String, bool)]) -> Option<String> {
    let mut names: Vec<&str> = Vec::new();
    for (name, url, is_new) in rows {
        let (name, url) = (name.trim(), url.trim());
        if *is_new && name.is_empty() && url.is_empty() {
            continue;
        }
        if name.is_empty() || url.is_empty() {
            return Some(if *is_new { "A new remote needs a name and a URL.".into() } else { format!("The remote {name} needs a URL.") });
        }
        if names.contains(&name) {
            return Some(format!("Two remotes can't share the name {name}."));
        }
        names.push(name);
    }
    None
}

/// The accounts a repository can use: the one chosen for it, none, or
/// without a choice every one.
pub(crate) fn accounts_for(accounts: &[Account], chosen: Option<&str>) -> Vec<Account> {
    accounts.iter().filter(|a| chosen.is_none_or(|key| a.key() == key)).cloned().collect()
}

impl RepositorySettingsSheet {
    fn rows(&self, cx: &gpui::App) -> Vec<(String, String, bool)> {
        self.remotes.iter().map(|r| (r.name.read(cx).text().to_string(), r.url.read(cx).text().to_string(), r.existing.is_none())).collect()
    }

    fn name_problem(&self, cx: &gpui::App) -> Option<&'static str> {
        (self.is_local && !espalier_git::is_valid_author_name(self.author_name.read(cx).text())).then_some(espalier_git::INVALID_AUTHOR_NAME)
    }

    pub(crate) fn can_save(&self, cx: &gpui::App) -> bool {
        !self.is_saving && self.name_problem(cx).is_none() && remotes_problem(&self.rows(cx)).is_none()
    }

    /// The .gitignore to write, or None when it's as it was.
    fn changed_ignore(&self, cx: &gpui::App) -> Option<String> {
        let loaded = self.loaded_ignore.as_ref()?;
        let text = self.ignore.read(cx).text();
        (text != loaded).then(|| if self.ignore_has_crlf { text.replace('\n', "\r\n") } else { text.to_string() })
    }

    fn changes(&self, cx: &gpui::App) -> Changes {
        let rows = self.rows(cx).into_iter().enumerate();
        Changes {
            removed: self.removed.clone(),
            remotes: rows
                .filter(|(_, (name, url, is_new))| !(*is_new && name.trim().is_empty() && url.trim().is_empty()))
                .map(|(ix, (name, url, is_new))| (ix, name.trim().to_string(), url, is_new))
                .collect(),
            ignore: self.changed_ignore(cx),
            author: self.author.clone().map(|loaded| {
                let local = self.is_local.then(|| (self.author_name.read(cx).text().to_string(), self.author_email.read(cx).text().to_string()));
                (loaded, local)
            }),
        }
    }
}

impl MainWindow {
    // MARK: Opening

    pub(crate) fn plain_field(&self, placeholder: &'static str, text: &str, cx: &mut Context<Self>) -> Entity<TextField> {
        let look = FieldLook::body(&self.theme);
        let field = cx.new(|cx| TextField::new(cx, placeholder, false, look));
        field.update(cx, |f, cx| f.set_text(text, cx));
        cx.subscribe(&field, |this, _, event, cx| match event {
            FieldEvent::Submit | FieldEvent::Next => this.confirm_sheet(cx),
            FieldEvent::Changed => cx.notify(),
            FieldEvent::DeleteBeforeStart | FieldEvent::Key(_) => {}
        })
        .detach();
        field
    }

    /// Reads what the sheet shows, then opens it.
    pub(crate) fn open_repository_settings(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !same_path(&path, &self.repo.path) && !self.open_repository(&path, cx) {
            return;
        }
        self.popover = None;
        let Some(runtime) = self.runtime.clone() else { return };
        let path = self.repo.path.clone();
        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move {
                let options = ExecOptions::default();
                let remotes = espalier_git::remote_urls(&runtime, &path, &options).map(|remotes| {
                    let is_ours = |name: &str| espalier_git::is_fork_remote_marked(&runtime, &path, name, &options);
                    remotes.into_iter().filter(|(name, _)| !is_ours(name)).collect::<Vec<_>>()
                });
                (remotes, espalier_git::read_git_ignore(&path), espalier_git::repository_author(&runtime, &path, &options))
            }
        });
        cx.spawn(async move |this, cx| {
            let (remotes, ignore, author) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.repo.sheet.is_some() || !same_path(&this.repo.path, &path) {
                    return;
                }
                let mut errors = Vec::new();
                let mut remotes = remotes.unwrap_or_else(|error| {
                    errors.push(format!("Couldn't read the remotes: {}", described(&error)));
                    Vec::new()
                });
                let current = this.repo.snapshot.as_ref().ok().and_then(|s| match s.status.current_upstream_branch.as_deref() {
                    Some(upstream) => Some(espalier_git::split_upstream(upstream, &s.remotes).0),
                    None => s.remotes.first().cloned(),
                });
                remotes.sort_by_key(|(name, _)| Some(name) != current.as_ref());
                let remotes = remotes
                    .into_iter()
                    .map(|(name, url)| RemoteDraft { name: this.plain_field("Name", &name, cx), url: this.plain_field("Remote URL", &url, cx), existing: Some(name) })
                    .collect();
                let loaded_ignore = ignore.map(Option::unwrap_or_default).map_err(|error| errors.push(format!("Couldn't read .gitignore: {}", described(&error)))).ok();
                let ignore_has_crlf = loaded_ignore.as_ref().is_some_and(|text| text.contains("\r\n"));
                let loaded_ignore = loaded_ignore.map(|text| text.replace("\r\n", "\n"));
                let author = author.map_err(|error| errors.push(described(&error))).ok();
                let (name, email) = author.as_ref().map(RepositoryAuthor::local_values).unwrap_or_default();
                let look = FieldLook::body(&this.theme);
                let code = this.theme.definition.fonts.code_family;
                let ignore = cx.new(|cx| {
                    let mut field = TextField::new(cx, "Ignored files", true, look).showing_lines(IGNORE_LINES);
                    field.set_family(code);
                    field
                });
                ignore.update(cx, |f, cx| {
                    f.set_text(loaded_ignore.as_deref().unwrap_or_default(), cx);
                    f.set_read_only(loaded_ignore.is_none(), cx);
                });
                cx.subscribe(&ignore, |_, _, event, cx| {
                    if matches!(event, FieldEvent::Changed) {
                        cx.notify();
                    }
                })
                .detach();
                let record = this.store.record(&path).cloned().unwrap_or_default();
                let account = match &record.account {
                    Some(key) => Some(key.clone()).filter(|k| !k.is_empty()),
                    None => this.github.link.as_ref().and_then(|l| l.account.as_ref()).map(Account::key),
                };
                let fork = this.github.link.as_ref().and_then(crate::github::Link::fork_names);
                this.repo.sheet = Some(Sheet::RepositorySettings(Box::new(RepositorySettingsSheet {
                    path,
                    pane: SettingsPane::Remotes,
                    remotes,
                    removed: Vec::new(),
                    ignore,
                    loaded_ignore,
                    ignore_has_crlf,
                    is_local: author.as_ref().is_some_and(RepositoryAuthor::is_local),
                    author,
                    author_name: this.plain_field("Your Name", &name, cx),
                    author_email: this.plain_field("name@example.com", &email, cx),
                    chose_other_email: false,
                    opening_account: account.clone(),
                    account,
                    fork,
                    is_for_fork: record.contributes_to_fork,
                    errors,
                    is_saving: false,
                })));
                cx.notify();
            });
        })
        .detach();
    }

    fn settings_sheet(&mut self) -> Option<&mut RepositorySettingsSheet> {
        match &mut self.repo.sheet {
            Some(Sheet::RepositorySettings(sheet)) if !sheet.is_saving => Some(sheet),
            _ => None,
        }
    }

    pub(crate) fn choose_in_repository_sheet(&mut self, choice: RepositoryChoice, cx: &mut Context<Self>) {
        match choice {
            RepositoryChoice::PublishAccount(_) | RepositoryChoice::Organization(_) => return self.choose_in_publish(choice, cx),
            RepositoryChoice::CloneAccount { key, is_start } => self.choose_clone_account(key, is_start, cx),
            RepositoryChoice::WelcomeEmail(email) => self.choose_welcome_email(email),
            RepositoryChoice::CreateAccount(_) | RepositoryChoice::GitIgnore(_) | RepositoryChoice::License(_) => self.choose_in_create(choice),
            RepositoryChoice::Account(key) => {
                if let Some(sheet) = self.settings_sheet() {
                    sheet.account = key;
                }
            }
            RepositoryChoice::Email(email) => {
                if let Some(sheet) = self.settings_sheet() {
                    sheet.chose_other_email = false;
                    sheet.author_email.update(cx, |f, cx| f.set_text(&email, cx));
                }
            }
            RepositoryChoice::AuthorEmail(email) => self.choose_author_email(email),
            RepositoryChoice::OtherEmail => {
                if let Some(sheet) = self.settings_sheet() {
                    sheet.chose_other_email = true;
                    let focus = sheet.author_email.focus_handle(cx);
                    self.pending_focus = Some(focus);
                }
            }
        }
        cx.notify();
    }

    // MARK: Saving

    pub(crate) fn save_repository_settings(&mut self, mut sheet: Box<RepositorySettingsSheet>, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone().filter(|_| self.repo.busy.is_none()) else {
            sheet.errors = vec!["Another operation is running. Try again when it's done.".into()];
            self.repo.sheet = Some(Sheet::RepositorySettings(sheet));
            return;
        };
        let changes = sheet.changes(cx);
        let path = sheet.path.clone();
        if let Some(record) = self.store.record_mut(&path) {
            if sheet.account != sheet.opening_account {
                record.account = Some(sheet.account.clone().unwrap_or_default());
                sheet.opening_account = sheet.account.clone();
            }
            record.contributes_to_fork = sheet.is_for_fork;
            self.store.save();
        }
        sheet.is_saving = true;
        sheet.errors.clear();
        self.repo.sheet = Some(Sheet::RepositorySettings(sheet));
        self.repo.busy = Some("Saving Repository Settings".into());
        let task = self.locked(path.clone(), cx, {
            let path = path.clone();
            move || changes.save(&runtime, &path, &ExecOptions::default())
        });
        cx.spawn(async move |this, cx| {
            let saved = task.await;
            let _ = this.update(cx, |this, cx| this.in_repository(&path, cx, |this, cx| this.take_saved_settings(saved, cx)));
        })
        .detach();
        cx.notify();
    }

    fn take_saved_settings(&mut self, saved: Saved, cx: &mut Context<Self>) {
        self.repo.busy = None;
        if let Some(Sheet::RepositorySettings(sheet)) = &mut self.repo.sheet {
            sheet.is_saving = false;
            sheet.removed.retain(|name| !saved.removed.contains(name));
            for ix in saved.added {
                if let Some(remote) = sheet.remotes.get_mut(ix) {
                    remote.existing = Some(remote.name.read(cx).text().trim().to_string());
                }
            }
            if saved.ignore {
                sheet.loaded_ignore = Some(sheet.ignore.read(cx).text().to_string());
            }
            if saved.author.is_some() {
                sheet.author = saved.author;
            }
            if saved.errors.is_empty() {
                self.repo.sheet = None;
            } else {
                sheet.errors = saved.errors;
            }
        }
        // The account, the fork's use or the remotes may be others now.
        self.github.accounts_changed();
        self.reload(cx);
        cx.notify();
    }

    // MARK: Aliases

    pub(crate) fn open_alias_sheet(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.popover = None;
        let field = self.plain_field("Alias", &self.store.display_name(&path), cx);
        self.pending_focus = Some(field.focus_handle(cx));
        self.repo.sheet = Some(Sheet::Alias { name: field, path });
        cx.notify();
    }

    /// The Alias sheet's title, message, button and content.
    pub(crate) fn alias_parts(&self, field: &Entity<TextField>, path: &Path) -> (String, String, String, Div) {
        let record = self.store.record(path);
        let verb = if record.is_some_and(|r| r.alias.is_some()) { "Change" } else { "Create" };
        let on_github = record.and_then(|r| r.remote.as_deref()).filter(|url| crate::github::link_of(url, self.github.accounts.accounts()).is_some());
        let full = on_github.and_then(espalier_git::parse_remote).map(|r| format!("{}/{}", r.owner, r.name));
        let is_on_github = full.is_some();
        let name = full.unwrap_or_else(|| crate::home::repository_name(path));
        let content = div().flex().flex_col().gap(px(8.)).child(self.form_row("Alias", self.capsule_field(field))).when(is_on_github, |c| {
            c.child(self.message_under(Icon::Info, self.theme.definition.text2, "This doesn't change the repository's name on GitHub."))
        });
        (format!("{verb} Repository Alias"), format!("Choose a new alias for the repository “{name}”."), format!("{verb} Alias"), content)
    }

    // MARK: Drawing

    /// A line under a row's control, in the controls' column.
    pub(crate) fn message_under(&self, glyph: Icon, tint: espalier_theme::Dynamic, text: &str) -> Div {
        let color = if tint == self.theme.definition.delete { tint } else { self.theme.definition.text2 };
        self.form_row("", self.icon_line(glyph, tint, color, text.to_string()))
    }

    /// A capsule showing the choice, which opens the others as a menu.
    pub(crate) fn sheet_pop_up(&self, id: &'static str, title: String, entries: Vec<MenuEntry>, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        div().flex().child(
            sans(div(), t, text_style::BODY, 500)
                .id(id)
                .h(px(metrics::control::REGULAR))
                .pl(px(12.))
                .pr(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded_full()
                .bg(t.col(d.field))
                .when(entries.is_empty(), |b| b.opacity(0.45))
                .when(!entries.is_empty(), |b| {
                    b.cursor_pointer().button_wash(t.col(d.hover)).on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        this.open_menu(event.position(), entries.clone(), cx);
                    }))
                })
                .min_w_0()
                .child(div().min_w_0().truncate().child(title))
                .child(div().flex_shrink_0().child(icon(Icon::ChevronUpDown, 11., t.col(d.text2)))),
        )
    }

    /// Each account as a choice, with None first.
    pub(crate) fn account_choices(&self, accounts: &[Account], chosen: Option<&str>, choose: impl Fn(Option<String>) -> RepositoryChoice) -> Vec<MenuEntry> {
        let entry = |title: String, note: &str, key: Option<String>| {
            let is_chosen = key.as_deref() == chosen;
            MenuEntry::choice(&title, note, is_chosen, MenuAction::ChooseInRepositorySheet(choose(key)))
        };
        let several_hosts = accounts.iter().any(|a| a.host() != accounts[0].host());
        std::iter::once(entry("None".into(), "", None))
            .chain(accounts.iter().map(|a| {
                let title = if several_hosts { format!("@{} – {}", a.login, a.host()) } else { format!("@{}", a.login) };
                entry(title, if a.name.is_empty() || a.name == a.login { "" } else { &a.name }, Some(a.key()))
            }))
            .collect()
    }

    /// An icon, a line, and what to do, in the middle of a sheet.
    pub(crate) fn sheet_call(&self, glyph: Icon, message: &str, actions: impl IntoElement) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        div()
            .w_full()
            .p(px(20.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .child(icon(glyph, 28., t.col(d.text3)))
            .child(sans(div().text_center(), t, text_style::BODY, 400).text_color(t.col(d.text2)).child(message.to_string()))
            .child(actions)
    }

    pub(crate) fn repository_settings_layer(&self, sheet: &RepositorySettingsSheet, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let mut panes = vec![SettingsPane::Remotes, SettingsPane::IgnoredFiles, SettingsPane::GitConfig];
        panes.extend(sheet.fork.is_some().then_some(SettingsPane::ForkBehavior));
        let mut tabs = div().h(px(metrics::control::REGULAR)).p(px(2.)).flex().gap(px(2.)).rounded_full().bg(t.col(d.field));
        for pane in panes {
            let is_chosen = pane == sheet.pane;
            tabs = tabs.child(
                sans(div(), &t, text_style::BODY, 600)
                    .id(pane.title())
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .cursor_pointer().button_wash(self.hover_color())
                    .text_color(t.col(if is_chosen { d.text } else { d.text2 }))
                    .when(is_chosen, |s| s.bg(t.col(d.segment_selection)).shadow(card_shadow(&t)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(sheet) = this.settings_sheet() {
                            sheet.pane = pane;
                        }
                        cx.notify();
                    }))
                    .child(pane.title()),
            );
        }
        let pane = match sheet.pane {
            SettingsPane::Remotes => self.remotes_pane(sheet, cx),
            SettingsPane::IgnoredFiles => self.ignored_files_pane(sheet, cx),
            SettingsPane::GitConfig => self.git_config_pane(sheet, cx),
            SettingsPane::ForkBehavior => self.fork_pane(sheet, cx),
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .when(sheet.is_saving, |c| c.opacity(0.6))
            .child(div().flex().justify_center().child(tabs))
            .child(div().id("settings-pane").min_h(px(PANE_HEIGHT)).max_h(px(420.)).overflow_y_scroll().child(pane))
            .children(sheet.errors.iter().map(|e| self.icon_line(Icon::Failed, d.delete, d.delete, e.clone())));
        let save = cx.listener(|this, _, _, cx| this.confirm_sheet(cx));
        self.modal_card("Repository Settings".into(), None, WIDTH, Some(content), Some("Cancel".into()), Some("Save".into()), sheet.can_save(cx), save, cx)
    }

    fn remotes_pane(&self, sheet: &RepositorySettingsSheet, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let add = |id: &'static str, cx: &mut Context<Self>| {
            self.small_button(id, "Add Remote").on_click(cx.listener(|this, _, _, cx| {
                let draft = RemoteDraft { existing: None, name: this.plain_field("Name", "", cx), url: this.plain_field("Remote URL", "", cx) };
                this.pending_focus = Some(draft.name.focus_handle(cx));
                if let Some(sheet) = this.settings_sheet() {
                    sheet.remotes.push(draft);
                }
                cx.notify();
            }))
        };
        let mut form = div().flex().flex_col().gap(px(8.));
        if sheet.remotes.is_empty() && sheet.removed.is_empty() {
            let publish = self.small_button("publish-remote", "Publish").on_click(cx.listener(|this, _, _, cx| {
                this.repo.sheet = None;
                this.open_publish_sheet(cx);
            }));
            let buttons = div().flex().gap(px(8.)).child(publish).child(add("add-first-remote", cx));
            form = form.child(self.sheet_call(Icon::Remotes, "Publish your repository to GitHub, or add a remote it already has elsewhere.", buttons));
        } else {
            for (ix, remote) in sheet.remotes.iter().enumerate() {
                let remove = div()
                    .id(("remove-remote", ix))
                    .size(px(24.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .button_wash(t.col(d.hover))
                    .tooltip(crate::tooltip::tooltip(&t, SharedString::from(remote.existing.as_ref().map_or("Remove".into(), |n| format!("Remove {n}")))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(sheet) = this.settings_sheet().filter(|s| ix < s.remotes.len()) {
                            sheet.removed.extend(sheet.remotes.remove(ix).existing);
                        }
                        cx.notify();
                    }))
                    .child(icon(Icon::Close, 13., t.col(d.text2)));
                let mut row = div().flex().items_center().gap(px(8.));
                if remote.existing.is_none() {
                    row = row.child(self.capsule_field(&remote.name).w(px(REMOTE_NAME_WIDTH)).flex_shrink_0());
                }
                let label = remote.existing.as_deref().unwrap_or("New Remote");
                form = form.child(self.form_row(label, row.child(self.capsule_field(&remote.url).flex_1().min_w_0()).child(remove)));
            }
            form = form.child(self.form_row("", div().flex().child(add("add-remote", cx))));
            if let Some(problem) = remotes_problem(&sheet.rows(cx)) {
                form = form.child(self.message_under(Icon::Failed, d.delete, &problem));
            }
            if !sheet.removed.is_empty() {
                form = form.child(self.message_under(Icon::Info, d.text2, "Removing a remote also removes its remote branches from this repository. Your local branches and commits stay."));
            }
        }
        // The accounts signed in to the repository's server, or every one
        // while it has none.
        let link = self.github.link.as_ref();
        let host = link.and_then(|l| espalier_git::parse_remote(&l.web)).map(|r| r.hostname);
        let all = self.github.accounts.accounts();
        let there: Vec<Account> = all.iter().filter(|a| host.as_ref().is_none_or(|h| a.host().eq_ignore_ascii_case(h))).cloned().collect();
        if link.is_none() && all.is_empty() && sheet.account.is_none() {
            return form;
        }
        let entries = self.account_choices(&there, sheet.account.as_deref(), RepositoryChoice::Account);
        let title = match &sheet.account {
            None => "None".into(),
            Some(key) => match all.iter().find(|a| a.key() == *key) {
                Some(account) => format!("@{}", account.login),
                None => format!("@{} (Signed Out)", key.rsplit('/').next().unwrap_or_default()),
            },
        };
        let purpose = if link.is_some() { "The account for GitHub's API." } else { "The account to publish with." };
        let author = if self.store.preferences.commits_as_accounts { "Your commits here use its name and email." } else { "Your commits' author doesn't change." };
        form.child(self.form_row("Account", self.sheet_pop_up("repository-account", title, entries, cx)))
            .child(self.message_under(Icon::Info, d.text2, &format!("{purpose} {author}")))
    }

    fn ignored_files_pane(&self, sheet: &RepositorySettingsSheet, _: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                sans(div(), &t, text_style::CALLOUT, 400)
                    .text_color(t.col(d.text2))
                    .child("The .gitignore file lists untracked files for Git to ignore. Files Git already tracks aren't affected."),
            )
            .child(
                sans(div(), &t, text_style::CALLOUT, 500)
                    .id("ignore-help")
                    .cursor_pointer().dims()
                    .text_color(t.col(d.palette.accent))
                    .on_click(|_, _, cx| cx.open_url(LEARN_MORE))
                    .child("Learn more about .gitignore files"),
            )
            .child(div().p(px(10.)).rounded(px(d.radii.small)).bg(t.col(d.field)).child(sheet.ignore.clone()))
    }

    /// Two or more choices as flat rows split by lines (RadioList.swift).
    pub(crate) fn radio_row(&self, id: impl Into<gpui::ElementId>, title: &str, is_chosen: bool, on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static) -> impl IntoElement {
        let t = &self.theme;
        let d = &t.definition;
        let mark = div().size(px(16.)).flex_shrink_0().rounded_full().flex().items_center().justify_center();
        let mark = if is_chosen {
            mark.bg(t.col(d.palette.accent)).child(div().size(px(6.)).rounded_full().bg(t.col(d.palette.prominent_text)))
        } else {
            mark.border(px(1.5)).border_color(t.col(d.line2))
        };
        div()
            .id(id)
            .min_h(px(39.))
            .flex()
            .items_center()
            .gap(px(11.))
            .cursor_pointer().dims()
            .on_click(on_click)
            .child(mark)
            .child(sans(div(), t, text_style::BODY, if is_chosen { 600 } else { 400 }).child(title.to_string()))
    }

    fn git_config_pane(&self, sheet: &RepositorySettingsSheet, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let choose = |is_local: bool| {
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                if let Some(sheet) = this.settings_sheet() {
                    let (name, email) = (sheet.author_name.clone(), sheet.author_email.clone());
                    // A local author starts from what was read.
                    let starts = is_local && !sheet.is_local && name.read(cx).text().is_empty() && email.read(cx).text().is_empty();
                    sheet.is_local = is_local;
                    if let Some(author) = sheet.author.as_ref().filter(|_| starts) {
                        let values = author.local_values();
                        name.update(cx, |f, cx| f.set_text(&values.0, cx));
                        email.update(cx, |f, cx| f.set_text(&values.1, cx));
                    }
                }
                cx.notify();
            }
        };
        let choices = div()
            .flex()
            .flex_col()
            .child(self.radio_row("config-global", "Use my global Git config", !sheet.is_local, cx.listener(choose(false))))
            .child(div().h(px(1.)).bg(t.col(d.line)))
            .child(self.radio_row("config-local", "Use a local Git config", sheet.is_local, cx.listener(choose(true))));
        let mut form = div().flex().flex_col().gap(px(8.));
        if let Some(login) = self.commits_as() {
            let note = format!("This repository commits with @{login}'s name and email, not the ones here. Change that in Settings \u{25B8} Git.");
            form = form.child(self.message_under(Icon::Info, d.text2, &note));
        }
        form = form.child(self.form_row("For this repository", choices));
        if !sheet.is_local {
            let (name, email) = sheet.author.as_ref().map(|a| (a.global_name.clone(), a.global_email.clone())).unwrap_or_default();
            let shown = |text: String, prompt: &'static str| {
                let is_empty = text.is_empty();
                sans(div(), &t, text_style::BODY, 400)
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(t.col(d.field))
                    .opacity(0.5)
                    .when(is_empty, |s| s.text_color(t.col(d.text3)))
                    .child(if is_empty { prompt.to_string() } else { text })
            };
            return form.child(self.form_row("Name", shown(name, "Your Name"))).child(self.form_row("Email", shown(email, "name@example.com")));
        }
        form = form.child(self.form_row("Name", self.capsule_field(&sheet.author_name)));
        if let Some(problem) = sheet.name_problem(cx) {
            form = form.child(self.message_under(Icon::Failed, d.delete, problem));
        }
        let account = sheet.account.as_ref().and_then(|key| self.github.accounts.accounts().iter().find(|a| a.key() == *key));
        let mut choices: Vec<String> = account.map(|a| a.emails.clone()).unwrap_or_default();
        choices.extend(account.filter(|a| espalier_github::is_dot_com(&a.endpoint)).map(espalier_github::private_email));
        let email = sheet.author_email.read(cx).text().to_string();
        let listed = choices.iter().find(|c| c.eq_ignore_ascii_case(&email)).filter(|_| !sheet.chose_other_email).cloned();
        let is_other = listed.is_none() && (sheet.chose_other_email || !email.is_empty());
        let mut control = div().flex().flex_col().gap(px(8.));
        if !choices.is_empty() {
            let choice = |choice| MenuAction::ChooseInRepositorySheet(choice);
            let mut entries: Vec<MenuEntry> =
                choices.iter().map(|c| MenuEntry::choice(c, "", listed.as_ref() == Some(c), choice(RepositoryChoice::Email(c.clone())))).collect();
            entries.push(MenuEntry::Separator);
            entries.push(MenuEntry::choice("Other", "", is_other, choice(RepositoryChoice::OtherEmail)));
            let title = listed.clone().unwrap_or_else(|| if is_other { "Other".into() } else { "None".into() });
            control = control.child(self.sheet_pop_up("author-email", title, entries, cx));
        }
        if choices.is_empty() || is_other {
            control = control.child(self.capsule_field(&sheet.author_email));
        }
        form = form.child(self.form_row("Email", control));
        if let Some(account) = account.filter(|_| !email.trim().is_empty() && listed.is_none()) {
            let kind = if espalier_github::is_dot_com(&account.endpoint) { "GitHub" } else { "GitHub Enterprise" };
            form = form.child(if espalier_github::is_email_of(account, &email) {
                self.message_under(Icon::StatusClean, d.add, &format!("This email address matches your {kind} account."))
            } else {
                self.message_under(Icon::StatusWarning, d.modified, &format!("This email address doesn't match your {kind} account. Your commits won't be attributed to you."))
            });
        }
        form
    }

    fn fork_pane(&self, sheet: &RepositorySettingsSheet, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let Some((parent, fork)) = &sheet.fork else { return div() };
        let choose = |is_for_fork: bool| {
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                if let Some(sheet) = this.settings_sheet() {
                    sheet.is_for_fork = is_for_fork;
                }
                cx.notify();
            }
        };
        let helps = |name: &str| crate::lfs::with_bold(format!("Espalier helps you contribute to {name}."), name);
        let target = if sheet.is_for_fork { fork } else { parent };
        let lines = [
            format!("Pull requests targeting {target} will be shown in the pull request list."),
            format!("Issues will be created in {target}."),
            format!("“View on GitHub” will open {target} in the browser."),
        ];
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(sans(div(), &t, text_style::BODY, 600).child("I'll be using this fork…"))
            .child(self.choice_row("fork-parent", "To contribute to the parent repository".into(), helps(parent), !sheet.is_for_fork, cx.listener(choose(false))))
            .child(self.choice_row("fork-own", "For my own purposes".into(), helps(fork), sheet.is_for_fork, cx.listener(choose(true))))
            .children(lines.into_iter().map(|line| sans(div(), &t, text_style::CALLOUT, 400).text_color(t.col(d.text2)).child(format!("•  {line}"))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, url: &str, is_new: bool) -> (String, String, bool) {
        (name.into(), url.into(), is_new)
    }

    #[test]
    fn unfinished_remotes_are_refused_and_blank_ones_are_not() {
        assert_eq!(remotes_problem(&[row("origin", "u", false), row(" ", "", true)]), None);
        assert!(remotes_problem(&[row("origin", " ", false)]).is_some());
        assert!(remotes_problem(&[row("fork", "", true)]).is_some());
        assert!(remotes_problem(&[row("", "u", true)]).is_some());
        assert!(remotes_problem(&[row("origin", "u", false), row(" origin ", "v", true)]).is_some());
    }

    #[test]
    fn what_fails_does_not_keep_the_rest_back() {
        let runtime = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let home = tempfile::tempdir().unwrap();
        let mut options = ExecOptions::default();
        options.env.insert("GIT_CONFIG_GLOBAL".into(), Some(home.path().join("config").to_str().unwrap().into()));
        options.env.insert("GIT_CONFIG_NOSYSTEM".into(), Some("1".into()));
        let path = home.path().join("repo");
        std::fs::create_dir(&path).unwrap();
        runtime.git(&["init"], &path, "test", &options).unwrap();
        espalier_git::add_remote(&runtime, &path, "old", "https://example.com/old.git", &options).unwrap();
        // The new one takes the name of the one removed.
        let saved = Changes {
            removed: vec!["old".into(), "gone".into()],
            remotes: vec![(0, "old".into(), "https://example.com/new.git".into(), true), (1, "bad name".into(), "https://example.com".into(), true)],
            ignore: Some("build/".into()),
            author: Some((RepositoryAuthor::default(), Some(("Name".into(), "name@example.com".into())))),
        }
        .save(&runtime, &path, &options);
        assert_eq!((saved.removed, saved.added, saved.ignore, saved.errors.len()), (vec!["old".to_string()], vec![0], true, 2));
        assert_eq!(saved.author.unwrap().local_email.as_deref(), Some("name@example.com"));
        assert_eq!(espalier_git::remote_urls(&runtime, &path, &options).unwrap(), [("old".to_string(), "https://example.com/new.git".to_string())]);
        assert_eq!(espalier_git::read_git_ignore(&path).unwrap().as_deref(), Some("build/\n"));
    }
}
