// What git and ssh ask for while Espalier runs them (PromptCenter.swift,
// PromptViews.swift): the accounts that sign in to GitHub servers, the
// secrets kept in Windows' Credential Manager, and the sheets for what only
// the user can answer. Each question holds its git until it's answered.

use crate::motion::Washed;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use espalier_git::{Answer, Ask, HookRun, Keeper, Login};
use espalier_github::{Account, SecretStore};
use espalier_theme::text_style;
use gpui::{div, prelude::*, px, AnyElement, Context, Div, Entity, Window};

use crate::branches::{Sheet, SHEET_COMPACT_WIDTH, SHEET_STANDARD_WIDTH, SHEET_TERMINAL_WIDTH};
use crate::changes::{checkbox, Check};
use crate::icons::{icon, Icon};
use crate::store::same_path;
use crate::style::{sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::MainWindow;

/// What git's side reads of the app, from its own threads.
#[derive(Default)]
struct Known {
    accounts: Vec<Account>,
    /// The account chosen for a repository: a key, or "" for none.
    chosen: Vec<(PathBuf, String)>,
    /// The account the open repository uses without one chosen.
    automatic: Option<(PathBuf, String)>,
    uses_manager: bool,
}

struct AppKeeper {
    known: Arc<Mutex<Known>>,
    secrets: Box<dyn SecretStore>,
    messages: async_channel::Sender<Message>,
}

/// A question, and the git waiting on it.
enum Message {
    Asks(Waiting),
    Hook(HookRun),
}

struct Waiting {
    ask: Ask,
    answer: mpsc::Sender<Answer>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// "git.example:8443", as the helper names a server.
fn server_of(account: &Account) -> String {
    let page = espalier_github::html_url(&account.endpoint);
    page.split_once("://").map_or(page.as_str(), |(_, rest)| rest).trim_end_matches('/').to_lowercase()
}

fn login_of(account: &Account) -> Login {
    Login { username: account.login.clone(), password: account.token.clone() }
}

impl Known {
    fn on<'a, 'h: 'a>(&'a self, host: &'h str) -> impl Iterator<Item = &'a Account> + use<'a, 'h> {
        self.accounts.iter().filter(move |a| server_of(a) == host && !a.is_expired(SystemTime::now()))
    }

    /// The account for a repository: the one chosen for it, the one it's
    /// shown with, or the server's only one. None when it's not clear.
    fn account<'a, 'h: 'a>(&'a self, host: &'h str, repository: &Path) -> Option<&'a Account> {
        if let Some((_, key)) = self.chosen.iter().find(|(path, _)| same_path(path, repository)) {
            return self.on(host).find(|a| a.key() == *key);
        }
        let automatic = self.automatic.as_ref().filter(|(path, _)| same_path(path, repository));
        if let Some(account) = automatic.and_then(|(_, key)| self.on(host).find(|a| a.key() == *key)) {
            return Some(account);
        }
        let mut there = self.on(host);
        there.next().filter(|_| there.next().is_none())
    }
}

impl Keeper for AppKeeper {
    fn secret(&self, key: &str) -> Option<String> {
        self.secrets.get(key).ok().flatten()
    }

    fn set_secret(&self, key: &str, user: &str, secret: &str) {
        if self.secrets.set(key, user, secret).is_err() {
            log::error!("A credential couldn't be saved");
        }
    }

    fn delete_secret(&self, key: &str) {
        if self.secrets.delete(key).is_err() {
            log::error!("A credential couldn't be deleted");
        }
    }

    fn account(&self, host: &str, repository: &Path) -> Option<Login> {
        locked(&self.known).account(host, repository).map(login_of)
    }

    fn has_account_on(&self, host: &str) -> bool {
        locked(&self.known).on(host).next().is_some()
    }

    fn uses_manager(&self) -> bool {
        locked(&self.known).uses_manager
    }

    fn ask(&self, ask: Ask) -> Answer {
        let (answer, answered) = mpsc::channel();
        if self.messages.send_blocking(Message::Asks(Waiting { ask, answer })).is_err() {
            return Answer::Cancelled;
        }
        // The window closing answers too, by dropping the question.
        answered.recv().unwrap_or(Answer::Cancelled)
    }

    fn follow(&self, hook: &HookRun) {
        let _ = self.messages.send_blocking(Message::Hook(hook.clone()));
    }
}

#[derive(Default)]
pub struct Prompts {
    known: Arc<Mutex<Known>>,
    waiting: VecDeque<Waiting>,
    shown: Option<Prompt>,
}

/// The question on screen.
struct Prompt {
    waiting: Waiting,
    username: Entity<TextField>,
    secret: Entity<TextField>,
    /// Shows the password as text.
    shows_secret: bool,
    remembers: bool,
    /// The account picked.
    account: Option<String>,
    /// Past the offer to sign the repository's account in again.
    chooses_another: bool,
    /// The accounts there were when a sign-in was opened from here.
    signing_in: Option<Vec<String>>,
    takes_focus: bool,
}

impl Prompt {
    fn login(&self, cx: &gpui::App) -> Option<Login> {
        let Ask::Login { username, .. } = &self.waiting.ask else { return None };
        let username = username.clone().unwrap_or_else(|| self.username.read(cx).text().to_string());
        let password = self.secret.read(cx).text().to_string();
        (!username.is_empty() && !password.is_empty()).then_some(Login { username, password })
    }
}

impl MainWindow {
    /// Has git ask here for the credentials it needs.
    pub(crate) fn answer_git(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = &self.runtime else { return };
        let Some(helper) = std::env::current_exe().ok().map(|exe| exe.with_file_name("espalier-askpass.exe")).filter(|h| h.is_file()) else {
            log::error!("espalier-askpass.exe isn't beside Espalier, so git signs in on its own");
            return;
        };
        let (messages, received) = async_channel::unbounded();
        let keeper = AppKeeper { known: self.prompts.known.clone(), secrets: Self::secrets(), messages };
        if runtime.set_keeper(Box::new(keeper), helper).is_err() {
            log::error!("The credential pipe couldn't be made, so git signs in on its own");
            return;
        }
        cx.spawn(async move |this, cx| {
            while let Ok(message) = received.recv().await {
                let shown = this.update(cx, |this, cx| match message {
                    Message::Asks(waiting) => {
                        this.prompts.waiting.push_back(waiting);
                        cx.notify();
                    }
                    Message::Hook(hook) => this.hook_changed(hook, cx),
                });
                if shown.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn secrets() -> Box<dyn SecretStore> {
        if crate::is_test_run() {
            return Box::<espalier_github::MemorySecrets>::default();
        }
        Box::new(espalier_github::CredentialManager)
    }

    pub(crate) fn shows_prompt(&self) -> bool {
        self.prompts.shown.as_ref().is_some_and(|p| p.signing_in.is_none())
    }

    /// Keeps git's side up to date, and shows the next question.
    pub(crate) fn follow_prompts(&mut self, cx: &mut Context<Self>) {
        {
            let mut known = locked(&self.prompts.known);
            known.accounts = self.github.accounts.accounts().to_vec();
            known.chosen = self.store.repositories.iter().filter_map(|r| Some((r.path.clone(), r.account.clone()?))).collect();
            for clone in &self.cloning.tasks {
                known.chosen.extend(clone.request.account.clone().map(|key| (clone.request.path.clone(), key)));
            }
            // A worktree uses its repository's.
            if let Some(key) = self.store.record(&self.repo.path).and_then(|r| r.account.clone()) {
                known.chosen.push((self.repo.path.clone(), key));
            }
            known.automatic = self.github.link.as_ref().and_then(|l| l.account.as_ref()).map(|a| (self.repo.path.clone(), a.key()));
            known.uses_manager = self.store.preferences.uses_credential_manager;
        }
        self.settle_prompt_sign_in(cx);
        if self.prompts.shown.is_some() {
            return;
        }
        let Some(waiting) = self.prompts.waiting.pop_front() else { return };
        let look = FieldLook::body(&self.theme);
        let mut field = |is_secret: bool| {
            let look = look.clone();
            let field = cx.new(|cx| {
                let field = TextField::new(cx, "", false, look);
                if is_secret { field.secret() } else { field }
            });
            cx.subscribe(&field, |this, _, event, cx| match event {
                FieldEvent::Submit | FieldEvent::Next => this.confirm_prompt(cx),
                FieldEvent::Changed => cx.notify(),
                FieldEvent::DeleteBeforeStart | FieldEvent::Key(_) => {}
            })
            .detach();
            field
        };
        let (username, secret) = (field(false), field(true));
        let signs_in = matches!(&waiting.ask, Ask::Account { host, .. } if self.signed_out_login(&waiting.ask).is_none() && locked(&self.prompts.known).on(host).next().is_none());
        self.prompts.shown = Some(Prompt {
            waiting,
            username,
            secret,
            shows_secret: false,
            remembers: false,
            account: None,
            chooses_another: false,
            signing_in: None,
            takes_focus: true,
        });
        if signs_in {
            // Nothing to choose from: the server's sign-in.
            self.sign_in_for_prompt(cx);
        }
    }

    /// The login of the account the repository uses, when it's signed out.
    fn signed_out_login(&self, ask: &Ask) -> Option<String> {
        let Ask::Account { repository, .. } = ask else { return None };
        let known = locked(&self.prompts.known);
        let (_, key) = known.chosen.iter().find(|(path, key)| same_path(path, repository) && !key.is_empty())?;
        if known.accounts.iter().any(|a| a.key() == *key && !a.is_expired(SystemTime::now())) {
            return None;
        }
        key.rsplit_once("/users/").map(|(_, login)| login.to_string())
    }

    fn sign_in_for_prompt(&mut self, cx: &mut Context<Self>) {
        let keys = self.github.accounts.accounts().iter().map(Account::key).collect();
        let Some(prompt) = &mut self.prompts.shown else { return };
        let Ask::Account { host, .. } = &prompt.waiting.ask else { return };
        let is_dot_com = host == "github.com";
        prompt.signing_in = Some(keys);
        self.repo.sheet_behind = self.repo.sheet.take();
        self.open_sign_in(!is_dot_com, None, cx);
    }

    /// Goes on once the sign-in opened from the question has closed.
    fn settle_prompt_sign_in(&mut self, cx: &mut Context<Self>) {
        if matches!(self.repo.sheet, Some(Sheet::SignIn(_))) {
            return;
        }
        let Some(prompt) = &mut self.prompts.shown else { return };
        let Some(before) = prompt.signing_in.take() else { return };
        prompt.takes_focus = true;
        if self.repo.sheet.is_none() {
            self.repo.sheet = self.repo.sheet_behind.take();
        }
        let Ask::Account { host, .. } = &prompt.waiting.ask else { return };
        let there: Vec<&Account> = self.github.accounts.accounts().iter().filter(|a| server_of(a) == *host && !a.is_expired(SystemTime::now())).collect();
        let new = there.iter().find(|a| !before.contains(&a.key())).map(|a| a.key());
        let is_only = there.len() == 1;
        let is_empty = there.is_empty();
        if new.is_some() {
            prompt.account = new;
            prompt.chooses_another = true;
        }
        let is_offer = !prompt.chooses_another;
        if is_only && prompt.account.is_some() {
            self.confirm_prompt(cx);
        } else if is_empty && (!is_offer || self.prompts.shown.as_ref().is_some_and(|p| self.signed_out_login(&p.waiting.ask).is_none())) {
            self.cancel_prompt(cx);
        }
    }

    pub(crate) fn hold_prompt_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = &mut self.prompts.shown else { return };
        if !std::mem::take(&mut prompt.takes_focus) {
            return;
        }
        let field = match &prompt.waiting.ask {
            Ask::Login { username: None, .. } => Some(&prompt.username),
            Ask::Login { .. } | Ask::Passphrase { .. } | Ask::Password { .. } => Some(&prompt.secret),
            Ask::Host { .. } | Ask::Account { .. } | Ask::Hook { .. } => None,
        };
        let handle = field.map_or_else(|| self.sheet_focus.clone(), |f| gpui::Focusable::focus_handle(f.read(cx), cx));
        if self.focus_before_sheet.is_none() {
            self.focus_before_sheet = Some(window.focused(cx));
        }
        window.focus(&handle, cx);
    }

    pub(crate) fn confirm_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = &self.prompts.shown else { return };
        let answer = match &prompt.waiting.ask {
            Ask::Host { .. } => Answer::Connect,
            // Neither of its buttons is the default.
            Ask::Hook { .. } => return,
            Ask::Passphrase { .. } | Ask::Password { .. } => {
                let secret = prompt.secret.read(cx).text().to_string();
                if secret.is_empty() {
                    return;
                }
                Answer::Secret { secret, remembers: prompt.remembers }
            }
            Ask::Login { .. } => match prompt.login(cx) {
                Some(login) => Answer::Login(login),
                None => return,
            },
            Ask::Account { repository, .. } => {
                if !prompt.chooses_another && self.signed_out_login(&prompt.waiting.ask).is_some() {
                    return self.sign_in_for_prompt(cx);
                }
                let Some(account) = self.github.accounts.accounts().iter().find(|a| Some(a.key()) == prompt.account).cloned() else { return };
                // The repository uses it from now on.
                let repository = repository.clone();
                if let Some(record) = self.store.repositories.iter_mut().find(|r| same_path(&r.path, &repository)) {
                    record.account = Some(account.key());
                    self.store.save();
                    self.github.accounts_changed();
                }
                Answer::Login(login_of(&account))
            }
        };
        self.close_prompt(answer, cx);
    }

    pub(crate) fn cancel_prompt(&mut self, cx: &mut Context<Self>) {
        if self.asks_about_hook() {
            self.hook_was_aborted();
        }
        self.close_prompt(Answer::Cancelled, cx);
    }

    pub(crate) fn asks_about_hook(&self) -> bool {
        self.prompts.shown.as_ref().is_some_and(|p| matches!(p.waiting.ask, Ask::Hook { .. }))
    }

    /// Goes on after a hook that failed.
    pub(crate) fn ignore_hook_failure(&mut self, cx: &mut Context<Self>) {
        self.close_prompt(Answer::Ignore, cx);
    }

    fn close_prompt(&mut self, answer: Answer, cx: &mut Context<Self>) {
        if let Some(prompt) = self.prompts.shown.take() {
            // Git may have ended meanwhile, and then nobody listens.
            let _ = prompt.waiting.answer.send(answer);
        }
        cx.notify();
    }

    /// The question offers to sign the repository's account in again.
    pub(crate) fn offers_another_account(&self) -> bool {
        self.prompts.shown.as_ref().is_some_and(|p| p.signing_in.is_none() && !p.chooses_another && self.signed_out_login(&p.waiting.ask).is_some())
    }

    pub(crate) fn choose_another_account(&mut self, cx: &mut Context<Self>) {
        self.change_prompt(|p| p.chooses_another = true, cx);
    }

    fn change_prompt(&mut self, change: impl FnOnce(&mut Prompt), cx: &mut Context<Self>) {
        if let Some(prompt) = &mut self.prompts.shown {
            change(prompt);
        }
        cx.notify();
    }

    // MARK: Drawing

    pub(crate) fn prompt_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prompt = self.prompts.shown.as_ref()?;
        let has_secret = !prompt.secret.read(cx).text().is_empty();
        let cancel = Some("Cancel".to_string());
        let secret = |title: &str, message: String, label: &str, remember: Option<&str>, cx: &mut Context<Self>| {
            let content = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(self.form_row(label, self.capsule_field(&prompt.secret)))
                .children(remember.map(|title| self.form_row("", self.remember_row(title, prompt.remembers, cx))));
            self.modal_card(title.into(), Some(message), SHEET_COMPACT_WIDTH, Some(content), cancel.clone(), Some("OK".into()), has_secret, cx.listener(|this, _, _, cx| this.confirm_prompt(cx)), cx)
        };
        let confirm = cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.confirm_prompt(cx));
        match &prompt.waiting.ask {
            Ask::Host { host, ip, key_type, fingerprint } => {
                let message = format!("The authenticity of host '{host} ({ip})' can't be established. {key_type} key fingerprint is {fingerprint}.\n\nAre you sure you want to continue connecting?");
                self.modal_card("SSH Host".into(), Some(message), SHEET_COMPACT_WIDTH, None, cancel, Some("Connect".into()), true, confirm, cx)
            }
            Ask::Passphrase { key, can_remember } => {
                secret("SSH Key Passphrase", format!("Enter passphrase for key '{key}':"), "Passphrase", can_remember.then_some("Remember passphrase"), cx)
            }
            Ask::Password { user } => secret("SSH User Password", format!("Enter password for '{user}':"), "Password", Some("Remember password"), cx),
            Ask::Login { endpoint, username } => {
                let message = match username {
                    Some(name) => format!("Couldn't sign in to {endpoint}. Enter the password for {name} to try again."),
                    None => format!("Couldn't sign in to {endpoint}. Enter your username and password to try again."),
                };
                let content = self.login_form(prompt, username.is_none(), cx);
                let can_confirm = prompt.login(cx).is_some();
                self.modal_card("Authentication Failed".into(), Some(message), SHEET_STANDARD_WIDTH, Some(content), cancel, Some("OK".into()), can_confirm, confirm, cx)
            }
            Ask::Hook { name, output } => {
                let message = format!("The {name} hook failed. What would you like to do?");
                let content = self.hook_failure_output(output);
                self.modal_card(format!("{name} Failed"), Some(message), SHEET_TERMINAL_WIDTH, Some(content), Some("Abort".into()), None, true, confirm, cx)
            }
            Ask::Account { host, repository } => self.account_layer(prompt, host, repository, cx),
        }
    }

    fn remember_row(&self, title: &str, is_on: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = &self.theme;
        div()
            .id("remember-secret")
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer().dims()
            .on_click(cx.listener(|this, _, _, cx| this.change_prompt(|p| p.remembers = !p.remembers, cx)))
            .child(checkbox(t, if is_on { Check::On } else { Check::Off }, true))
            .child(sans(div(), t, text_style::BODY, 400).child(title.to_string()))
    }

    fn login_form(&self, prompt: &Prompt, asks_username: bool, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let shows = prompt.shows_secret;
        let eye = div()
            .id("show-password")
            .size(px(28.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .button_wash(t.col(d.hover))
            .tooltip(crate::tooltip::tooltip(t, if shows { "Hide Password" } else { "Show Password" }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.change_prompt(|p| p.shows_secret = !p.shows_secret, cx);
                if let Some(prompt) = &this.prompts.shown {
                    let shows = prompt.shows_secret;
                    prompt.secret.update(cx, |field, cx| field.set_secret(!shows, cx));
                }
            }))
            .child(icon(if shows { Icon::Hidden } else { Icon::Eye }, 15., t.col(d.text2)));
        let password = div().flex().items_center().gap(px(8.)).child(div().flex_1().min_w_0().child(self.capsule_field(&prompt.secret))).child(eye);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(asks_username, |c| c.child(self.form_row("Username", self.capsule_field(&prompt.username))))
            .child(self.form_row("Password", password))
            .child(self.message_under(Icon::Info, d.text2, "Your hosting service may need a personal access token instead of your password."))
    }

    fn account_layer(&self, prompt: &Prompt, host: &str, repository: &Path, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let name = crate::home::repository_name(repository);
        let confirm = cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.confirm_prompt(cx));
        if let Some(login) = self.signed_out_login(&prompt.waiting.ask).filter(|_| !prompt.chooses_another) {
            let message = format!("{name} uses @{login} on {host}, which isn't signed in. Sign in to keep using this account.");
            return self.modal_card("Choose an Account".into(), Some(message), SHEET_STANDARD_WIDTH, None, Some("Cancel".into()), Some("Sign In…".into()), true, confirm, cx);
        }
        let commits = if self.store.preferences.commits_as_accounts { "Your commits here use its name and email." } else { "Your commits' author doesn't change." };
        let message = format!("Choose the account Espalier uses for {name} on {host}: for GitHub's API and for HTTPS Git. {commits}");
        let mut rows = div().flex().flex_col();
        for account in self.github.accounts.accounts().iter().filter(|a| server_of(a) == host && !a.is_expired(SystemTime::now())) {
            let key = account.key();
            let is_chosen = prompt.account.as_ref() == Some(&key);
            let id = gpui::SharedString::from(key.clone());
            let choose = cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                let key = key.clone();
                this.change_prompt(|p| p.account = Some(key), cx);
            });
            rows = rows.child(self.radio_row(id, &format!("@{}", account.login), is_chosen, choose));
        }
        let another = sans(div(), &t, text_style::BODY, 500)
            .id("prompt-sign-in")
            .cursor_pointer().dims()
            .text_color(t.col(d.link))
            .on_click(cx.listener(|this, _, _, cx| this.sign_in_for_prompt(cx)))
            .child("Sign In to Another Account…");
        let content = div().flex().flex_col().items_start().gap(px(8.)).child(rows).child(another);
        self.modal_card("Choose an Account".into(), Some(message), SHEET_STANDARD_WIDTH, Some(content), Some("Cancel".into()), Some("Use Account".into()), prompt.account.is_some(), confirm, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(login: &str, endpoint: &str) -> Account {
        serde_json::from_value::<Account>(serde_json::json!({ "login": login, "endpoint": endpoint, "id": 1, "name": "", "emails": [], "avatar_url": "" }))
            .map(|mut a| {
                a.token = format!("{login}-token");
                a
            })
            .unwrap()
    }

    #[test]
    fn a_repository_signs_in_with_its_own_account() {
        let (api, work) = ("https://api.github.com", "https://git.corp.example/api/v3");
        let mut known = Known { accounts: vec![account("a", api), account("b", api), account("work", work)], ..Default::default() };
        let here = Path::new("C:\\code\\tides");
        let found = |known: &Known, host: &str, path: &Path| known.account(host, path).map(|a| a.login.clone());
        // Two could be meant, so neither is taken.
        assert_eq!(found(&known, "github.com", here), None);
        assert_eq!(found(&known, "git.corp.example", here).as_deref(), Some("work"));
        assert_eq!(found(&known, "git.corp.example:8443", here), None);
        assert_eq!(found(&known, "gitlab.com", here), None);

        known.automatic = Some((here.into(), account("b", api).key()));
        assert_eq!(found(&known, "github.com", here).as_deref(), Some("b"));
        assert_eq!(found(&known, "github.com", Path::new("C:\\code\\other")), None);
        // The chosen one goes before it, and never to another server.
        known.chosen = vec![(here.into(), account("a", api).key())];
        assert_eq!(found(&known, "github.com", Path::new("c:\\code\\TIDES")).as_deref(), Some("a"));
        assert_eq!(found(&known, "git.corp.example", here), None);
        // One signed out, or none at all, isn't replaced by another.
        for key in [account("gone", api).key(), String::new()] {
            known.chosen = vec![(here.into(), key)];
            assert_eq!(found(&known, "github.com", here), None);
        }
    }
}
