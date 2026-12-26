// Which repositories use an account (AccountRepositoriesSheet.swift,
// RepositoryAccounts.swift): Settings ▸ Accounts' Repositories…, the Account
// submenu of a repository's menu, and signing out of an account that
// repositories are assigned to.

use crate::motion::Washed;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use espalier_git::parse_remote;
use espalier_github::Account;
use espalier_theme::text_style;
use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, SharedString};

use crate::branches::{Question, Sheet, SHEET_STANDARD_WIDTH};
use crate::changes::{checkbox, Check};
use crate::discarding::Confirmed;
use crate::menu::{MenuAction, MenuEntry};
use crate::store::{RepositoryRecord, Store};
use crate::style::{card_shadow, sans, ThemeExt};
use crate::views::MainWindow;

const LIST_HEIGHT: f32 = 240.;

/// The part of an account's key before its login.
const KEY_SEPARATOR: &str = "/users/";

/// "Repositories for @login".
#[derive(Clone)]
pub struct AccountRepositories {
    account: Account,
    choices: Vec<Choice>,
    selected: HashSet<PathBuf>,
    /// The ones that use the account now.
    assigned: HashSet<PathBuf>,
}

/// A repository on an account's server.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    path: PathBuf,
    full_name: String,
    /// The key of the account it uses.
    account: Option<String>,
}

/// The server a remote is on; SSH over the HTTPS port has a host of its own.
pub(crate) fn host_of_remote(hostname: &str) -> String {
    let host = hostname.to_lowercase();
    if matches!(host.as_str(), "ssh.github.com" | "ssh.github.com:443") { "github.com".into() } else { host }
}

/// Where a repository is on GitHub: its host and owner. None when it's
/// elsewhere, or on a server no account is on.
pub(crate) fn github_place(record: &RepositoryRecord, accounts: &[Account]) -> Option<(String, String)> {
    let remote = parse_remote(record.remote.as_deref()?)?;
    let host = host_of_remote(&remote.hostname);
    let is_github = espalier_github::is_github_host(&host) || accounts.iter().any(|a| a.host().eq_ignore_ascii_case(&host));
    is_github.then_some((host, remote.owner))
}

pub(crate) fn login_of_key(key: &str) -> &str {
    key.rsplit_once(KEY_SEPARATOR).map_or(key, |(_, login)| login)
}

/// The hosts with more than one account, signed in or chosen for a
/// repository.
pub(crate) fn hosts_with_several_accounts(records: &[RepositoryRecord], accounts: &[Account]) -> HashSet<String> {
    let mut logins: HashMap<String, HashSet<String>> = HashMap::new();
    for account in accounts {
        logins.entry(account.host().to_lowercase()).or_default().insert(account.login.to_lowercase());
    }
    for record in records {
        let Some(key) = record.account.as_deref().filter(|k| !k.is_empty()) else { continue };
        if let Some((host, _)) = github_place(record, accounts) {
            logins.entry(host).or_default().insert(login_of_key(key).to_lowercase());
        }
    }
    logins.into_iter().filter(|(_, l)| l.len() > 1).map(|(host, _)| host).collect()
}

/// The repositories on an account's server, by name.
fn choices(store: &Store, account: &Account, accounts: &[Account]) -> Vec<Choice> {
    let host = account.host().to_lowercase();
    let mut choices: Vec<(String, Choice)> = store
        .repositories
        .iter()
        .filter_map(|record| {
            let remote = parse_remote(record.remote.as_deref()?)?;
            if host_of_remote(&remote.hostname) != host {
                return None;
            }
            let choice = Choice {
                path: record.path.clone(),
                full_name: format!("{}/{}", remote.owner, remote.name),
                account: crate::commit_identities::account_of(record, accounts),
            };
            Some((store.display_name(&record.path).to_lowercase(), choice))
        })
        .collect();
    choices.sort_by(|a, b| a.0.cmp(&b.0));
    choices.into_iter().map(|(_, choice)| choice).collect()
}

/// How many repositories an account was chosen for.
fn assigned_count(store: &Store, key: &str) -> usize {
    store.repositories.iter().filter(|r| r.account.as_deref() == Some(key)).count()
}

/// Assigns the account to the selected repositories, and leaves the others
/// that used it without one. The rest keep theirs.
fn assign(store: &mut Store, choices: &[Choice], selected: &HashSet<PathBuf>, key: &str) {
    for choice in choices {
        let Some(record) = store.record_mut(&choice.path) else { continue };
        if selected.contains(&choice.path) {
            record.account = Some(key.to_string());
        } else if choice.account.as_deref() == Some(key) {
            record.account = Some(String::new());
        }
    }
}

