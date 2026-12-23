// The pull requests of the branches checked out in every listed
// repository, asked about in the background with one request per account
// (BranchPullRequestUpdater).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use espalier_core::work::{Activity, Checks, Head, MergedPull, OpenPull, Pull, State};
use espalier_git::{parse_remote, ExecOptions, GitError, GitRuntime};
use espalier_github::{backoff, Account, Api, ApiError, BranchesAnswer, BranchesQuery, CheckState, HeadBranch, PullRequestState, Review, Transport};
use gpui::{Context, Task};

use crate::github::link_of;
use crate::views::MainWindow;
use crate::work::{key_of, now};

/// How often the branches are looked through, and how old an answer gets
/// before its branch is asked about again: sooner while checks run and
/// after a push. Seconds.
const PASS_INTERVAL: i64 = 2 * 60;
const SLOW_INTERVAL: i64 = 10 * 60;
const SLACK: i64 = 60;
const RECENT_PUSH: i64 = 10 * 60;
/// How long a change waits for others before its branch is asked about.
const CHANGE_DELAY: Duration = Duration::from_secs(5);
const BRANCHES_PER_REQUEST: usize = 50;

/// What GitHub said about a branch.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Loaded {
    /// It isn't on GitHub, or it's the default branch.
    Nothing,
    NoPullRequest,
    Open(OpenPull, Option<Review>),
    Merged(MergedPull),
}

struct Entry {
    branch: String,
    /// Tells when the upstream moved: a push, or a pull.
    marker: Option<String>,
    is_due: bool,
    last_asked: Option<i64>,
    fast_until: i64,
    loaded: Option<Loaded>,
}

impl Entry {
    fn open_number(&self) -> Option<u64> {
        match &self.loaded {
            Some(Loaded::Open(pull, _)) => Some(pull.number),
            _ => None,
        }
    }

    fn is_due(&self, now: i64) -> bool {
        let Some(last) = self.last_asked.filter(|_| !self.is_due) else { return true };
        let has_pending_checks = matches!(&self.loaded, Some(Loaded::Open(pull, _)) if pull.checks == Checks::Pending);
        // Nothing is on its way for a branch GitHub has nothing to say of.
        let moved_recently = self.loaded != Some(Loaded::Nothing) && now < self.fast_until;
        let interval = if has_pending_checks || moved_recently { PASS_INTERVAL } else { SLOW_INTERVAL };
        now - last >= interval - SLACK
    }
}

/// An account, by its server and login.
type AccountKey = (String, String);

#[derive(Default)]
pub struct PullsState {
    /// By worktree.
    entries: HashMap<String, Entry>,
    /// The failures in a row, and when to ask again.
    backoffs: HashMap<AccountKey, (u32, i64)>,
    /// The repository each page's pull requests go to: a fork's parent.
    targets: HashMap<String, (String, String)>,
    /// The accounts what's here was asked with.
    accounts: Vec<AccountKey>,
    is_asking: bool,
    soon: Option<Task<()>>,
    passes: Option<Task<()>>,
}

/// A repository's branches to ask about.
struct Repository {
    path: PathBuf,
    /// The account chosen for it, as its record has it.
    account: Option<String>,
    /// A fork worked on for itself: its pull requests go to it.
    is_for_fork: bool,
    branches: Vec<Branch>,
}

#[derive(Clone)]
struct Branch {
    worktree: String,
    name: String,
    known: Option<u64>,
}

struct Ask {
    branch: Branch,
    account: Account,
    target: (String, String),
    head: Option<HeadBranch>,
    is_gone: bool,
}

#[derive(Default)]
struct Answers {
    /// By worktree and branch. None when nothing could be said.
    branches: Vec<(Branch, Option<(Loaded, Option<PullRequestState>)>)>,
    targets: Vec<(String, (String, String))>,
    succeeded: HashSet<AccountKey>,
    failed: HashMap<AccountKey, Option<Duration>>,
}

fn account_key(account: &Account) -> AccountKey {
    (account.endpoint.clone(), account.login.clone())
}

