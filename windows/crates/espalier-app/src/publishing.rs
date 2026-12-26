// Publish Repository: makes the repository on GitHub, for the account or
// one of its organizations, and pushes to it (PublishRepositorySheet.swift,
// PublishOperations.swift).

use crate::motion::Washed;
use std::path::PathBuf;

use espalier_git::{sanitized_repository_name, ExecOptions, GitRuntime};
use espalier_github::{Account, Api, NewRepository};
use espalier_theme::text_style;
use gpui::{div, prelude::*, px, AnyElement, Context, Entity, Focusable};

use crate::branches::{Notice, Sheet};
use crate::changes::{checkbox, Check};
use crate::icons::Icon;
use crate::menu::{MenuAction, MenuEntry};
use crate::repository_settings::{described, RepositoryChoice};
use crate::style::{sans, ThemeExt};
use crate::text_field::TextField;
use crate::views::MainWindow;

#[derive(Clone)]
pub struct PublishSheet {
    path: PathBuf,
    name: Entity<TextField>,
    description: Entity<TextField>,
    is_private: bool,
    account: Option<String>,
    organizations: Vec<String>,
    organization: Option<String>,
    problem: Option<String>,
    pub(crate) is_publishing: bool,
}

impl PublishSheet {
    pub(crate) fn can_publish(&self, cx: &gpui::App) -> bool {
        self.account.is_some() && !self.is_publishing && !sanitized_repository_name(self.name.read(cx).text().trim()).is_empty()
    }
}

/// What came of publishing once GitHub was asked.
enum Published {
    /// Nothing was made.
    Refused(String),
    /// It's on GitHub; what went wrong after, if anything did.
    Created(Option<String>),
}

/// The branches to push: the default one first when it isn't the current.
fn branches_to_push(current: Option<&str>, default: Option<&str>) -> Vec<String> {
    let Some(current) = current else { return Vec::new() };
    default.filter(|d| *d != current).into_iter().chain([current]).map(String::from).collect()
}

fn publish(runtime: &GitRuntime, path: &std::path::Path, account: &Account, transport: &dyn espalier_github::Transport, new: &NewRepository, branches: &[String], tags: &[String]) -> Published {
    let options = ExecOptions::default();
    // Adding origin after GitHub made the repository would fail.
    match espalier_git::remote_urls(runtime, path, &options) {
        Ok(remotes) if remotes.iter().any(|(name, _)| name == "origin") => return Published::Refused("The repository already has a remote named origin.".into()),
        Ok(_) => {}
        Err(error) => return Published::Refused(described(&error)),
    }
    let api = Api { endpoint: &account.endpoint, token: &account.token, transport };
    let created = match api.create_repository(new) {
        Ok(created) => created,
        Err(message) => return Published::Refused(message),
    };
    let after = || {
        espalier_git::add_remote(runtime, path, "origin", &created.clone_url, &options).map_err(|e| format!("Couldn't add it as origin: {}", described(&e)))?;
        for (ix, branch) in branches.iter().enumerate() {
            // The tags go along with the first.
            let tags = if ix == 0 { tags.to_vec() } else { Vec::new() };
            let request = espalier_git::PushRequest { remote: "origin".into(), branch: branch.clone(), tags, ..Default::default() };
            espalier_git::push_all(runtime, path, &request, &options)
                .map_err(|e| format!("Couldn't push {branch}: {}", espalier_git::describe_error(&e)))?;
        }
        Ok::<_, String>(())
    };
    Published::Created(after().err().map(|why| format!("{} was created on GitHub. {why}", created.name)))
}

impl MainWindow {
    pub(crate) fn can_publish_repository(&self) -> bool {
        self.repo.busy.is_none() && self.repo.snapshot.as_ref().is_ok_and(|s| s.remotes.is_empty())
    }

