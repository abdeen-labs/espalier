// The repository on GitHub: the account that reaches it, its open pull
// requests and their checks, kept current in the background, and what can be
// done with them (GitHubModel, PullRequestOperations, GitHubActions).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use espalier_git::{parse_remote, pull_request_branch, remote_urls, urls_match, ExecOptions, PullRequestHead, SyncAction};
use espalier_github::{
    encode_component, html_url, is_dot_com, is_github_host, Account, AccountsStore, Api, ApiError, CombinedChecks, HttpTransport, PullRequest, Transport,
};
use gpui::{Context, Task};

use crate::branches::{Sheet, Notice, Question};
use crate::discarding::Confirmed;
use crate::views::{MainWindow, Place};

/// Pull requests and their checks are read again this often.
const REFRESH_INTERVAL: Duration = Duration::from_secs(3 * 60);
/// How many pull requests' checks are read at once, and at most.
const CHECKS_AT_ONCE: usize = 6;
const MAXIMUM_CHECKED: usize = 60;

/// The repository's page, and the repository its pull requests go to.
#[derive(Clone)]
pub struct Link {
    /// The remote's own repository's page.
    pub web: String,
    pub owner: String,
    /// The parent of a fork, or the repository itself: its page and API path.
    pub target_web: String,
    pub target: (String, String),
    /// The repository a fork was made from, once GitHub said: its owner and
    /// name.
    pub parent: Option<(String, String)>,
    /// Who reaches it; None when nobody signed in to its server.
    pub account: Option<Account>,
    /// The remote's own repository: its owner and name.
    pub own: (String, String),
    pub parent_url: Option<String>,
    /// What GitHub said of the account's access; it can write until then.
    pub is_writable: bool,
    pub is_private: bool,
}

impl Link {
    /// A fork's parent and itself, as owner/name.
    pub fn fork_names(&self) -> Option<(String, String)> {
        let (owner, name) = self.parent.as_ref()?;
        let own = self.web.rsplit('/').next().unwrap_or_default();
        Some((format!("{owner}/{name}"), format!("{}/{own}", self.owner)))
    }
}

pub struct GitHubState {
    pub accounts: AccountsStore,
    pub transport: Arc<dyn Transport>,
    /// Accounts signed out because their token stopped working.
    pub invalidated: Vec<Account>,
    /// The account signed out last, whose access can be revoked on its page.
    pub signed_out: Option<Account>,
    /// Counts the changes to the accounts.
    revision: u64,
    shown: Option<(PathBuf, Vec<String>, u64)>,
    pub link: Option<Link>,
    pub remotes: Vec<(String, String)>,
    pub pulls: Option<Vec<PullRequest>>,
    /// How often the repository was read since it was opened.
    pub round: u64,
    pub is_loading: bool,
    /// Each pull request's checks, once read; None when it has none.
    pub checks: HashMap<u64, Option<CombinedChecks>>,
    /// The pull requests whose checks' steps were read.
    pub detailed: std::collections::HashSet<u64>,
    upkeep: Option<Task<()>>,
    /// The branch to make a worktree for once a pull request's is here.
    pub next_worktree: Option<String>,
    /// The base the next form starts with, chosen in the preview.
    pub next_base: Option<String>,
}

/// Answers from files in a folder instead of the network, for looking at
/// the app without an account. A request's path names its file.
#[cfg(debug_assertions)]
struct CannedTransport(PathBuf);

#[cfg(debug_assertions)]
impl Transport for CannedTransport {
    fn send(&self, request: espalier_github::Request) -> Result<espalier_github::Response, espalier_github::TransportError> {
        let path = request.url.split_once("://").map_or("", |(_, rest)| rest.split_once('/').map_or("", |(_, p)| p));
        let path = path.split('?').next().unwrap_or_default();
        let name: String = path.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
        let kind = if request.method == espalier_github::Method::Post { "post.json" } else { "json" };
        let body = std::fs::read(self.0.join(format!("{name}.{kind}"))).or_else(|_| std::fs::read(self.0.join(format!("{name}.json"))));
        let status = if body.is_ok() { 200 } else { 404 };
        Ok(espalier_github::Response { status, body: body.unwrap_or_else(|_| b"{\"message\":\"Not Found\"}".to_vec()), ..Default::default() })
    }
}