/// Changes when the branch's upstream moves to its tip, or gets commits.
fn upstream_marker(state: &State) -> Option<String> {
    let (ahead, behind) = state.ahead_behind?;
    (ahead == 0).then(|| state.tip.as_ref().map(|tip| format!("{tip}+{behind}"))).flatten()
}

/// What an answer says about the branch `head`. The pull request known
/// before is preferred to a newer one.
fn loaded(answer: &BranchesAnswer, ix: usize, head: &HeadBranch, is_gone: bool, known: Option<u64>) -> Loaded {
    let is_head = |other: &HeadBranch| match (&other.repository, &head.repository) {
        (Some(a), Some(b)) => other.name == head.name && a.0.eq_ignore_ascii_case(&b.0) && a.1.eq_ignore_ascii_case(&b.1),
        _ => false,
    };
    let open: Vec<_> = answer.open.get(ix).into_iter().flatten().filter(|p| is_head(&p.head)).collect();
    if let Some(pull) = open.iter().find(|p| Some(p.number) == known).or(open.first()).filter(|_| !is_gone) {
        let checks = match pull.checks {
            None => Checks::None,
            Some(CheckState::Pending) => Checks::Pending,
            Some(CheckState::Success) => Checks::Passing,
            Some(CheckState::Failure) => Checks::Failing,
        };
        let changes_requested = pull.review == Some(Review::ChangesRequested);
        return Loaded::Open(OpenPull { number: pull.number, title: pull.title.clone(), checks, changes_requested, updated: pull.updated }, pull.review);
    }
    if answer.default_branch.as_ref() == Some(&head.name) {
        return Loaded::Nothing;
    }
    match answer.merged.get(ix).into_iter().flatten().find(|p| is_head(&p.head)) {
        Some(p) => Loaded::Merged(MergedPull { number: p.number, head: p.commit.clone(), base: p.base.clone(), merged: p.merged }),
        None if is_gone => Loaded::Nothing,
        None => Loaded::NoPullRequest,
    }
}

/// Whether an answer tells something new: a pull request opened, merged or
/// closed, its checks finished, or it was reviewed. A first answer doesn't.
fn is_news(previous: Option<&Loaded>, current: &Loaded, former_state: Option<PullRequestState>) -> bool {
    let (Some(previous), current) = (previous, current) else { return false };
    match (previous, current) {
        (Loaded::Open(old, old_review), Loaded::Open(new, review)) if old.number == new.number => {
            old.checks != new.checks && matches!(new.checks, Checks::Passing | Checks::Failing) || old_review != review && review.is_some()
        }
        (_, Loaded::Open(..)) => true,
        (Loaded::Open(..), _) => matches!(former_state, Some(PullRequestState::Merged | PullRequestState::Closed)),
        _ => false,
    }
}

