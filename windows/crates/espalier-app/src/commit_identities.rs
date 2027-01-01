// Commits with each repository's account's name and email
// (AccountCommitIdentities.swift, ExternalCommitIdentities.swift), and
// their rows in Settings ▸ Git (AccountIdentityRows.swift,
// GitAuthorForm.swift).

use std::path::PathBuf;

use espalier_git::{is_valid_author_name, ExecOptions, GitRuntime, IdentitySource, SharedIdentity};
use espalier_github::{is_dot_com, is_email_of, preferred_email, private_email, Account};
use espalier_theme::{text_style, Theme};
use gpui::{div, prelude::*, px, Context, Div, Entity, Task, Window};
use serde::{Deserialize, Serialize};

use crate::icons::{icon, Icon};
use crate::settings::{SettingsWindow, CONTROL_WIDTH};
use crate::store::{RepositoryRecord, Store};
use crate::style::{sans, ThemeExt};
use crate::text_field::{FieldLook, TextField};
use crate::views::MainWindow;

/// An account's name and email for commits: its profile's until they're
/// edited, and kept after it signs out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountIdentity {
    /// The account's key.
    pub key: String,
    pub endpoint: String,
    pub login: String,
    pub name: String,
    pub email: String,
    #[serde(default)]
    pub name_edited: bool,
    #[serde(default)]
    pub email_edited: bool,
}

pub fn name_problem(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        Some("Enter a name.")
    } else if !is_valid_author_name(name) {
        Some("The name is made only of characters Git doesn't allow.")
    } else {
        name.contains(['\0', '\r', '\n']).then_some("The name can't contain line breaks.")
    }
}

fn email_is_valid(email: &str) -> bool {
    !email.trim().is_empty() && !email.contains(['\0', '\r', '\n', '<', '>'])
}

impl AccountIdentity {
    fn is_valid(&self) -> bool {
        name_problem(&self.name).is_none() && email_is_valid(&self.email)
    }
}

fn host_of(endpoint: &str) -> String {
    if is_dot_com(endpoint) {
        return "GitHub.com".into();
    }
    let page = espalier_github::html_url(endpoint);
    page.split_once("://").map_or(page.as_str(), |(_, rest)| rest).split('/').next().unwrap_or_default().to_string()
}

/// The identities with the accounts' current profiles, but for what was
/// edited.
fn refreshed(identities: &[AccountIdentity], accounts: &[Account]) -> Vec<AccountIdentity> {
    let mut all = identities.to_vec();
    for account in accounts {
        let key = account.key();
        let at = all.iter().position(|i| i.key == key).unwrap_or_else(|| {
            all.push(AccountIdentity {
                key,
                endpoint: account.endpoint.clone(),
                login: account.login.clone(),
                name: String::new(),
                email: String::new(),
                name_edited: false,
                email_edited: false,
            });
            all.len() - 1
        });
        let identity = &mut all[at];
        identity.login = account.login.clone();
        if !identity.name_edited {
            identity.name = account.friendly_name().to_string();
        }
        if !identity.email_edited {
            identity.email = preferred_email(account);
        }
    }
    all
}

/// The key of the account a repository uses: the one chosen for it, else
/// the one that fits its remote.
pub(crate) fn account_of(record: &RepositoryRecord, accounts: &[Account]) -> Option<String> {
    match record.account.as_deref() {
        Some("") => None,
        Some(key) => Some(key.to_string()),
        None => crate::github::link_of(record.remote.as_deref()?, accounts)?.account.map(|a| a.key()),
    }
}

/// Whose name and email a repository's commits get, when not git's.
fn source_of(record: &RepositoryRecord, identities: &[AccountIdentity], accounts: &[Account]) -> Option<IdentitySource> {
    let key = account_of(record, accounts)?;
    let Some(identity) = identities.iter().find(|i| i.key == key) else {
        let (endpoint, login) = key.split_once("/users/").unwrap_or((&key, ""));
        return Some(IdentitySource::Unavailable(format!(
            "@{login} on {} has no commit name and email yet. Sign in to it once, or choose another account for this repository.",
            host_of(endpoint)
        )));
    };
    Some(if identity.is_valid() {
        IdentitySource::Override { name: identity.name.clone(), email: identity.email.clone() }
    } else {
        IdentitySource::Unavailable(format!(
            "The commit name or email of @{} on {} isn't valid. Change it in Settings \u{25B8} Git.",
            identity.login,
            host_of(&identity.endpoint)
        ))
    })
}