impl GitHubState {
    pub fn load() -> Self {
        let (accounts, transport) = Self::sources();
        Self {
            accounts,
            transport,
            invalidated: Vec::new(),
            signed_out: None,
            revision: 0,
            shown: None,
            link: None,
            remotes: Vec::new(),
            pulls: None,
            is_loading: false,
            round: 0,
            checks: HashMap::new(),
            detailed: Default::default(),
            upkeep: None,
            next_worktree: None,
            next_base: None,
        }
    }

    fn sources() -> (AccountsStore, Arc<dyn Transport>) {
        #[cfg(debug_assertions)]
        if let Some(dir) = std::env::var_os("ESPALIER_TEST_GITHUB") {
            let dir = PathBuf::from(dir);
            let mut accounts = AccountsStore::load(None, Box::<espalier_github::MemorySecrets>::default());
            if let Some(mut account) = std::fs::read(dir.join("account.json")).ok().and_then(|b| serde_json::from_slice::<Account>(&b).ok()) {
                account.token = "test".into();
                let _ = accounts.add(account);
            }
            return (accounts, Arc::new(CannedTransport(dir)));
        }
        let file = crate::store::data_dir().map(|d| d.join("accounts.json"));
        (AccountsStore::load(file, Box::new(espalier_github::CredentialManager)), Arc::new(HttpTransport::default()))
    }

    /// The accounts changed: what they reach is read again.
    pub fn accounts_changed(&mut self) {
        self.revision += 1;
    }
}

/// "https://github.com/octo/hello" for a remote's URL on GitHub.
fn page_of(host: &str, owner: &str, name: &str) -> String {
    format!("https://{host}/{owner}/{name}")
}

/// A branch or path in a page's address: its slashes stay.
fn escaped_path(path: &str) -> String {
    path.split('/').map(encode_component).collect::<Vec<_>>().join("/")
}

impl MainWindow {
    // MARK: Loading

    /// Reads the repository's pull requests when it, its remotes or the
    /// accounts change.
    pub(crate) fn follow_github(&mut self, cx: &mut Context<Self>) {
        let remotes = self.repo.snapshot.as_ref().map(|s| s.remotes.clone()).unwrap_or_default();
        let shown = Some((self.repo.path.clone(), remotes, self.github.revision));
        if self.github.shown == shown {
            return;
        }
        let is_same = matches!((&self.github.shown, &shown), (Some(a), Some(b)) if a.0 == b.0 && a.2 == b.2);
        self.github.shown = shown;
        if !is_same {
            self.github.link = None;
            self.github.round = 0;
            self.github.pulls = None;
            self.github.checks.clear();
            self.github.detailed.clear();
        }
        self.refresh_pull_requests(cx);
    }