/// Finds where each branch is pushed, and asks GitHub about them all.
fn ask(
    runtime: &GitRuntime,
    transport: &dyn Transport,
    accounts: &[Account],
    waiting: &HashSet<AccountKey>,
    mut targets: HashMap<String, (String, String)>,
    repositories: Vec<Repository>,
) -> Answers {
    let mut answers = Answers::default();
    let mut asks: Vec<Ask> = Vec::new();
    for repository in repositories {
        let Ok((remotes, upstreams)) = pushed_branches(runtime, &repository) else {
            answers.branches.extend(repository.branches.into_iter().map(|b| (b, None)));
            continue;
        };
        let accounts = crate::repository_settings::accounts_for(accounts, repository.account.as_deref());
        let link = remotes.first().and_then(|(_, url)| link_of(url, &accounts));
        let Some((link, account)) = link.and_then(|l| l.account.clone().map(|a| (l, a))) else {
            answers.branches.extend(repository.branches.into_iter().map(|b| (b, Some((Loaded::Nothing, None)))));
            continue;
        };
        let key = account_key(&account);
        if waiting.contains(&key) || answers.failed.contains_key(&key) {
            continue;
        }
        let heads: Vec<_> = repository
            .branches
            .into_iter()
            .map(|branch| {
                let upstream = upstreams.iter().find(|u| u.branch == branch.name);
                let head = upstream.and_then(|u| {
                    let url = &remotes.iter().find(|(name, _)| *name == u.remote)?.1;
                    // One on another server isn't this account's to ask of.
                    link_of(url, std::slice::from_ref(&account))?.account?;
                    let remote = parse_remote(url)?;
                    Some(HeadBranch { name: u.remote_branch.clone(), repository: Some((remote.owner, remote.name)) })
                });
                (branch, head, upstream.is_some_and(|u| u.is_gone))
            })
            .collect();
        // Not pushed to GitHub, and no pull request to ask after.
        let (heads, unpushed): (Vec<_>, Vec<_>) = heads.into_iter().partition(|(branch, head, _)| head.is_some() || branch.known.is_some());
        answers.branches.extend(unpushed.into_iter().map(|(b, ..)| (b, Some((Loaded::Nothing, None)))));
        if heads.is_empty() {
            continue;
        }
        if !repository.is_for_fork && !targets.contains_key(&link.web) {
            let api = Api { endpoint: &account.endpoint, token: &account.token, transport };
            match api.repository(&link.target.0, &link.target.1) {
                Ok(full) => {
                    let target = full.parent.unwrap_or(full.repository);
                    let target = (target.owner.login, target.name);
                    answers.targets.push((link.web.clone(), target.clone()));
                    targets.insert(link.web.clone(), target);
                }
                // Gone, or not the account's to see.
                Err(ApiError::Status { status: 404, .. }) => {
                    answers.branches.extend(heads.into_iter().map(|(b, ..)| (b, None)));
                    continue;
                }
                Err(error) => {
                    answers.failed.insert(key, asked_wait(&error));
                    continue;
                }
            }
        }
        let target = targets.get(&link.web).filter(|_| !repository.is_for_fork).cloned().unwrap_or(link.target);
        asks.extend(heads.into_iter().map(|(branch, head, is_gone)| Ask { branch, account: account.clone(), target: target.clone(), head, is_gone }));
    }
    let mut by_account: Vec<(AccountKey, Vec<Ask>)> = Vec::new();
    for ask in asks {
        let key = account_key(&ask.account);
        match by_account.iter_mut().find(|(k, _)| *k == key) {
            Some((_, asks)) => asks.push(ask),
            None => by_account.push((key, vec![ask])),
        }
    }
    for (key, asks) in by_account {
        if answers.failed.contains_key(&key) {
            continue;
        }
        for asks in asks.chunks(BRANCHES_PER_REQUEST) {
            match request(transport, asks) {
                Ok(found) => {
                    answers.succeeded.insert(key.clone());
                    answers.branches.extend(found);
                }
                Err(error) => {
                    answers.succeeded.remove(&key);
                    answers.failed.insert(key.clone(), asked_wait(&error));
                    break;
                }
            }
        }
    }
    answers
}

fn asked_wait(error: &ApiError) -> Option<Duration> {
    match error {
        ApiError::RateLimited(wait) => *wait,
        _ => None,
    }
}

type Remotes = Vec<(String, String)>;

/// The repository's remotes, the default one first, and its branches'
/// upstreams.
fn pushed_branches(runtime: &GitRuntime, repository: &Repository) -> Result<(Remotes, Vec<espalier_git::BranchUpstream>), GitError> {
    let (path, options): (&Path, _) = (&repository.path, ExecOptions::default());
    let default = espalier_git::get_remotes(runtime, path, &options)?.into_iter().next();
    let mut remotes = espalier_git::remote_urls(runtime, path, &options)?;
    remotes.sort_by_key(|(name, _)| Some(name) != default.as_ref());
    let names: Vec<&str> = repository.branches.iter().map(|b| b.name.as_str()).collect();
    Ok((remotes, espalier_git::branch_upstreams(runtime, path, &names, &options)?))
}