impl MainWindow {
    pub(crate) fn open_account_repositories(&mut self, key: &str, cx: &mut Context<Self>) {
        let accounts = self.github.accounts.accounts();
        let Some(account) = accounts.iter().find(|a| a.key() == key).cloned() else { return };
        let choices = choices(&self.store, &account, accounts);
        let assigned: HashSet<PathBuf> = choices.iter().filter(|c| c.account.as_deref() == Some(key)).map(|c| c.path.clone()).collect();
        self.repo.sheet = Some(Sheet::AccountRepositories(Box::new(AccountRepositories { account, choices, selected: assigned.clone(), assigned })));
        cx.notify();
    }

    /// Asks which repositories use an account that just signed in, once its
    /// sheet closes: those without an account are checked. An account that
    /// was chosen for some already, or with none on its server, isn't asked
    /// about.
    pub(crate) fn offer_repositories(&mut self, key: &str) {
        let accounts = self.github.accounts.accounts();
        let Some(account) = accounts.iter().find(|a| a.key() == key).cloned() else { return };
        if assigned_count(&self.store, key) > 0 || self.repo.sheet_behind.is_some() {
            return;
        }
        let choices = choices(&self.store, &account, accounts);
        if choices.is_empty() {
            return;
        }
        let selected = choices.iter().filter(|c| c.account.as_deref().is_none_or(|k| k == key)).map(|c| c.path.clone()).collect();
        self.repo.sheet_behind = Some(Sheet::AccountRepositories(Box::new(AccountRepositories { account, choices, selected, assigned: HashSet::new() })));
    }

    pub(crate) fn save_account_repositories(&mut self, sheet: Box<AccountRepositories>, cx: &mut Context<Self>) {
        let key = sheet.account.key();
        assign(&mut self.store, &sheet.choices, &sheet.selected, &key);
        self.repository_accounts_changed(cx);
    }

    fn repository_accounts_changed(&mut self, cx: &mut Context<Self>) {
        self.store.save();
        self.github.accounts_changed();
        cx.notify();
    }

    pub(crate) fn set_repository_account(&mut self, path: &Path, key: String, cx: &mut Context<Self>) {
        if let Some(record) = self.store.record_mut(path) {
            record.account = Some(key);
            self.repository_accounts_changed(cx);
        }
    }

    /// The Account submenu: the accounts on the repository's server, its
    /// own checked, and its own when it's signed out. None when there's
    /// nothing to choose between.
    pub(crate) fn account_submenu(&self, path: &Path) -> Option<MenuEntry> {
        let accounts = self.github.accounts.accounts();
        let record = self.store.record(path)?;
        let (host, _) = github_place(record, accounts)?;
        let assigned = crate::commit_identities::account_of(record, accounts);
        let eligible: Vec<&Account> = accounts.iter().filter(|a| a.host().eq_ignore_ascii_case(&host)).collect();
        let signed_out = assigned.as_ref().filter(|key| !eligible.iter().any(|a| a.key() == **key));
        let count = eligible.len() + usize::from(signed_out.is_some());
        if count == 0 || (assigned.is_some() && count == 1) {
            return None;
        }
        let choose = |key: String| MenuAction::SetRepositoryAccount(path.to_path_buf(), key);
        let signed_out = signed_out.map(|key| MenuEntry::disabled(format!("@{} (Signed Out)", login_of_key(key)), choose(key.clone())));
        let entries = eligible.iter().map(|a| MenuEntry::choice(&format!("@{}", a.login), "", assigned.as_deref() == Some(&a.key()), choose(a.key())));
        Some(MenuEntry::Submenu { label: "Account".into(), entries: signed_out.into_iter().chain(entries).collect() })
    }

    // MARK: Signing out

    /// Signs out, asking first about the repositories assigned to the
    /// account.
    pub(crate) fn request_sign_out(&mut self, key: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let count = assigned_count(&self.store, key);
        let github = &self.github.accounts;
        let account = github.accounts().iter().chain(github.unreadable()).find(|a| a.key() == key);
        let Some(account) = account.filter(|_| count > 0) else { return self.sign_out(key, cx) };
        let login = account.login.clone();
        let host = account.host();
        let server = if host.eq_ignore_ascii_case("github.com") { "GitHub.com".to_string() } else { host };
        let assigned = if count == 1 { "1 repository is".to_string() } else { format!("{count} repositories are") };
        self.ask(
            Question {
                title: format!("Sign Out of @{login}?"),
                message: format!("{assigned} assigned to @{login} on {server}. They'll use it again when you sign back in, unless you clear their assignments."),
                button: "Sign Out".into(),
                action: Confirmed::SignOut { key: key.to_string(), clears_assignments: false },
            },
            cx,
        );
        Ok(())
    }

    pub(crate) fn sign_out_now(&mut self, key: &str, clears_assignments: bool, cx: &mut Context<Self>) {
        if let Err(message) = self.sign_out(key, cx) {
            self.repo.notice = Some(crate::branches::Notice::error(message));
            return;
        }
        if clears_assignments {
            for record in &mut self.store.repositories {
                if record.account.as_deref() == Some(key) {
                    record.account = Some(String::new());
                }
            }
            self.repository_accounts_changed(cx);
        }
    }

    // MARK: Drawing