/// What was written for other git apps, kept so it can be removed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shared {
    config: PathBuf,
    folder: PathBuf,
    /// The include is still to be added.
    #[serde(default)]
    include_pending: bool,
    /// Each repository's common git directory, for while it's missing.
    #[serde(default)]
    routes: Vec<(PathBuf, String)>,
}

#[derive(Default)]
pub struct Identities {
    applied: Option<Vec<(PathBuf, IdentitySource)>>,
    /// Whether other apps used them at the last look; None before it.
    was_shared: Option<bool>,
    wanted: Option<Wanted>,
    adds_include: bool,
    is_stale: bool,
    sync: Option<Task<()>>,
    pub problem: Option<String>,
}

/// What other git apps should have.
#[derive(Clone, PartialEq)]
struct Wanted {
    is_on: bool,
    identities: Vec<SharedIdentity>,
    /// Each repository, and its identity's ID.
    routes: Vec<(PathBuf, String)>,
}

/// An account's key as a file's name.
fn file_id(key: &str) -> String {
    key.bytes().map(|b| format!("{b:02x}")).collect()
}

fn wanted(store: &Store, accounts: &[Account]) -> Wanted {
    let p = &store.preferences;
    let is_on = p.commits_as_accounts && p.shares_identities;
    if !is_on {
        return Wanted { is_on, identities: Vec::new(), routes: Vec::new() };
    }
    let valid = p.identities.iter().filter(|i| i.is_valid());
    let identities: Vec<SharedIdentity> = valid.map(|i| SharedIdentity { id: file_id(&i.key), name: i.name.clone(), email: i.email.clone() }).collect();
    let routes = store.repositories.iter().filter_map(|r| Some((r.path.clone(), file_id(&account_of(r, accounts)?))));
    Wanted { is_on, routes: routes.filter(|(_, id)| identities.iter().any(|i| i.id == *id)).collect(), identities }
}

/// Writes or removes the files and the include. `shared` always says what
/// is there, also when this fails halfway.
fn sync(rt: &GitRuntime, wanted: &Wanted, shared: &mut Option<Shared>) -> Result<(), String> {
    let options = ExecOptions::default();
    let failure = |error: espalier_git::GitError| error.to_string();
    let Some(state) = shared else { return Ok(()) };
    if !wanted.is_on {
        espalier_git::update_shared_include(rt, &state.folder, &state.config, false, &options).map_err(failure)?;
        state.include_pending = true;
        espalier_git::remove_shared_identities(&state.folder).map_err(failure)?;
        *shared = None;
        return Ok(());
    }
    let mut routes = Vec::new();
    let mut files = Vec::new();
    for (path, id) in &wanted.routes {
        let known = || state.routes.iter().find(|(p, _)| p == path).map(|(_, common)| common.clone());
        if let Some(common) = espalier_git::common_git_directory(rt, path, &options).or_else(known) {
            routes.push((path.clone(), common.clone()));
            files.push((common, id.clone()));
        }
    }
    espalier_git::write_shared_identities(&state.folder, &wanted.identities, &files).map_err(failure)?;
    state.routes = routes;
    if state.include_pending {
        espalier_git::update_shared_include(rt, &state.folder, &state.config, true, &options).map_err(failure)?;
        state.include_pending = false;
    }
    Ok(())
}