/// One request about branches of one account.
fn request(transport: &dyn Transport, asks: &[Ask]) -> Result<Vec<(Branch, Option<(Loaded, Option<PullRequestState>)>)>, ApiError> {
    let Some(account) = asks.first().map(|a| &a.account) else { return Ok(Vec::new()) };
    let mut queries: Vec<BranchesQuery> = Vec::new();
    let mut places = Vec::new();
    for ask in asks {
        let (owner, name) = &ask.target;
        let query = queries.iter().position(|q| q.owner.eq_ignore_ascii_case(owner) && q.name.eq_ignore_ascii_case(name)).unwrap_or_else(|| {
            queries.push(BranchesQuery { owner: owner.clone(), name: name.clone(), ..Default::default() });
            queries.len() - 1
        });
        let BranchesQuery { heads, numbers, .. } = &mut queries[query];
        let head = ask.head.as_ref().map(|head| {
            heads.iter().position(|h| *h == head.name).unwrap_or_else(|| {
                heads.push(head.name.clone());
                heads.len() - 1
            })
        });
        numbers.extend(ask.branch.known.filter(|n| !numbers.contains(n)));
        places.push((query, head));
    }
    let answers = Api { endpoint: &account.endpoint, token: &account.token, transport }.branch_pull_requests(&queries)?;
    let found = asks.iter().zip(places).map(|(ask, (query, ix))| {
        let found = answers.get(query).and_then(Option::as_ref).map(|answer| {
            let loaded = match (&ask.head, ix) {
                (Some(head), Some(ix)) => loaded(answer, ix, head, ask.is_gone, ask.branch.known),
                _ => Loaded::Nothing,
            };
            (loaded, ask.branch.known.and_then(|n| answer.states.get(&n).copied()))
        });
        (ask.branch.clone(), found)
    });
    Ok(found.collect())
}