    pub(crate) fn open_publish_sheet(&mut self, cx: &mut Context<Self>) {
        if !self.can_publish_repository() {
            return;
        }
        self.popover = None;
        let Some(runtime) = &self.runtime else { return };
        let description = espalier_git::repository_description(runtime, &self.repo.path, &ExecOptions::default());
        let name = self.plain_field("Name", &crate::home::repository_name(&self.repo.path), cx);
        self.pending_focus = Some(name.focus_handle(cx));
        self.repo.sheet = Some(Sheet::Publish(Box::new(PublishSheet {
            path: self.repo.path.clone(),
            name,
            description: self.plain_field("Description", &description, cx),
            is_private: true,
            account: None,
            organizations: Vec::new(),
            organization: None,
            problem: None,
            is_publishing: false,
        })));
        self.settle_publish_account(cx);
        cx.notify();
    }

    /// Picks the repository's own account, or the only one there is, while
    /// none is picked.
    pub(crate) fn settle_publish_account(&mut self, cx: &mut Context<Self>) {
        let accounts = self.github.accounts.accounts();
        let assigned = self.store.record(&self.repo.path).and_then(|r| r.account.clone());
        let assigned = accounts.iter().map(Account::key).find(|k| Some(k) == assigned.as_ref());
        let only = (accounts.len() == 1).then(|| accounts[0].key());
        match &mut self.repo.sheet {
            Some(Sheet::Publish(sheet)) if sheet.account.is_none() => sheet.account = assigned.or(only),
            _ => return,
        }
        self.load_organizations(cx);
    }

    fn publish_account(&self) -> Option<Account> {
        let Some(Sheet::Publish(sheet)) = &self.repo.sheet else { return None };
        self.github.accounts.accounts().iter().find(|a| Some(a.key()) == sheet.account).cloned()
    }