    /// Reads the pull requests and their checks now, and from time to time
    /// after.
    pub(crate) fn refresh_pull_requests(&mut self, cx: &mut Context<Self>) {
        self.github.upkeep = None;
        self.github.is_loading = false;
        let (Some(runtime), Ok(snapshot)) = (self.runtime.clone(), &self.repo.snapshot) else { return };
        let Some(default_remote) = snapshot.remotes.first().cloned() else {
            self.github.link = None;
            self.github.pulls = None;
            return;
        };
        let path = self.repo.path.clone();
        let record = self.store.record(&path);
        let accounts = crate::repository_settings::accounts_for(self.github.accounts.accounts(), record.and_then(|r| r.account.as_deref()));
        let is_for_fork = record.is_some_and(|r| r.contributes_to_fork);
        let transport = self.github.transport.clone();
        self.github.is_loading = true;
        self.github.upkeep = Some(cx.spawn(async move |this, cx| {
            let found = {
                let default_remote = default_remote.clone();
                cx.background_executor()
                    .spawn(async move {
                        let remotes = remote_urls(&runtime, &path, &ExecOptions::default()).unwrap_or_default();
                        let link = remotes.iter().find(|(name, _)| *name == default_remote).and_then(|(_, url)| link_of(url, &accounts));
                        (remotes, link)
                    })
                    .await
            };
            let (remotes, link) = found;
            let known = this.update(cx, |this, cx| {
                this.github.remotes = remotes;
                // A fork's parent, once known, stays while it's asked again.
                match (&mut this.github.link, link) {
                    (Some(old), Some(new)) if old.web == new.web => old.account = new.account,
                    (old, new) => *old = new,
                }
                cx.notify();
                this.github.link.clone()
            });
            let Ok(Some(mut link)) = known else {
                let _ = this.update(cx, |this, _| this.github.is_loading = false);
                return;
            };
            let Some(account) = link.account.clone() else {
                let _ = this.update(cx, |this, _| this.github.is_loading = false);
                return;
            };
            let own = parse_remote(&link.web).map(|r| (r.owner, r.name)).unwrap_or_default();
            loop {
                let read = {
                    let (transport, account, own) = (transport.clone(), account.clone(), own.clone());
                    cx.background_executor()
                        .spawn(async move {
                            let api = Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport };
                            let full = api.repository(&own.0, &own.1)?;
                            // A fork contributes to its parent, unless it's
                            // worked on for itself.
                            let access = (full.is_writable(), full.repository.is_private);
                            let parent = full.parent.as_ref().map(|p| (p.owner.login.clone(), p.name.clone(), p.clone_url.clone()));
                            let target = full.parent.filter(|_| !is_for_fork).unwrap_or(full.repository);
                            let pulls = api.open_pull_requests(&target.owner.login, &target.name)?;
                            Ok::<_, ApiError>((target, parent, access, pulls))
                        })
                        .await
                };
                let failed = read.is_err();
                let numbers = this.update(cx, |this, cx| {
                    this.github.is_loading = false;
                    cx.notify();
                    match read {
                        Ok((target, parent, access, pulls)) => {
                            (link.is_writable, link.is_private) = access;
                            let path = this.repo.path.clone();
                            let kind = (link.is_private, parent.is_some());
                            if let Some(record) = this.store.record_mut(&path).filter(|r| (r.is_private, r.is_fork) != kind) {
                                (record.is_private, record.is_fork) = kind;
                                this.store.save();
                            }
                            link.parent_url = parent.as_ref().map(|(.., url)| url.clone());
                            link.parent = parent.map(|(owner, name, _)| (owner, name));
                            this.github.round += 1;
                            link.target_web = target.html_url.clone();
                            link.target = (target.owner.login, target.name);
                            this.github.link = Some(link.clone());
                            let numbers: Vec<u64> = pulls.iter().map(|p| p.number).take(MAXIMUM_CHECKED).collect();
                            this.github.checks.retain(|n, _| pulls.iter().any(|p| p.number == *n));
                            this.github.pulls = Some(pulls);
                            this.reconcile_pull_request();
                            this.compare_open_pull(cx);
                            numbers
                        }
                        Err(error) => {
                            this.github_failed(&error, &account, cx);
                            Vec::new()
                        }
                    }
                });
                let Ok(numbers) = numbers else { return };
                let _ = this.update(cx, |this, cx| this.prune_fork_remotes(cx));
                for group in numbers.chunks(CHECKS_AT_ONCE) {
                    let tasks: Vec<_> = group
                        .iter()
                        .map(|&number| {
                            let shows = this.update(cx, |this, _| this.repo.place == Place::PullRequest(number)).unwrap_or(false);
                            let (transport, account, target) = (transport.clone(), account.clone(), link.target.clone());
                            let task = cx.background_executor().spawn(async move { read_checks(&*transport, &account, &target, number, shows) });
                            (number, shows, task)
                        })
                        .collect();
                    for (number, shows, task) in tasks {
                        let read = task.await;
                        let _ = this.update(cx, |this, cx| {
                            this.take_checks(number, shows, read);
                            cx.notify();
                        });
                    }
                }
                cx.background_executor().timer(if failed { REFRESH_INTERVAL * 2 } else { REFRESH_INTERVAL }).await;
            }
        }));
    }

    /// Removes fork remotes the app added that nothing uses, unless the
    /// repository is busy.
    fn prune_fork_remotes(&mut self, cx: &mut Context<Self>) {
        let (Some(runtime), Some(pulls), None) = (self.runtime.clone(), &self.github.pulls, &self.repo.busy) else { return };
        let open: Vec<String> = pulls.iter().filter_map(|p| p.head.repo.as_ref()).map(|r| r.clone_url.clone()).collect();
        let path = self.repo.path.clone();
        let pruned = path.clone();
        let options = espalier_git::ExecOptions { is_background: true, ..Default::default() };
        let task = self.locked(pruned.clone(), cx, move || espalier_git::prune_fork_remotes(&runtime, &path, &open, &options));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(count) if count > 0 => {
                    this.in_repository(&pruned, cx, |this, cx| this.reload(cx));
                }
                Ok(_) => {}
                Err(error) => log::error!("Pruning fork remotes failed: {error}"),
            });
        })
        .detach();
    }

    /// Keeps checks that were read. Ones read without their steps don't
    /// replace the same checks' with them.
    fn take_checks(&mut self, number: u64, detailed: bool, read: Result<Option<CombinedChecks>, ApiError>) {
        // Checks that can't be read keep showing as they were.
        let Ok(mut checks) = read else { return };
        if !detailed {
            if let (Some(new), Some(Some(old))) = (&mut checks, self.github.checks.get(&number)) {
                for check in &mut new.checks {
                    if let Some(before) = old.checks.iter().find(|c| c.id == check.id && c.status == check.status) {
                        check.steps = before.steps.clone();
                        check.workflow = check.workflow.take().or_else(|| before.workflow.clone());
                    }
                }
            }
        } else {
            self.github.detailed.insert(number);
        }
        self.github.checks.insert(number, checks);
    }

    /// Reads one pull request's checks with their steps.
    pub(crate) fn load_checks(&mut self, number: u64, cx: &mut Context<Self>) {
        let Some((link, account)) = self.github.link.clone().and_then(|l| l.account.clone().map(|a| (l, a))) else { return };
        let transport = self.github.transport.clone();
        let path = self.repo.path.clone();
        let task = cx.background_executor().spawn(async move { read_checks(&*transport, &account, &link.target, number, true) });
        cx.spawn(async move |this, cx| {
            let read = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.repo.path == path {
                    this.take_checks(number, true, read);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Signs out an account whose token its server refuses, and asks to
    /// sign in again.
    fn github_failed(&mut self, error: &ApiError, account: &Account, cx: &mut Context<Self>) {
        if !matches!(error, ApiError::Status { status: 401, .. }) {
            return;
        }
        let Some(gone) = self.github.accounts.invalidate(&account.endpoint, &account.token) else { return };
        let message = format!(
            "The token for @{} on {} is no longer valid, so you've been signed out of it. Sign in again?",
            gone.login,
            if is_dot_com(&gone.endpoint) { "GitHub.com".into() } else { gone.host() }
        );
        self.github.invalidated.retain(|a| a.key() != gone.key());
        self.github.invalidated.push(gone.clone());
        self.github.accounts_changed();
        if self.repo.sheet.is_none() {
            self.ask(Question { title: "Signed Out".into(), message, button: "Sign In…".into(), action: Confirmed::SignIn(Box::new(gone)) }, cx);
        }
    }

    // MARK: What's known

    pub(crate) fn pull_request(&self, number: u64) -> Option<&PullRequest> {
        self.github.pulls.as_ref()?.iter().find(|p| p.number == number)
    }

    /// The current branch's pull request: the one from the branch its
    /// upstream is.
    pub(crate) fn current_pull_request(&self) -> Option<&PullRequest> {
        let status = &self.repo.snapshot.as_ref().ok()?.status;
        let names: Vec<String> = self.github.remotes.iter().map(|(n, _)| n.clone()).collect();
        let (remote, branch) = espalier_git::split_upstream(status.current_upstream_branch.as_deref()?, &names);
        let url = self.github.remotes.iter().find(|(n, _)| *n == remote).map(|(_, url)| url)?;
        self.github
            .pulls
            .as_ref()?
            .iter()
            .find(|p| p.head.name == branch && p.head.repo.as_ref().is_some_and(|r| urls_match(&r.clone_url, url)))
    }

    pub(crate) fn pull_request_url(&self, number: u64) -> Option<String> {
        self.github.link.as_ref().map(|l| format!("{}/pull/{number}", l.target_web))
    }

    pub(crate) fn commit_url(&self, sha: &str) -> Option<String> {
        // GitHub has only the commits that were pushed.
        let is_local = self.repo.snapshot.as_ref().is_ok_and(|s| s.local_commits.contains(sha));
        self.github.link.as_ref().filter(|_| !is_local).map(|l| format!("{}/commit/{sha}", l.web))
    }

    /// A branch's page, by its full ref, when it's on the default remote.
    pub(crate) fn branch_url(&self, reference: &str, page: &str) -> Option<String> {
        let link = self.github.link.as_ref()?;
        let s = self.repo.snapshot.as_ref().ok()?;
        let upstream = match reference.strip_prefix("refs/heads/") {
            Some(name) => s.branches.iter().find(|b| b.name == name)?.upstream.clone()?,
            None => reference.to_string(),
        };
        let upstream = upstream.strip_prefix("refs/remotes/")?;
        let (remote, branch) = espalier_git::split_upstream(upstream, &s.remotes);
        (Some(&remote) == s.remotes.first()).then(|| format!("{}/{page}/{}", link.web, escaped_path(&branch)))
    }

    // MARK: Intents

    /// Finds or fetches a pull request's branch, then checks it out, or
    /// makes a worktree for it.
    pub(crate) fn check_out_pull_request(&mut self, number: u64, in_worktree: bool, cx: &mut Context<Self>) {
        if let Some(pull) = self.pull_request(number).cloned() {
            self.check_out_pull(&pull, in_worktree, cx);
        }
    }

    pub(crate) fn check_out_pull(&mut self, pull: &PullRequest, in_worktree: bool, cx: &mut Context<Self>) {
        let number = pull.number;
        let Some(repo) = pull.head.repo.clone() else {
            let message = format!("Couldn't find the branch {}. The pull request's author may have deleted the branch or the fork.", pull.head.name);
            self.repo.notice = Some(Notice::error(message));
            cx.notify();
            return;
        };
        let head = PullRequestHead { number, owner: repo.owner.login, clone_url: repo.clone_url, branch: pull.head.name.clone() };
        let default_remote = self.repo.snapshot.as_ref().ok().and_then(|s| s.remotes.first().cloned());
        self.run(
            format!("Checking out #{number}"),
            cx,
            move |rt, path, opts| pull_request_branch(rt, path, &head, default_remote.as_deref(), opts),
            move |this, result| match result {
                Ok(reference) if in_worktree => this.github.next_worktree = Some(reference),
                Ok(reference) => this.repo.next_checkout = Some(reference),
                Err(error) => this.fail(&error, None),
            },
        );
    }

    /// Starts a new pull request from the current branch, asking first about a branch or commits that aren't there yet.
    pub(crate) fn create_pull_request(&mut self, base: Option<String>, cx: &mut Context<Self>) {
        self.github.next_base = base;
        let Ok(s) = &self.repo.snapshot else { return };
        let Some(branch) = s.status.current_branch.clone() else { return };
        match self.sync_action() {
            Some(SyncAction::PublishBranch { .. }) => self.ask(
                Question {
                    title: "Publish Branch?".into(),
                    message: format!("{branch} needs to be published before you can open a pull request for it."),
                    button: "Publish Branch".into(),
                    action: Confirmed::PushThenCreatePullRequest,
                },
                cx,
            ),
            Some(SyncAction::Push { ahead: ahead @ 1.., .. }) => {
                let message = if ahead == 1 {
                    format!("{branch} has 1 local commit that hasn't been pushed. Push it before opening the pull request?")
                } else {
                    format!("{branch} has {ahead} local commits that haven't been pushed. Push them before opening the pull request?")
                };
                self.ask(
                    Question { title: "Push Local Changes?".into(), message, button: "Push Commits".into(), action: Confirmed::PushThenCreatePullRequest },
                    cx,
                );
                if let Some(Sheet::Confirm { alternative, .. }) = &mut self.repo.sheet {
                    *alternative = Some(("Create Without Pushing".into(), Confirmed::CreatePullRequest));
                }
            }
            _ => self.open_new_pull_request(cx),
        }
    }

    /// Pushes the current branch, then opens the form once that worked.
    pub(crate) fn push_then_create(&mut self, cx: &mut Context<Self>) {
        self.repo.creates_pull_request = true;
        self.run_sync(cx);
    }

    /// GitHub's form for a pull request from the current branch.
    pub(crate) fn open_new_pull_request_page(&mut self, cx: &mut Context<Self>) {
        if let Some(url) = self.new_pull_request_url() {
            cx.open_url(&url);
        }
    }

    fn new_pull_request_url(&self) -> Option<String> {
        let link = self.github.link.as_ref()?;
        let s = self.repo.snapshot.as_ref().ok()?;
        let upstream = s.status.current_upstream_branch.as_deref();
        let branch = match upstream {
            Some(upstream) => espalier_git::split_upstream(upstream, &s.remotes).1,
            None => s.status.current_branch.clone()?,
        };
        let is_fork = link.target_web != link.web;
        let head = if is_fork { format!("{}:{}", link.owner, escaped_path(&branch)) } else { escaped_path(&branch) };
        let default = s.default_ref.as_deref().and_then(|r| r.rsplit_once("refs/heads/").map(|(_, n)| n).or_else(|| r.strip_prefix("refs/remotes/")?.split_once('/').map(|(_, n)| n)));
        Some(match default {
            Some(base) => format!("{}/pull/new/{}...{head}", link.target_web, escaped_path(base)),
            None => format!("{}/pull/new/{head}", link.target_web),
        })
    }

    pub(crate) fn request_rerun(&mut self, number: u64, failed_only: bool, only: Option<u64>, cx: &mut Context<Self>) {
        self.repo.pull.popover = None;
        let Some(Some(checks)) = self.github.checks.get(&number) else { return };
        let chosen: Vec<_> = checks
            .checks
            .iter()
            .filter(|c| only.is_none_or(|id| c.id == id) && (!failed_only || espalier_github::is_failure(c)) && c.suite.is_some())
            .collect();
        if chosen.is_empty() {
            return;
        }
        let plural = if chosen.len() == 1 { "" } else { "s" };
        let kind = if failed_only { "Failed " } else if chosen.len() == 1 { "Single " } else { "" };
        let message = chosen.iter().map(|c| format!("• {}", c.name)).collect::<Vec<_>>().join("\n");
        self.ask(
            Question {
                title: format!("Re-run {kind}Check{plural}"),
                message,
                button: format!("Re-run Check{plural}"),
                action: Confirmed::RerunChecks { number, failed_only, only },
            },
            cx,
        );
    }

    pub(crate) fn rerun_checks(&mut self, number: u64, failed_only: bool, only: Option<u64>, cx: &mut Context<Self>) {
        let Some(Some(checks)) = self.github.checks.get(&number) else { return };
        let Some((link, account)) = self.github.link.clone().and_then(|l| l.account.clone().map(|a| (l, a))) else { return };
        let requests = rerun_requests(&checks.checks, failed_only, only);
        let path = self.repo.path.clone();
        let transport = self.github.transport.clone();
        let task = cx.background_executor().spawn(async move {
            let api = Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport };
            let (owner, name) = &link.target;
            let mut failure = None;
            for request in requests {
                let sent = match request {
                    Rerun::Job(id) => api.rerun_job(owner, name, id),
                    Rerun::FailedJobs(id) => api.rerun_failed_jobs(owner, name, id),
                    Rerun::Suite(id) => api.rerun_suite(owner, name, id),
                };
                failure = failure.or(sent.err());
            }
            failure
        });
        cx.spawn(async move |this, cx| {
            let failure = task.await;
            let _ = this.update(cx, |this, cx| {
                if !crate::store::same_path(&this.repo.path, &path) {
                    return;
                }
                if let Some(error) = failure {
                    this.repo.notice = Some(Notice::error(format!("Couldn't re-run some checks. {error}")));
                }
                this.load_checks(number, cx);
                cx.notify();
            });
        })
        .detach();
    }

    // MARK: Accounts

    pub(crate) fn sign_out(&mut self, key: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let account = self.github.accounts.accounts().iter().chain(self.github.accounts.unreadable()).find(|a| a.key() == key).cloned();
        self.github.accounts.remove(key)?;
        self.github.signed_out = account.map(|a| Account { token: String::new(), ..a });
        self.github.accounts_changed();
        cx.notify();
        Ok(())
    }

    /// Adds an account that signed in, in place of the one it was before.
    pub(crate) fn add_account(&mut self, account: Account, cx: &mut Context<Self>) -> Result<(), String> {
        self.github.invalidated.retain(|a| a.key() != account.key());
        self.github.signed_out = None;
        self.github.accounts.add(account)?;
        self.github.accounts_changed();
        cx.notify();
        Ok(())
    }
}

/// The page and account of a remote on GitHub; None for one elsewhere.
pub(crate) fn link_of(url: &str, accounts: &[Account]) -> Option<Link> {
    let remote = parse_remote(url)?;
    let host = crate::account_repositories::host_of_remote(&remote.hostname);
    let mut there = accounts.iter().filter(|a| a.host().eq_ignore_ascii_case(&host) && !a.is_expired(SystemTime::now()));
    // With several, the repository's owner's own, else the first.
    let first = there.next();
    let account = first.into_iter().chain(there).find(|a| a.login.eq_ignore_ascii_case(&remote.owner)).or(first).cloned();
    if account.is_none() && !is_github_host(&host) {
        return None;
    }
    let web = page_of(&host, &remote.owner, &remote.name);
    let own = (remote.owner.clone(), remote.name);
    Some(Link {
        target_web: web.clone(),
        web,
        target: own.clone(),
        own,
        owner: remote.owner,
        parent: None,
        parent_url: None,
        is_writable: true,
        is_private: false,
        account,
    })
}

fn read_checks(transport: &dyn Transport, account: &Account, (owner, name): &(String, String), number: u64, details: bool) -> Result<Option<CombinedChecks>, ApiError> {
    Api { endpoint: &account.endpoint, token: &account.token, transport }.checks(owner, name, &format!("refs/pull/{number}/head"), details)
}

#[derive(Debug, PartialEq, Eq)]
enum Rerun {
    Job(u64),
    FailedJobs(u64),
    Suite(u64),
}

/// What to ask GitHub to run again: one check's job, the failed jobs of
/// each workflow run, or whole check suites, each once.
fn rerun_requests(checks: &[espalier_github::Check], failed_only: bool, only: Option<u64>) -> Vec<Rerun> {
    let chosen = checks.iter().filter(|c| only.is_none_or(|id| c.id == id) && (!failed_only || espalier_github::is_failure(c)));
    let mut requests = Vec::new();
    for check in chosen {
        let request = match (&check.workflow, check.suite) {
            (Some(_), _) if only.is_some() => Rerun::Job(check.id),
            (Some(run), _) if failed_only => Rerun::FailedJobs(run.id),
            (_, Some(suite)) => Rerun::Suite(suite),
            _ => continue,
        };
        if !requests.contains(&request) {
            requests.push(request);
        }
    }
    requests
}

/// Where an account's access is taken back.
pub(crate) fn revoke_url(account: &Account) -> String {
    let client = account.client_id.clone().unwrap_or_else(|| espalier_github::Endpoint::dot_com().client_id);
    format!("{}/settings/connections/applications/{client}", html_url(&account.endpoint))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(login: &str, endpoint: &str) -> Account {
        Account {
            login: login.into(),
            endpoint: endpoint.into(),
            token: "t".into(),
            emails: Vec::new(),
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
    fn a_remotes_account_is_on_its_own_server() {
        let accounts = [account("a", "https://api.github.com"), account("octo", "https://api.github.com"), account("work", "https://git.corp.example/api/v3")];
        let found = |url: &str| link_of(url, &accounts).map(|l| (l.web, l.account.map(|a| a.login)));
        assert_eq!(found("git@github.com:octo/x.git"), Some(("https://github.com/octo/x".into(), Some("octo".into()))));
        assert_eq!(found("https://github.com/other/x"), Some(("https://github.com/other/x".into(), Some("a".into()))));
        assert_eq!(found("https://git.corp.example/t/x.git"), Some(("https://git.corp.example/t/x".into(), Some("work".into()))));
        // A token never goes to a server that only looks like its own.
        assert_eq!(found("https://github.com.evil.example/octo/x"), None);
        assert_eq!(found("https://gitlab.com/octo/x"), None);
        assert_eq!(link_of("https://github.com/octo/x", &[]).map(|l| l.account.is_none()), Some(true));
    }

    #[test]
    fn a_rerun_asks_once_for_each_run_or_suite() {
        let check = |id, run: Option<u64>, suite, failed: bool| espalier_github::Check {
            id,
            name: String::new(),
            description: String::new(),
            status: espalier_github::CheckStatus::Completed,
            conclusion: Some(if failed { espalier_github::CheckConclusion::Failure } else { espalier_github::CheckConclusion::Success }),
            app: String::new(),
            url: None,
            suite,
            steps: None,
            workflow: run.map(|id| espalier_github::WorkflowRun { id, name: None, event: String::new() }),
        };
        let checks = [check(1, Some(9), Some(5), true), check(2, Some(9), Some(5), true), check(3, None, Some(6), true), check(4, None, None, true), check(5, None, Some(7), false)];
        assert_eq!(rerun_requests(&checks, true, None), [Rerun::FailedJobs(9), Rerun::Suite(6)]);
        assert_eq!(rerun_requests(&checks, false, None), [Rerun::Suite(5), Rerun::Suite(6), Rerun::Suite(7)]);
        assert_eq!(rerun_requests(&checks, false, Some(2)), [Rerun::Job(2)]);
    }
}