impl MainWindow {
    pub(crate) fn start_work_pulls(&mut self, cx: &mut Context<Self>) {
        self.work_pulls.passes = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(PASS_INTERVAL as u64)).await;
            if this.update(cx, |this, cx| this.ask_about_pulls(cx)).is_err() {
                return;
            }
        }));
    }

    /// Follows the branches checked out now. A new one is asked about
    /// soon, and so is one whose upstream moved.
    pub(crate) fn note_work_branches(&mut self, cx: &mut Context<Self>) {
        let mut wanted = HashSet::new();
        let mut is_due = false;
        for worktree in self.read_worktrees().into_iter().flat_map(|(_, worktrees)| worktrees) {
            let Some(state) = self.work_record(&worktree).and_then(|r| r.state.as_ref()) else { continue };
            let Some(Head::Branch(branch)) = state.head.clone() else { continue };
            let marker = upstream_marker(state);
            wanted.insert(worktree.clone());
            match self.work_pulls.entries.get_mut(&worktree).filter(|e| e.branch == branch) {
                Some(entry) => {
                    if marker.is_some() && marker != entry.marker {
                        entry.marker = marker;
                        entry.fast_until = now() + RECENT_PUSH;
                        entry.is_due = true;
                        is_due = true;
                    }
                }
                None => {
                    let entry = Entry { branch, marker, is_due: true, last_asked: None, fast_until: 0, loaded: None };
                    self.work_pulls.entries.insert(worktree, entry);
                    is_due = true;
                }
            }
        }
        self.work_pulls.entries.retain(|worktree, _| wanted.contains(worktree));
        if is_due {
            self.ask_about_pulls_soon(cx);
        }
    }

    /// Asks again when the open repository's own pull requests say something
    /// else about its branch than was heard here: one was just made.
    pub(crate) fn compare_open_pull(&mut self, cx: &mut Context<Self>) {
        let number = self.current_pull_request().map(|p| p.number);
        let Some(entry) = self.work_pulls.entries.get_mut(&key_of(&self.path)) else { return };
        if entry.loaded.is_some() && entry.open_number() != number {
            entry.is_due = true;
            self.ask_about_pulls_soon(cx);
        }
    }

    fn ask_about_pulls_soon(&mut self, cx: &mut Context<Self>) {
        if self.work_pulls.soon.is_some() {
            return;
        }
        self.work_pulls.soon = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHANGE_DELAY).await;
            this.update(cx, |this, cx| {
                this.work_pulls.soon = None;
                this.ask_about_pulls(cx);
            })
            .ok();
        }));
    }

    fn ask_about_pulls(&mut self, cx: &mut Context<Self>) {
        // What's due then is asked about when the answers are in.
        if self.work_pulls.is_asking || !self.store.preferences.shows_status_icons {
            return;
        }
        let Some(runtime) = self.runtime.clone() else { return };
        let accounts = self.github.accounts.accounts().to_vec();
        let keys: Vec<AccountKey> = accounts.iter().map(account_key).collect();
        if keys != self.work_pulls.accounts {
            // Other accounts see other repositories.
            self.work_pulls.accounts = keys;
            self.work_pulls.backoffs.clear();
            self.work_pulls.targets.clear();
            for entry in self.work_pulls.entries.values_mut() {
                (entry.loaded, entry.last_asked) = (None, None);
            }
        }
        let now = now();
        let mut repositories = Vec::new();
        for (path, worktrees) in self.read_worktrees() {
            let mut branches = Vec::new();
            for worktree in worktrees {
                let Some(entry) = self.work_pulls.entries.get_mut(&worktree).filter(|e| e.is_due(now)) else { continue };
                // A change from here on asks again.
                entry.is_due = false;
                branches.push(Branch { worktree, name: entry.branch.clone(), known: entry.open_number() });
            }
            if !branches.is_empty() {
                let record = self.store.record(&path);
                let (account, is_for_fork) = (record.and_then(|r| r.account.clone()), record.is_some_and(|r| r.contributes_to_fork));
                repositories.push(Repository { path, account, is_for_fork, branches });
            }
        }
        if repositories.is_empty() {
            return;
        }
        self.work_pulls.is_asking = true;
        let waiting: HashSet<AccountKey> = self.work_pulls.backoffs.iter().filter(|(_, (_, until))| now < *until).map(|(k, _)| k.clone()).collect();
        let (transport, targets): (Arc<dyn Transport>, _) = (self.github.transport.clone(), self.work_pulls.targets.clone());
        let asked_with = self.work_pulls.accounts.clone();
        let job = cx.background_executor().spawn(async move { ask(&runtime, &*transport, &accounts, &waiting, targets, repositories) });
        cx.spawn(async move |this, cx| {
            let answers = job.await;
            this.update(cx, |this, cx| {
                this.work_pulls.is_asking = false;
                let current: Vec<AccountKey> = this.github.accounts.accounts().iter().map(account_key).collect();
                if current == asked_with {
                    this.take_pull_answers(answers, cx);
                }
                if current != asked_with || this.work_pulls.entries.values().any(|e| e.is_due) {
                    this.ask_about_pulls_soon(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn take_pull_answers(&mut self, answers: Answers, cx: &mut Context<Self>) {
        let now = now();
        self.work_pulls.targets.extend(answers.targets);
        for key in answers.succeeded {
            self.work_pulls.backoffs.remove(&key);
        }
        for (key, wait) in answers.failed {
            let (failures, until) = self.work_pulls.backoffs.entry(key).or_default();
            *failures += 1;
            *until = now + backoff(*failures, wait).as_secs() as i64;
        }
        let open = (!self.is_on_home() && self.has_repository()).then(|| key_of(&self.path));
        for (branch, answer) in answers.branches {
            // It may have switched to another branch since.
            let Some(entry) = self.work_pulls.entries.get_mut(&branch.worktree).filter(|e| e.branch == branch.name) else { continue };
            entry.last_asked = Some(now);
            let Some((loaded, former_state)) = answer else { continue };
            let is_news = is_news(entry.loaded.as_ref(), &loaded, former_state);
            let pull = match &loaded {
                Loaded::Nothing => None,
                Loaded::NoPullRequest => Some(Pull::None),
                Loaded::Open(pull, _) => Some(Pull::Open(pull.clone())),
                Loaded::Merged(pull) => Some(Pull::Merged(pull.clone())),
            };
            entry.loaded = Some(loaded);
            let is_open = open.as_ref() == Some(&branch.worktree);
            let Some(record) = self.work_record_mut(&branch.worktree) else { continue };
            record.pull = pull;
            if is_news {
                record.happened(&[Activity::PullRequest].into(), is_open, now);
            }
        }
        self.save_work_soon(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use espalier_github::{MergedPullRequest, OpenPullRequest};

    fn head(owner: &str) -> HeadBranch {
        HeadBranch { name: "tides".into(), repository: Some((owner.into(), "Harbor".into())) }
    }

    fn open(number: u64, owner: &str) -> OpenPullRequest {
        OpenPullRequest { number, title: "Tides".into(), updated: 5, head: head(owner), review: None, checks: None }
    }

    fn with(checks: Checks, review: Option<Review>) -> Loaded {
        let changes_requested = review == Some(Review::ChangesRequested);
        Loaded::Open(OpenPull { number: 7, title: String::new(), checks, changes_requested, updated: 0 }, review)
    }

    #[test]
    fn a_branch_s_pull_request_is_from_its_own_repository() {
        let merged = MergedPullRequest { number: 3, head: head("octo"), commit: "tip".into(), base: "main".into(), merged: Some(9) };
        let mut answer = BranchesAnswer { open: vec![vec![open(9, "someone"), open(8, "OCTO"), open(7, "octo")]], merged: vec![vec![merged]], ..Default::default() };
        let number = |answer: &BranchesAnswer, is_gone, known| match loaded(answer, 0, &head("octo"), is_gone, known) {
            Loaded::Open(pull, _) => pull.number,
            Loaded::Merged(pull) => pull.number,
            _ => 0,
        };
        assert_eq!(number(&answer, false, None), 8);
        assert_eq!(number(&answer, false, Some(7)), 7);
        // Deleted on the remote: only a merge is left to tell.
        assert_eq!(number(&answer, true, Some(7)), 3);
        answer.open.clear();
        assert_eq!(number(&answer, false, None), 3);
        answer.default_branch = Some("tides".into());
        assert_eq!(loaded(&answer, 0, &head("octo"), false, None), Loaded::Nothing);
        assert_eq!(loaded(&BranchesAnswer::default(), 0, &head("octo"), false, None), Loaded::NoPullRequest);
        assert_eq!(loaded(&BranchesAnswer::default(), 0, &head("octo"), true, None), Loaded::Nothing);
    }

    #[test]
    fn news_is_what_happened_since_the_last_answer() {
        let pending = with(Checks::Pending, None);
        assert!(!is_news(None, &pending, None));
        assert!(is_news(Some(&Loaded::NoPullRequest), &pending, None));
        assert!(is_news(Some(&pending), &with(Checks::Failing, None), None));
        assert!(!is_news(Some(&with(Checks::Failing, None)), &pending, None));
        assert!(is_news(Some(&pending), &with(Checks::Pending, Some(Review::Approved)), None));
        assert!(!is_news(Some(&with(Checks::Pending, Some(Review::Approved))), &pending, None));
        assert!(is_news(Some(&pending), &Loaded::NoPullRequest, Some(PullRequestState::Closed)));
        assert!(!is_news(Some(&pending), &Loaded::Nothing, None));
    }

    #[test]
    fn a_branch_is_asked_about_sooner_while_something_is_on_its_way() {
        let entry = |loaded, fast_until| Entry { branch: "tides".into(), marker: None, is_due: false, last_asked: Some(1000), fast_until, loaded: Some(loaded) };
        let waits = |entry: &Entry| (1000..3000).find(|now| entry.is_due(*now)).unwrap() - 1000;
        assert_eq!(waits(&entry(with(Checks::Passing, None), 0)), 540);
        assert_eq!(waits(&entry(with(Checks::Pending, None), 0)), 60);
        assert_eq!(waits(&entry(Loaded::NoPullRequest, 1600)), 60);
        assert_eq!(waits(&entry(Loaded::Nothing, 1600)), 540);
        assert_eq!(waits(&Entry { is_due: true, ..entry(Loaded::Nothing, 0) }), 0);
    }
}
