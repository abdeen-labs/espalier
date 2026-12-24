// Opens what another program or a second start asks for
// (AppModel+ExternalActions.swift): folders join the list, and a link
// selects its repository or offers to clone it, then checks out the branch
// or pull request it names once the user agrees, and shows its file.
// Requests wait for the sheet in front to close.

use espalier_git::{parse_remote, urls_match};
use espalier_github::{Api, PullRequest};
use gpui::{Context, Window};

use crate::branches::{Notice, Question, Sheet};
use crate::discarding::Confirmed;
use crate::github::link_of;
use crate::links::{file_within, RepositoryLink, Request};
use crate::views::MainWindow;

/// A link on its way, with its pull request once GitHub gave it.
#[derive(Clone, Debug)]
pub struct PendingLink {
    pub link: RepositoryLink,
    pub pull: Option<PullRequest>,
}

impl MainWindow {
    /// Takes what later starts ask for, for as long as the window is open.
    pub(crate) fn follow_requests(&mut self, requests: async_channel::Receiver<String>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(text) = requests.recv().await {
                let taken = this.update_in(cx, |this, window, cx| {
                    if !crate::is_test_run() {
                        window.activate_window();
                    }
                    this.requests.push_back(Request::parse(&text));
                    cx.notify();
                });
                if taken.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Opens the next request, once nothing is in front of it.
    pub(crate) fn open_next_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if (self.requests.is_empty() && self.ready_link.is_none()) || self.repo.sheet.is_some() || self.shows_prompt() || self.repo.notice.as_ref().is_some_and(|n| n.is_error()) || self.repo.busy.is_some() || self.repo.ai_conflicts.is_shown() {
            return;
        }
        cx.notify();
        if let Some(link) = self.ready_link.take() {
            return self.open_link(link, window, cx);
        }
        let Some(request) = self.requests.pop_front() else { return };
        match request {
            Request::Show => {}
            Request::Folder(path) => self.add_paths(&[path], cx),
            Request::Unknown(link) if crate::integration::pass_on(&link, &self.store.preferences.previous_link_apps) => {}
            Request::Unknown(link) => self.repo.notice = Some(Notice::error(format!("Espalier can't open this link: {link}"))),
            Request::Repository(link) if link.pull_request.is_some() => self.find_linked_pull_request(link, cx),
            Request::Repository(link) => self.open_link(PendingLink { link, pull: None }, window, cx),
        }
    }

    /// Asks GitHub for the pull request a link names, then opens it.
    fn find_linked_pull_request(&mut self, link: RepositoryLink, cx: &mut Context<Self>) {
        let Some(number) = link.pull_request else { return };
        let host = parse_remote(&link.url).map_or_else(|| link.url.clone(), |r| r.hostname);
        let found = link_of(&link.url, self.github.accounts.accounts());
        let Some((account, target)) = found.and_then(|l| Some((l.account?, l.target))) else {
            self.repo.notice = Some(Notice::error(format!("Sign in to {host} to check out this pull request.")));
            return;
        };
        let transport = self.github.transport.clone();
        let task = cx.background_executor().spawn(async move {
            Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport }.pull_request(&target.0, &target.1, number)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(pull) => this.ready_link = Some(PendingLink { link, pull: Some(pull) }),
                    Err(error) => this.repo.notice = Some(Notice::error(error.to_string())),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Selects a link's repository, or offers to clone it.
    fn open_link(&mut self, pending: PendingLink, window: &mut Window, cx: &mut Context<Self>) {
        let mut urls: Vec<&str> = Vec::new();
        if let Some(pull) = &pending.pull {
            urls.extend([&pull.head, &pull.base].into_iter().filter_map(|r| r.repo.as_ref()).map(|r| r.clone_url.as_str()));
        }
        urls.push(&pending.link.url);
        // The one that's open comes first, then the list's order.
        let known = |url: &str| {
            let is_match = |path: &std::path::Path| self.store.record(path).and_then(|r| r.remote.as_deref()).is_some_and(|remote| urls_match(remote, url));
            if is_match(&self.repo.path) {
                return Some(self.repo.path.clone());
            }
            self.store.repositories.iter().map(|r| r.path.clone()).find(|path| path.exists() && is_match(path))
        };
        match urls.into_iter().find_map(known) {
            Some(path) => {
                self.switch_to(path, cx);
                self.continue_link(pending, cx);
            }
            None => {
                self.open_clone_sheet(Some(pending.link.url.clone()), window, cx);
                if let Some(Sheet::CloneRepository(sheet)) = &mut self.repo.sheet {
                    sheet.link = Some(pending);
                }
            }
        }
    }

    /// Goes on with a link in its repository, which the window shows. Any
    /// web page can open a link, so nothing is fetched or checked out until
    /// the user agrees.
    pub(crate) fn continue_link(&mut self, pending: PendingLink, cx: &mut Context<Self>) {
        let PendingLink { link, pull } = pending;
        let repository = self.store.display_name(&self.repo.path);
        if let Some(file) = link.file.as_deref().and_then(|file| file_within(&self.repo.path, file)) {
            let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{}", file.display())).spawn();
        }
        let current = self.repo.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone());
        if let Some(pull) = pull {
            let mut message = format!("Check out the pull request #{} \u{201C}{}\u{201D} in {repository}?", pull.number, pull.title);
            if let Some(repo) = &pull.head.repo {
                let remotes = self.runtime.as_ref().and_then(|rt| espalier_git::remote_urls(rt, &self.repo.path, &Default::default()).ok()).unwrap_or_default();
                let is_known = remotes.iter().any(|(_, url)| urls_match(url, &repo.clone_url));
                if !is_known {
                    message.push_str(&format!("\n\nThis adds the remote {}{} ({}).", espalier_git::FORK_REMOTE_PREFIX, repo.owner.login, repo.clone_url));
                }
            }
            let question = Question { title: "Check Out Pull Request?".into(), message, button: "Check Out".into(), action: Confirmed::CheckOutLinkedPull(Box::new(pull)) };
            self.ask(question, cx);
        } else if let Some(branch) = link.branch.filter(|b| Some(b) != current.as_ref()) {
            let question = Question {
                title: "Check Out Branch?".into(),
                message: format!("Check out the branch {branch} in {repository}?"),
                button: "Check Out".into(),
                action: Confirmed::CheckOutLinkedBranch(branch),
            };
            self.ask(question, cx);
        }
    }

    /// Takes GitHub Desktop's links again at a start with the setting on:
    /// GitHub Desktop takes them back each time it opens.
    pub(crate) fn keep_desktop_links(&mut self, cx: &mut Context<Self>) {
        if self.store.preferences.opens_desktop_links {
            self.set_opens_desktop_links(true, cx);
        }
    }

    /// Settings ▸ Integrations ▸ Links.
    pub(crate) fn set_opens_desktop_links(&mut self, on: bool, cx: &mut Context<Self>) {
        let place = crate::integration::Place::current();
        let previous = &mut self.store.preferences.previous_link_apps;
        let result = match std::env::current_exe() {
            Ok(program) if on => place.take_desktop_links(&program, previous),
            Err(error) if on => Err(error.to_string()),
            _ => place.return_desktop_links(previous),
        };
        match result {
            Ok(()) => self.store.preferences.opens_desktop_links = on,
            Err(message) => self.repo.notice = Some(Notice::error(message)),
        }
        self.store.save();
        cx.notify();
    }

    pub(crate) fn install_command_line_tool(&mut self, cx: &mut Context<Self>) {
        let installed = match crate::integration::tool_folder() {
            Some(folder) => crate::integration::Place::current().add_to_path(&folder).map(|()| folder),
            None => Err("The command line tool is missing from Espalier's folder.".into()),
        };
        let (title, message) = match installed {
            Ok(folder) => ("Command Line Tool Installed", format!("The command line tool is in {}, which is now in your Path. Terminals you open from now on have the espalier command.", folder.display())),
            Err(message) => ("Couldn't Install the Command Line Tool", message),
        };
        self.repo.sheet = Some(Sheet::Report { title: title.into(), message });
        cx.notify();
    }

    pub(crate) fn show_logs(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = crate::logs::path() {
            let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{}", path.display())).spawn();
        }
        cx.notify();
    }

    /// Fetches, so the branch is there, then switches to it.
    pub(crate) fn check_out_linked_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        let repository = self.store.display_name(&self.repo.path);
        let remotes = self.repo.snapshot.as_ref().map(|s| s.remotes.clone()).unwrap_or_default();
        let name = branch.clone();
        self.run(
            format!("Checking out {branch}"),
            cx,
            move |rt, path, opts| {
                let fetched = remotes.iter().try_for_each(|remote| espalier_git::fetch(rt, path, remote, opts));
                Ok((espalier_git::branch_named(rt, path, &name, opts)?, fetched))
            },
            move |this, result| {
                let failed = |message: String| Some(Notice::error(message));
                match result {
                    Ok((Some(reference), fetched)) => {
                        this.repo.next_checkout = Some(reference);
                        if let Err(error) = fetched {
                            this.repo.notice = failed(espalier_git::describe_error(&error));
                        }
                    }
                    Ok((None, _)) => this.repo.notice = failed(format!("Couldn't find a branch named {branch} in {repository}.")),
                    Err(error) => this.repo.notice = failed(espalier_git::describe_error(&error)),
                }
            },
        );
    }
}