impl MainWindow {
    /// Gives git the accounts' identities, and other git apps theirs, when
    /// the settings, the accounts, or the repositories changed.
    pub(crate) fn follow_identities(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else { return };
        let accounts = self.github.accounts.accounts().to_vec();
        let identities = refreshed(&self.store.preferences.identities, &accounts);
        if identities != self.store.preferences.identities {
            self.store.preferences.identities = identities;
            self.store.save();
        }
        let mut sources = Vec::new();
        if self.store.preferences.commits_as_accounts {
            for record in &self.store.repositories {
                sources.extend(source_of(record, &self.store.preferences.identities, &accounts).map(|s| (record.path.clone(), s)));
            }
        }
        if self.identities.applied.as_ref() != Some(&sources) {
            let shows_author = self.identities.applied.is_some() || !sources.is_empty();
            runtime.set_commit_identities(sources.clone());
            self.identities.applied = Some(sources);
            // The author the composer shows is git's answer.
            if shows_author {
                self.refresh(cx);
            }
        }

        let wanted = wanted(&self.store, &accounts);
        if self.identities.wanted.as_ref() == Some(&wanted) {
            return;
        }
        // Only turning it on adds the include, so one the user removed by
        // hand stays removed.
        if wanted.is_on && self.identities.was_shared == Some(false) {
            self.identities.adds_include = true;
        }
        self.identities.was_shared = Some(wanted.is_on);
        self.identities.wanted = Some(wanted);
        self.sync_shared_identities(cx);
    }

    pub(crate) fn sync_shared_identities(&mut self, cx: &mut Context<Self>) {
        let is_on = self.identities.wanted.as_ref().is_some_and(|w| w.is_on);
        if !is_on && self.store.shared_identities.is_none() && self.identities.sync.is_none() {
            self.identities.problem = None;
            return;
        }
        self.identities.is_stale = true;
        if self.identities.sync.is_some() {
            return;
        }
        self.identities.sync = Some(cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |this, _| {
                    if !std::mem::take(&mut this.identities.is_stale) {
                        this.identities.sync = None;
                        return None;
                    }
                    let adds = std::mem::take(&mut this.identities.adds_include);
                    Some((this.runtime.clone()?, this.identities.wanted.clone()?, this.store.shared_identities.clone(), adds))
                });
                let Ok(Some((runtime, wanted, shared, adds))) = next else { return };
                let folder = crate::store::data_dir().map(|d| d.join("commit-identities"));
                let rt = runtime.clone();
                let is_on = wanted.is_on;
                let prepared = cx.background_executor().spawn(async move {
                    let mut shared = match (shared, folder) {
                        (None, Some(folder)) if is_on => {
                            let home = std::env::var_os("USERPROFILE").map_or_else(|| PathBuf::from("C:\\"), PathBuf::from);
                            let config = espalier_git::global_config_path(&rt, &home, &ExecOptions::default()).map_err(|e| e.to_string())?;
                            Some(Shared { config, folder, include_pending: true, routes: Vec::new() })
                        }
                        (shared, _) => shared,
                    };
                    if let Some(shared) = shared.as_mut().filter(|_| adds) {
                        shared.include_pending = true;
                    }
                    Ok::<_, String>(shared)
                });
                let mut problem = None;
                match prepared.await {
                    Err(error) => problem = Some(error),
                    Ok(mut shared) => {
                        // Kept before anything is written, so it can always
                        // be found and removed.
                        if this.update(cx, |this, _| this.keep_shared(shared.clone())).is_err() {
                            return;
                        }
                        let written = cx.background_executor().spawn(async move {
                            let result = sync(&runtime, &wanted, &mut shared);
                            (shared, result)
                        });
                        let (shared, result) = written.await;
                        problem = result.err().or(problem);
                        let _ = this.update(cx, |this, _| this.keep_shared(shared));
                    }
                }
                let _ = this.update(cx, |this, cx| {
                    this.identities.problem = problem;
                    cx.notify();
                });
            }
        }));
    }

    fn keep_shared(&mut self, shared: Option<Shared>) {
        if self.store.shared_identities != shared {
            self.store.shared_identities = shared;
            self.store.save();
        }
    }

    /// The account's name and email for the open repository's commits, or
    /// why it has none, and "From @octo on GitHub.com".
    pub(crate) fn commit_identity(&self) -> Option<(&IdentitySource, String)> {
        let (_, source) = self.identities.applied.as_ref()?.iter().find(|(path, _)| crate::store::same_path(path, &self.repo.path))?;
        let key = self.identity_key()?;
        let (endpoint, login) = key.split_once("/users/")?;
        let login = self.store.preferences.identities.iter().find(|i| i.key == key).map_or(login, |i| &i.login);
        Some((source, format!("From @{login} on {}", host_of(endpoint))))
    }

    /// The key of the account the open repository commits as.
    pub(crate) fn identity_key(&self) -> Option<String> {
        self.identities.applied.as_ref()?.iter().find(|(path, _)| crate::store::same_path(path, &self.repo.path))?;
        account_of(self.store.record(&self.repo.path)?, self.github.accounts.accounts())
    }

    /// The login whose name and email the open repository commits with.
    pub(crate) fn commits_as(&self) -> Option<String> {
        self.identities.applied.as_ref()?.iter().find(|(path, _)| crate::store::same_path(path, &self.repo.path))?;
        account_of(self.store.record(&self.repo.path)?, self.github.accounts.accounts())?.rsplit('/').next().map(String::from)
    }

    /// The accounts Settings lists: those signed in to, then the signed-out
    /// ones repositories still use.
    fn listed_identities(&self) -> Vec<(AccountIdentity, Option<Account>)> {
        let all = &self.store.preferences.identities;
        let accounts = self.github.accounts.accounts();
        let mut listed: Vec<_> =
            accounts.iter().filter_map(|a| all.iter().find(|i| i.key == a.key()).map(|i| (i.clone(), Some(a.clone())))).collect();
        for identity in all {
            let is_used = self.store.repositories.iter().any(|r| r.account.as_ref() == Some(&identity.key));
            if is_used && !listed.iter().any(|(i, _)| i.key == identity.key) {
                listed.push((identity.clone(), None));
            }
        }
        listed
    }
}