    fn load_organizations(&mut self, cx: &mut Context<Self>) {
        let Some(account) = self.publish_account() else { return };
        let transport = self.github.transport.clone();
        let key = account.key();
        let task = cx.background_executor().spawn(async move { Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport }.organizations() });
        cx.spawn(async move |this, cx| {
            let organizations = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(Sheet::Publish(sheet)) = &mut this.repo.sheet {
                    if sheet.account.as_ref() == Some(&key) {
                        sheet.organizations = organizations;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn choose_in_publish(&mut self, choice: RepositoryChoice, cx: &mut Context<Self>) {
        let Some(Sheet::Publish(sheet)) = &mut self.repo.sheet else { return };
        if sheet.is_publishing {
            return;
        }
        match choice {
            RepositoryChoice::PublishAccount(account) if account != sheet.account => {
                sheet.account = account;
                sheet.organization = None;
                sheet.organizations.clear();
                self.load_organizations(cx);
            }
            RepositoryChoice::Organization(organization) => sheet.organization = organization,
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn publish_repository_now(&mut self, mut sheet: Box<PublishSheet>, cx: &mut Context<Self>) {
        self.repo.sheet = Some(Sheet::Publish(sheet));
        let account = self.publish_account();
        let Some(Sheet::Publish(taken)) = self.repo.sheet.take() else { return };
        sheet = taken;
        let (Some(account), Some(runtime), true, Ok(s)) = (account, self.runtime.clone(), self.repo.busy.is_none(), &self.repo.snapshot) else {
            self.repo.sheet = Some(Sheet::Publish(sheet));
            return;
        };
        let new = NewRepository {
            name: sanitized_repository_name(sheet.name.read(cx).text().trim()),
            description: sheet.description.read(cx).text().trim().to_string(),
            is_private: sheet.is_private,
            organization: sheet.organization.clone(),
        };
        let default = s.default_ref.as_deref().and_then(|r| r.strip_prefix("refs/heads/"));
        // Nothing to push before the first commit, or from a detached HEAD.
        let branches = branches_to_push(s.status.current_branch.as_deref().filter(|_| s.status.current_tip.is_some()), default);
        let tags = self.tags_to_push().to_vec();
        let (path, transport, key) = (sheet.path.clone(), self.github.transport.clone(), account.key());
        self.repo.busy = Some(format!("Publishing {}", new.name));
        sheet.is_publishing = true;
        sheet.problem = None;
        self.repo.sheet = Some(Sheet::Publish(sheet));
        let task = self.locked(path.clone(), cx, {
            let (path, tags) = (path.clone(), tags.clone());
            move || publish(&runtime, &path, &account, &*transport, &new, &branches, &tags)
        });
        cx.spawn(async move |this, cx| {
            let published = task.await;
            let _ = this.update(cx, |this, cx| this.in_repository(&path, cx, |this, cx| {
                this.repo.busy = None;
                match published {
                    Published::Refused(message) => {
                        if let Some(Sheet::Publish(sheet)) = &mut this.repo.sheet {
                            sheet.is_publishing = false;
                            sheet.problem = Some(message);
                        }
                    }
                    Published::Created(problem) => {
                        this.repo.sheet = None;
                        if let Some(record) = this.store.record_mut(&path) {
                            record.account = Some(key);
                            this.store.save();
                        }
                        if problem.is_none() {
                            this.unqueue_tags(&path, &tags);
                        }
                        this.repo.notice = problem.map(|message| Notice::error(message));
                        this.github.accounts_changed();
                    }
                }
                this.reload(cx);
                cx.notify();
            }));
        })
        .detach();
        cx.notify();
    }

    /// Signs in over the sheet, which comes back after.
    fn sign_in_from_sheet(&mut self, enterprise: bool, cx: &mut Context<Self>) {
        self.repo.sheet_behind = self.repo.sheet.take();
        self.open_sign_in(enterprise, None, cx);
    }

    /// What a sheet that needs an account shows without one.
    pub(crate) fn sign_in_call(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let actions = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(self.small_button("sheet-sign-in", "Sign In…").on_click(cx.listener(|this, _, _, cx| this.sign_in_from_sheet(false, cx))))
            .child(
                sans(div(), &t, text_style::BODY, 500)
                    .id("sheet-sign-in-enterprise")
                    .cursor_pointer().dims()
                    .text_color(t.col(t.definition.palette.accent))
                    .on_click(cx.listener(|this, _, _, cx| this.sign_in_from_sheet(true, cx)))
                    .child("Sign In to GitHub Enterprise…"),
            );
        self.sheet_call(Icon::Accounts, "Sign in to your GitHub account to access your repositories.", actions)
    }

    pub(crate) fn publish_layer(&self, sheet: &PublishSheet, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let accounts = self.github.accounts.accounts();
        if accounts.is_empty() {
            let content = self.sign_in_call(cx);
            return self.modal_card("Publish Repository".into(), None, crate::branches::SHEET_STANDARD_WIDTH, Some(content), Some("Cancel".into()), None, false, |_, _, _| {}, cx);
        }
        let account = accounts.iter().find(|a| Some(a.key()) == sheet.account);
        let title = account.map_or("Choose an Account…".into(), |a| format!("@{}", a.login));
        let entries: Vec<MenuEntry> = self.account_choices(accounts, sheet.account.as_deref(), RepositoryChoice::PublishAccount).into_iter().skip(1).collect();
        let typed = sheet.name.read(cx).text().trim().to_string();
        let sanitized = sanitized_repository_name(&typed);
        let organizations: Vec<MenuEntry> = if sheet.organizations.is_empty() {
            Vec::new()
        } else {
            std::iter::once(None)
                .chain(sheet.organizations.iter().map(Some))
                .map(|o| {
                    let action = MenuAction::ChooseInRepositorySheet(RepositoryChoice::Organization(o.cloned()));
                    MenuEntry::choice(o.map_or("None", String::as_str), "", o == sheet.organization.as_ref(), action)
                })
                .collect()
        };
        let private = div()
            .id("publish-private")
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer().dims()
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(Sheet::Publish(sheet)) = &mut this.repo.sheet {
                    sheet.is_private = !sheet.is_private;
                }
                cx.notify();
            }))
            .child(checkbox(&t, if sheet.is_private { Check::On } else { Check::Off }, true))
            .child(sans(div(), &t, text_style::BODY, 400).child("Keep this code private"));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(sheet.is_publishing, |c| c.opacity(0.6))
            .child(self.form_row("Account", self.sheet_pop_up("publish-account", title, entries, cx)))
            .child(self.form_row("Name", self.capsule_field(&sheet.name)))
            .when(!typed.is_empty() && sanitized != typed, |c| {
                c.child(self.form_row("", self.icon_line(Icon::StatusWarning, d.modified, d.text2, format!("Will be created as {sanitized}"))))
            })
            .child(self.form_row("Description", self.capsule_field(&sheet.description)))
            .child(self.form_row("", private))
            .child(self.form_row("Organization", self.sheet_pop_up("publish-organization", sheet.organization.clone().unwrap_or("None".into()), organizations, cx)))
            .children(sheet.problem.as_ref().map(|p| self.icon_line(Icon::Failed, d.delete, d.delete, p.clone())));
        let confirm = cx.listener(|this, _, _, cx| this.confirm_sheet(cx));
        self.modal_card(
            "Publish Repository".into(),
            None,
            crate::branches::SHEET_STANDARD_WIDTH,
            Some(content),
            Some("Cancel".into()),
            Some("Publish Repository".into()),
            sheet.can_publish(cx),
            confirm,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use espalier_github::{Request, Response, Transport, TransportError};

    use super::*;

    struct Answers(Mutex<Vec<(u16, String)>>);

    impl Transport for Answers {
        fn send(&self, _: Request) -> Result<Response, TransportError> {
            let (status, body) = self.0.lock().unwrap().pop().expect("GitHub was asked once too often");
            Ok(Response { status, body: body.into_bytes(), ..Default::default() })
        }
    }

    fn account() -> Account {
        Account {
            login: "octo".into(),
            endpoint: "https://api.github.com".into(),
            token: "tok".into(),
            emails: vec![],
            shows_email: false,
            avatar_url: String::new(),
            id: 1,
            name: String::new(),
            client_id: None,
            token_expires_at: None,
            plan: None,
        }
    }

    #[test]
    fn publishing_makes_origin_and_pushes_or_changes_nothing() {
        let runtime = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let home = tempfile::tempdir().unwrap();
        let (path, server) = (home.path().join("repo"), home.path().join("server.git"));
        std::fs::create_dir(&path).unwrap();
        let options = ExecOptions::default();
        let git = |args: &[&str]| runtime.git(args, &path, "test", &options).unwrap().stdout_text().trim().to_string();
        git(&["init", "-b", "main"]);
        git(&["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "--allow-empty", "-m", "one"]);
        git(&["switch", "-c", "tides"]);
        git(&["init", "--bare", server.to_str().unwrap()]);
        let new = NewRepository { name: "repo".into(), description: String::new(), is_private: true, organization: None };
        let branches = branches_to_push(Some("tides"), Some("main"));
        let answer = |status, body: String| Answers(Mutex::new(vec![(status, body)]));

        let refused = publish(&runtime, &path, &account(), &answer(422, r#"{"message":"No"}"#.into()), &new, &branches, &[]);
        assert!(matches!(refused, Published::Refused(why) if why == "No"));
        assert_eq!(git(&["remote"]), "");

        let url = server.to_str().unwrap().replace('\\', "/");
        let body = format!(r#"{{"name":"repo","owner":{{"login":"octo"}},"html_url":"https://github.com/octo/repo","clone_url":"{url}"}}"#);
        let made = publish(&runtime, &path, &account(), &answer(201, body), &new, &branches, &[]);
        assert!(matches!(made, Published::Created(None)));
        assert_eq!(git(&["for-each-ref", "--format=%(refname:short) %(upstream:short)", "refs/heads"]), "main origin/main\ntides origin/tides");

        // With an origin already, GitHub isn't asked.
        let again = publish(&runtime, &path, &account(), &Answers(Mutex::new(vec![])), &new, &branches, &[]);
        assert!(matches!(again, Published::Refused(_)));
    }

    #[test]
    fn nothing_is_pushed_without_a_branch() {
        assert!(branches_to_push(None, Some("main")).is_empty());
        assert_eq!(branches_to_push(Some("main"), Some("main")), ["main"]);
    }
}