    pub(crate) fn account_repositories_layer(&self, sheet: &AccountRepositories, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let login = &sheet.account.login;
        let host = sheet.account.host();
        let host = if host.eq_ignore_ascii_case("github.com") { "GitHub.com".to_string() } else { host };
        let title = format!("Repositories for @{login}");
        if sheet.choices.is_empty() {
            let message = format!("None of your repositories are on {host}.");
            return self.modal_card(title, Some(message), SHEET_STANDARD_WIDTH, None, None, Some("Close".into()), true, cx.listener(|this, _, _, cx| this.cancel_sheet(cx)), cx);
        }
        let own = sheet.account.key();
        let rows = sheet.choices.iter().map(|choice| {
            let is_on = sheet.selected.contains(&choice.path);
            let other = choice.account.as_deref().filter(|key| *key != own).map(|key| format!("@{}", login_of_key(key)));
            let path = choice.path.clone();
            div()
                .id(SharedString::from(format!("account-repository:{}", choice.path.display())))
                .flex_shrink_0()
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer().row_wash(self.hover_color())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Sheet::AccountRepositories(sheet)) = &mut this.repo.sheet {
                        if !sheet.selected.remove(&path) {
                            sheet.selected.insert(path.clone());
                        }
                    }
                    cx.notify();
                }))
                .child(checkbox(&t, if is_on { Check::On } else { Check::Off }, true))
                .child(sans(div().flex_1().min_w_0().truncate(), &t, text_style::BODY, 400).text_color(t.col(d.text)).child(choice.full_name.clone()))
                .children(other.map(|o| sans(div().flex_shrink_0(), &t, 12., 400).text_color(t.col(d.text3)).child(o)))
        });
        let list = div()
            .rounded(px(d.radii.card))
            .bg(t.col(d.quiet))
            .shadow(card_shadow(&t))
            .border_1()
            .border_color(t.col(d.line))
            .overflow_hidden()
            .child(div().id("account-repositories").h(px(LIST_HEIGHT)).py(px(4.)).overflow_y_scroll().flex().flex_col().children(rows));
        self.modal_card(
            title,
            Some(format!("Choose the repositories that use @{login} on {host}. Unchecking one that uses it leaves it without an account.")),
            SHEET_STANDARD_WIDTH,
            Some(list),
            Some("Cancel".into()),
            Some("Save".into()),
            sheet.can_save(),
            cx.listener(|this, _, _, cx| this.confirm_sheet(cx)),
            cx,
        )
    }
}

impl AccountRepositories {
    pub(crate) fn can_save(&self) -> bool {
        self.selected != self.assigned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(login: &str) -> Account {
        serde_json::from_value(serde_json::json!({ "login": login, "endpoint": espalier_github::Endpoint::dot_com().api, "id": 1, "name": "", "emails": [] })).unwrap()
    }

    fn store(records: &[(&str, &str, Option<&str>)]) -> Store {
        let repositories = records
            .iter()
            .map(|(name, remote, key)| RepositoryRecord {
                path: PathBuf::from(format!("C:\\work\\{name}")),
                remote: Some(remote.to_string()),
                account: key.map(String::from),
                ..Default::default()
            })
            .collect();
        Store { repositories, ..Default::default() }
    }

    #[test]
    fn assigning_changes_only_the_accounts_own_repositories() {
        let (amal, kim) = (account("amal"), account("kim"));
        let accounts = [amal.clone(), kim.clone()];
        let mut store = store(&[
            ("zed", "https://github.com/o/zed.git", Some(&amal.key())),
            ("api", "git@github.com:o/api.git", Some(&kim.key())),
            ("cli", "ssh://git@ssh.github.com:443/o/cli.git", Some("")),
            ("web", "https://git.example.com/o/web.git", Some(&amal.key())),
        ]);
        let listed = choices(&store, &amal, &accounts);
        assert_eq!(listed.iter().map(|c| c.full_name.as_str()).collect::<Vec<_>>(), ["o/api", "o/cli", "o/zed"]);
        let selected = HashSet::from([listed[1].path.clone()]);
        assign(&mut store, &listed, &selected, &amal.key());
        let keys: Vec<_> = store.repositories.iter().map(|r| r.account.clone().unwrap()).collect();
        assert_eq!(keys, [String::new(), kim.key(), amal.key(), amal.key()]);
    }

    #[test]
    fn a_host_has_several_accounts_with_a_signed_out_one() {
        let amal = account("amal");
        let one = store(&[("zed", "https://github.com/o/zed.git", Some(&amal.key().to_uppercase().replace("/USERS/", "/users/")))]);
        assert!(hosts_with_several_accounts(&one.repositories, std::slice::from_ref(&amal)).is_empty());
        let two = store(&[("zed", "https://github.com/o/zed.git", Some(&account("kim").key()))]);
        assert_eq!(hosts_with_several_accounts(&two.repositories, &[amal]), HashSet::from(["github.com".to_string()]));
    }
}