/// The addresses to offer, and how each is listed.
pub(crate) fn email_choices(accounts: &[Account]) -> Vec<(String, String)> {
    let names_kind = accounts.iter().any(|a| is_dot_com(&a.endpoint)) && accounts.iter().any(|a| !is_dot_com(&a.endpoint));
    let mut choices: Vec<(String, String)> = Vec::new();
    for account in accounts {
        let is_dot_com = is_dot_com(&account.endpoint);
        for email in account.emails.iter().cloned().chain(is_dot_com.then(|| private_email(account))) {
            if !choices.iter().any(|(e, _)| e.eq_ignore_ascii_case(&email)) {
                let kind = if is_dot_com { "(GitHub.com)" } else { "(GitHub Enterprise)" };
                choices.push((email.clone(), if names_kind { format!("{email} {kind}") } else { email }));
            }
        }
    }
    choices
}

impl SettingsWindow {
    /// Makes the fields the listed accounts need, and shows in them what
    /// changed elsewhere.
    pub(crate) fn follow_identity_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let main = self.main.read(cx);
        let look = FieldLook::body(&main.theme);
        let listed = if main.store.preferences.commits_as_accounts { main.listed_identities() } else { Vec::new() };
        self.identities.retain(|key, _| listed.iter().any(|(i, _)| i.key == *key));
        for (identity, _) in listed {
            if self.identities.contains_key(&identity.key) {
                continue;
            }
            let fields = [("Name", &identity.name), ("name@example.com", &identity.email)].map(|(placeholder, text)| {
                let field = Self::new_field(placeholder, &look, window, cx);
                field.update(cx, |f, cx| f.set_text(text, cx));
                field
            });
            self.identities.insert(identity.key, fields);
        }
    }

    /// Saves an account's name or email. An empty one goes back to what it
    /// was, and a name git wouldn't take stays in the field, unsaved.
    pub(crate) fn commit_identity_field(&mut self, key: &str, is_email: bool, field: &Entity<TextField>, cx: &mut Context<Self>) {
        let Some(identity) = self.preferences(cx).identities.into_iter().find(|i| i.key == key) else { return };
        let typed = field.read(cx).text().to_string();
        let (current, value) = if is_email { (identity.email, typed.trim().to_string()) } else { (identity.name, typed.clone()) };
        let is_refused = if is_email { !email_is_valid(&value) } else { value.is_empty() };
        let value = if is_refused { current.clone() } else { value };
        if value != typed {
            field.update(cx, |f, cx| f.set_text(&value, cx));
        }
        if value != current && (is_email || name_problem(&value).is_none()) {
            let key = key.to_string();
            self.change(
                move |p| {
                    let Some(identity) = p.identities.iter_mut().find(|i| i.key == key) else { return };
                    if is_email {
                        (identity.email, identity.email_edited) = (value, true);
                    } else {
                        (identity.name, identity.name_edited) = (value, true);
                    }
                },
                cx,
            );
        }
        cx.notify();
    }

    /// The Author section: where commits get their name and email, then
    /// git's (`author`) or each account's.
    pub(crate) fn identity_rows(&self, t: &Theme, author: Vec<Div>, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        let d = &t.definition;
        let p = self.preferences(cx);
        let about = if p.commits_as_accounts {
            "Each repository commits with its account's name and email. Repositories without an account use your Git config."
        } else {
            "Commits use the name and email in your Git config."
        };
        let modes = [("Git Config", false), ("Each Account", true)];
        let segments = self.segments(t, "commit-as", p.commits_as_accounts, &modes, |this, on, cx| this.change(|p| p.commits_as_accounts = on, cx), cx);
        let mut rows = vec![self.row(t, "Commit as", Some(about), segments)];
        if !p.commits_as_accounts {
            rows.extend(author);
        } else {
            let about = "Terminal, editors, and other apps commit with each repository's account too, through an include Espalier adds to your global Git config.";
            rows.push(self.toggle_row(t, "Use in other Git apps", Some(about), p.shares_identities, |p, on| p.shares_identities = on, cx));
            let listed = self.main.read(cx).listed_identities();
            if listed.is_empty() {
                let note = "Sign in to a GitHub account in Settings \u{25B8} Accounts to give it a name and email.";
                rows.push(div().py(px(11.)).child(sans(div(), t, 12., 400).text_color(t.col(d.text2)).child(note)));
            }
            let shows_host = listed.iter().any(|(i, _)| i.endpoint != listed[0].0.endpoint);
            for (identity, account) in &listed {
                let Some([name, email]) = self.identities.get(&identity.key) else { continue };
                let mut heading = format!("@{}", identity.login);
                if shows_host {
                    heading += &format!(" on {}", host_of(&identity.endpoint));
                }
                if account.is_none() {
                    heading += ", signed out";
                }
                rows.push(sans(div(), t, text_style::BODY, 600).pt(px(12.)).pb(px(4.)).text_color(t.col(d.text2)).child(heading));
                let typed = name.read(cx).text().to_string();
                let problem = name_problem(&typed).filter(|_| !typed.is_empty());
                rows.extend(self.author_rows(t, [name, email], problem, account.as_slice(), false, window, cx));
            }
        }
        if let Some(problem) = self.main.read(cx).identities.problem.clone() {
            let again = self.button(t, "retry-identities", "Try Again").on_click(cx.listener(|this, _, _, cx| {
                this.main.update(cx, |main, cx| main.sync_shared_identities(cx));
            }));
            rows.push(self.message_row(t, true, problem, Some(again)));
        }
        rows
    }

    /// A name and an email: one of the accounts' addresses, or another.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn author_rows(
        &self,
        t: &Theme,
        [name, email]: [&Entity<TextField>; 2],
        name_problem: Option<&str>,
        accounts: &[Account],
        describes_email: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let d = &t.definition;
        let problem = name_problem.map(|p| self.message(t, true, p.to_string()));
        let choices = email_choices(accounts);
        let typed = email.read(cx).text().to_string();
        let id = email.entity_id();
        let is_other = self.other_emails.contains(&id);
        let listed = choices.iter().position(|(e, _)| !is_other && e.eq_ignore_ascii_case(&typed));
        let shows_field = choices.is_empty() || is_other || (listed.is_none() && !typed.is_empty());
        let mut control = div().flex().flex_col().items_end().gap(px(8.));
        if !choices.is_empty() {
            let has_none = listed.is_none() && !shows_field;
            let offset = usize::from(has_none);
            let titles = has_none.then(|| "None".to_string()).into_iter().chain(choices.iter().map(|(_, title)| title.clone())).chain(["Other".into()]);
            let titles: Vec<String> = titles.collect();
            let chosen = listed.map(|ix| ix + offset).unwrap_or(if shows_field { titles.len() - 1 } else { 0 });
            let field = email.clone();
            let emails: Vec<String> = choices.into_iter().map(|(e, _)| e).collect();
            let choose = std::rc::Rc::new(move |ix: usize, this: &mut Self, cx: &mut Context<Self>| {
                if let Some(email) = ix.checked_sub(offset).and_then(|ix| emails.get(ix)) {
                    this.other_emails.remove(&id);
                    field.update(cx, |f, cx| f.set_text(email, cx));
                    this.commit_field(&field, cx);
                } else if ix >= offset {
                    this.other_emails.insert(id);
                }
            });
            control = control.child(self.pop_up(t, ("author-email", id), CONTROL_WIDTH, titles, Some(chosen), choose, cx));
        }
        if shows_field {
            control = control.child(self.field(t, email, window, cx));
        }
        let attribution = (shows_field && !accounts.is_empty() && !typed.trim().is_empty()).then(|| {
            let matches = accounts.iter().any(|a| is_email_of(a, &typed));
            let whose = match accounts {
                [one] if is_dot_com(&one.endpoint) => "your GitHub account",
                [_] => "your GitHub Enterprise account",
                _ => "your GitHub.com or GitHub Enterprise accounts",
            };
            let (glyph, color, text) = if matches {
                (Icon::StatusClean, d.add, format!("This email address matches {whose}."))
            } else {
                (Icon::StatusWarning, d.modified, format!("This email address doesn't match {whose}. Your commits won't be attributed to you."))
            };
            div()
                .flex()
                .gap(px(6.))
                .child(div().pt(px(1.)).flex_shrink_0().child(icon(glyph, 13., t.col(color))))
                .child(sans(div().flex_1().min_w_0(), t, 12., 400).text_color(t.col(d.text2)).child(text))
                .into_any_element()
        });
        let about = if accounts.is_empty() { "Used for your commits." } else { "Used for your commits. Your GitHub accounts' addresses are offered." };
        vec![
            self.tall_row(t, "Name", None, self.field(t, name, window, cx), problem),
            self.tall_row(t, "Email", describes_email.then_some(about), control, attribution),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const API: &str = "https://api.github.com";

    fn account(login: &str) -> Account {
        serde_json::from_value(serde_json::json!({ "login": login, "endpoint": API, "id": 1, "name": "Ann", "emails": ["ann@x.com"] })).unwrap()
    }

    fn record(remote: &str, account: Option<&str>) -> RepositoryRecord {
        RepositoryRecord { path: "C:/r".into(), remote: Some(remote.into()), account: account.map(String::from), ..Default::default() }
    }

    #[test]
    fn a_profile_fills_in_only_what_was_not_edited() {
        let mut ann = account("ann");
        let mut all = refreshed(&[], &[ann.clone()]);
        assert_eq!((all[0].name.as_str(), all[0].email.as_str()), ("Ann", "1+ann@users.noreply.github.com"));
        (all[0].name, all[0].name_edited) = ("Annie".into(), true);
        (ann.name, ann.shows_email) = ("Ann B".into(), true);
        let all = refreshed(&all, &[ann]);
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].name.as_str(), all[0].email.as_str()), ("Annie", "ann@x.com"));
        // Signed out, it stays.
        assert_eq!(refreshed(&all, &[]), all);
    }

    #[test]
    fn a_repository_commits_as_its_account_or_not_at_all() {
        let ann = account("ann");
        let accounts = [ann.clone()];
        let mut all = refreshed(&[], &accounts);
        let source = |record: &RepositoryRecord, all: &[AccountIdentity], accounts: &[Account]| source_of(record, all, accounts);
        let (github, elsewhere) = ("https://github.com/ann/r.git", "https://example.com/ann/r.git");
        assert!(matches!(source(&record(github, None), &all, &accounts), Some(IdentitySource::Override { .. })));
        assert_eq!(source(&record(elsewhere, None), &all, &accounts), None);
        // None was chosen for it.
        assert_eq!(source(&record(github, Some("")), &all, &accounts), None);
        // The one chosen, wherever the remote is, and after it signs out.
        assert!(matches!(source(&record(elsewhere, Some(&ann.key())), &all, &[]), Some(IdentitySource::Override { .. })));
        // An account that was never signed in to here, or one with a name
        // git refuses: nothing is committed as somebody else.
        assert!(matches!(source(&record(github, Some("https://api.github.com/users/bo")), &all, &accounts), Some(IdentitySource::Unavailable(_))));
        all[0].name = "...".into();
        assert!(matches!(source(&record(github, None), &all, &accounts), Some(IdentitySource::Unavailable(_))));
    }
}
