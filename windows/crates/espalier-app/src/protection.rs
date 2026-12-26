// What GitHub allows on the current branch, and who the commit is by: the
// warning under the composer, the hint beside the summary, the author's
// popover (CommitWarnings.swift, AuthorIdentityPopover.swift), and forking a
// repository that can't be pushed to (CreateForkSheet.swift).

use crate::motion::Washed;
use std::collections::HashMap;
use std::path::PathBuf;

use espalier_git::{describe_error, ExecOptions, IdentitySource, UpstreamRemote};
use espalier_github::{
    branch_name_message, encode_component, is_dot_com, is_email_of, preferred_email, Account, Api, ApiError, BranchRules, CommitWarning, Protection, RuleFailures,
};
use espalier_theme::text_style;
use gpui::{div, prelude::*, px, AnyElement, Context, Div, FontWeight, HighlightStyle, InteractiveText, Pixels, Point, StyledText, Task, Window};

use crate::branches::{Notice, Sheet};
use crate::discarding::Confirmed;
use crate::github::Link;
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::repository_settings::RepositoryChoice;
use crate::store::same_path;
use crate::style::{card_shadow, hsla, sans, ThemeExt};
use crate::tooltip::tooltip;
use crate::views::MainWindow;

const POPOVER_WIDTH: f32 = 300.;
const AVATAR: f32 = 20.;

/// What the branch's protection was read for.
#[derive(Clone, PartialEq)]
struct Shown {
    path: PathBuf,
    branch: String,
    /// Its name on GitHub.
    remote_branch: String,
    page: String,
    account: String,
    is_writable: bool,
    /// How often GitHub was read, so it's read again with the rest.
    round: u64,
}

pub(crate) type PopoverAt = (Point<Pixels>, Popover);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Popover {
    Author,
    MessageRules,
}

#[derive(Default)]
pub struct ProtectionState {
    shown: Option<Shown>,
    current: Protection,
    /// Whether the account always bypasses each ruleset read, for `page`.
    rulesets: HashMap<u64, bool>,
    page: String,
    task: Option<Task<()>>,
    pub(crate) popover: Option<PopoverAt>,
    /// The email chosen in the author's popover.
    email: Option<String>,
    /// The new branch's name last asked about, and what GitHub's rules say.
    name: Option<(String, Option<(String, bool)>)>,
    name_task: Option<Task<()>>,
    /// The upstream remote was looked at for this repository and parent.
    upstream: Option<(PathBuf, String)>,
}

/// Forking, step by step. How the fork is used is asked after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForkStep {
    Question,
    Forking,
    Failed(String),
}

/// Where a link in a line goes.
#[derive(Clone)]
pub(crate) enum Go {
    Page(String),
    CreateFork,
    SwitchBranches,
    /// Looks for a missing repository again.
    CheckAgain,
    /// Settings ▸ Integrations.
    Integrations,
}

pub(crate) enum Run {
    Plain(String),
    Bold(String),
    Link(String, Go),
}

enum EmailWarning {
    Misattributed { is_enterprise: bool },
    Disallowed { failures: RuleFailures },
}

/// Who commits here, and what's wrong with it.
struct Author {
    name: String,
    email: Option<String>,
    /// "From @octo on GitHub.com", when it's an account's.
    account: Option<String>,
    problem: Option<String>,
    warning: Option<EmailWarning>,
    /// The account's addresses, when one of them would do better.
    emails: Vec<String>,
    preferred: String,
}

impl Author {
    fn title(&self) -> String {
        match &self.email {
            _ if !self.name.is_empty() => format!("Committing as {}", self.name),
            Some(email) => format!("Committing with {email}"),
            None => "No Author Set".into(),
        }
    }

    fn warning_text(&self) -> Option<String> {
        Some(match self.warning.as_ref()? {
            EmailWarning::Misattributed { is_enterprise } => format!(
                "This email address doesn't match your GitHub{} account. Your commits won't be attributed to you.",
                if *is_enterprise { " Enterprise" } else { "" }
            ),
            EmailWarning::Disallowed { failures } => {
                let count = failures.count();
                let end = match (failures.failed.is_empty(), count) {
                    (false, _) => ".",
                    (true, 1) => ", but you can bypass it.",
                    (true, _) => ", but you can bypass them.",
                };
                format!("This email address fails {count} rule{} for commits on this branch{end}", if count == 1 { "" } else { "s" })
            }
        })
    }
}

/// The message as git would keep it, for the rules that read it.
fn formatted(summary: &str, description: &str, trailers: &[(String, String)]) -> String {
    let mut message = format!("{summary}\n\n{description}").trim_end().to_string();
    message.push('\n');
    if !trailers.is_empty() {
        message.push('\n');
        for (token, value) in trailers {
            message.push_str(&format!("{token}: {value}\n"));
        }
    }
    message
}

/// The branch's rules on GitHub.
fn rules_page(link: &Link, branch: &str) -> String {
    format!("{}/rules/?ref={}", link.web, encode_component(&format!("refs/heads/{branch}")))
}

/// Whether the account's plan leaves this repository without rules: its own
/// private one, on a free plan. Only the current account's plan is known.
fn has_no_rules(link: &Link, account: &Account) -> bool {
    link.is_private && account.login == link.owner && account.plan.as_deref().is_none_or(|p| p == "free")
}

impl MainWindow {
    // MARK: Loading

    /// Reads the current branch's protection when it, its repository or the
    /// account changes, and each time GitHub is read.
    pub(crate) fn follow_protection(&mut self, cx: &mut Context<Self>) {
        self.follow_upstream_remote(cx);
        let next = self.protection_to_read();
        if self.repo.protection.shown == next {
            return;
        }
        let is_same = matches!((&self.repo.protection.shown, &next), (Some(a), Some(b)) if Shown { round: b.round, ..a.clone() } == *b);
        self.repo.protection.shown = next.clone();
        self.repo.protection.task = None;
        if !is_same {
            self.repo.protection.current = Protection::default();
        }
        let (Some(shown), Some(runtime)) = (next.filter(|s| s.is_writable), self.runtime.clone()) else { return };
        let Some((link, account)) = self.github.link.clone().and_then(|l| l.account.clone().map(|a| (l, a))) else { return };
        if self.repo.protection.page != shown.page {
            self.repo.protection.page = shown.page.clone();
            self.repo.protection.rulesets.clear();
        }
        let mut rulesets = self.repo.protection.rulesets.clone();
        let path = shown.path.clone();
        let transport = self.github.transport.clone();
        let task = cx.background_executor().spawn(async move {
            let api = Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport };
            let (owner, name) = &link.own;
            let is_protected = api.is_branch_protected(owner, name, &shown.remote_branch);
            let rules = (api.has_rules() && !has_no_rules(&link, &account)).then(|| {
                let raw = api.branch_rules(owner, name, &shown.remote_branch);
                api.read_rulesets(owner, name, &raw, &mut rulesets);
                let signs = raw.iter().any(|r| r.kind == "required_signatures")
                    && espalier_git::signs_commits(&runtime, &shown.path, &ExecOptions { is_background: true, ..Default::default() });
                BranchRules::new(&raw, &rulesets, signs)
            });
            (Protection { is_protected, rules }, rulesets)
        });
        self.repo.protection.task = Some(cx.spawn(async move |this, cx| {
            let (current, rulesets) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.in_repository(&path, cx, |this, cx| {
                    this.repo.protection.current = current;
                    this.repo.protection.rulesets = rulesets;
                    cx.notify();
                });
            });
        }));
    }

    fn protection_to_read(&self) -> Option<Shown> {
        let link = self.github.link.as_ref()?;
        let account = link.account.as_ref()?.key();
        let snapshot = self.repo.snapshot.as_ref().ok()?;
        let branch = snapshot.status.current_branch.clone()?;
        // A branch that tracks another remote's goes by its own name here.
        let upstream = snapshot.status.current_upstream_branch.as_deref().map(|u| espalier_git::split_upstream(u, &snapshot.remotes));
        let remote_branch = match upstream {
            Some((remote, name)) if snapshot.remotes.first() == Some(&remote) => name,
            _ => branch.clone(),
        };
        // Before GitHub has told of the repository, there's nothing to say.
        (self.github.round > 0).then(|| Shown {
            path: self.repo.path.clone(),
            branch,
            remote_branch,
            page: link.web.clone(),
            account,
            is_writable: link.is_writable,
            round: self.github.round,
        })
    }

    /// Why commits made now may not reach GitHub, with the name it's about.
    fn commit_warning(&self) -> Option<(CommitWarning, String)> {
        let link = self.github.link.as_ref()?;
        let has_changes = !self.changed_files().is_empty();
        if has_changes && !link.is_writable {
            return Some((CommitWarning::NoWriteAccess, link.own.1.clone()));
        }
        let status = &self.repo.snapshot.as_ref().ok()?.status;
        let branch = status.current_branch.clone()?;
        self.repo.protection.current.warning(&branch, status.ahead_behind.is_some(), has_changes).map(|w| (w, branch))
    }

    /// Why the branch's rules refuse a commit made now.
    pub(crate) fn rule_refusal(&self, cx: &Context<Self>) -> Option<String> {
        let snapshot = self.repo.snapshot.as_ref().ok()?;
        let status = &snapshot.status;
        let branch = status.current_branch.clone().unwrap_or_default();
        let email = snapshot.author.as_ref().map(|(_, email)| email.as_str());
        self.repo.protection.current.refusal(&branch, status.ahead_behind.is_some(), &self.typed_message(cx), email)
    }

    fn typed_message(&self, cx: &Context<Self>) -> String {
        let (_, placeholder, summary) = self.composer_facts(cx);
        let description = self.repo.changes.description.read(cx).text().to_string();
        let summary = if summary.is_empty() && description.is_empty() { placeholder.unwrap_or_default() } else { summary };
        let trailers = if self.takes_co_authors() { self.repo.changes.co_authors.trailers() } else { Vec::new() };
        formatted(&summary, &description, &trailers)
    }

    fn message_failures(&self, cx: &Context<Self>) -> Option<RuleFailures> {
        let rules = self.repo.protection.current.rules.as_ref().filter(|r| r.has_message_rules())?;
        Some(rules.message_failures(&self.typed_message(cx))).filter(|f| f.count() > 0)
    }

    // MARK: A new branch's name

    /// What GitHub's rules say of a branch's name, once they've been asked,
    /// and whether it's only a warning.
    pub(crate) fn branch_name_rule(&self, name: &str) -> Option<(String, bool)> {
        self.repo.protection.name.as_ref().filter(|(asked, _)| asked == name)?.1.clone()
    }

    /// Asks about the name in the open sheet, once typing pauses.
    pub(crate) fn follow_branch_name(&mut self, cx: &mut Context<Self>) {
        let (Some(Sheet::NewBranch { name, .. }) | Some(Sheet::RenameBranch { name, .. })) = &self.repo.sheet else {
            if self.repo.protection.name.take().is_some() {
                self.repo.protection.name_task = None;
            }
            return;
        };
        let name = espalier_git::sanitized_ref_name(name.read(cx).text());
        if self.repo.protection.name.as_ref().is_some_and(|(asked, _)| *asked == name) {
            return;
        }
        self.repo.protection.name = Some((name.clone(), None));
        self.repo.protection.name_task = None;
        let Some((link, account)) = self.github.link.clone().and_then(|l| l.account.clone().map(|a| (l, a))) else { return };
        if name.is_empty() || has_no_rules(&link, &account) {
            return;
        }
        let transport = self.github.transport.clone();
        let mut rulesets = if self.repo.protection.page == link.web { self.repo.protection.rulesets.clone() } else { HashMap::new() };
        self.repo.protection.name_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
            let asked = name.clone();
            let task = cx.background_executor().spawn(async move {
                let api = Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport };
                if !api.has_rules() {
                    return None;
                }
                let (owner, repository) = &link.own;
                let mut raw = api.branch_rules(owner, repository, &asked);
                raw.retain(|r| r.kind == "creation" || r.kind == "branch_name_pattern");
                api.read_rulesets(owner, repository, &raw, &mut rulesets);
                branch_name_message(&asked, BranchRules::new(&raw, &rulesets, false).publishing(&asked))
            });
            let said = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some((_, answer)) = this.repo.protection.name.as_mut().filter(|(asked, _)| *asked == name) {
                    *answer = said;
                    cx.notify();
                }
            });
        }));
    }

    // MARK: Forks

    /// Adds a fork's upstream remote, once GitHub has told of its parent.
    fn follow_upstream_remote(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.github.link.as_ref().and_then(|l| l.parent_url.clone()) else { return };
        let looked_at = Some((self.repo.path.clone(), url.clone()));
        if self.repo.protection.upstream == looked_at || self.repo.busy.is_some() {
            return;
        }
        self.repo.protection.upstream = looked_at;
        if self.store.record(&self.repo.path).is_some_and(|r| r.ignores_upstream) {
            return;
        }
        let Some(runtime) = self.runtime.clone() else { return };
        let path = self.repo.path.clone();
        let task = self.locked(path.clone(), cx, {
            let (path, url) = (path.clone(), url.clone());
            move || espalier_git::add_upstream_remote(&runtime, &path, &url, &ExecOptions { is_background: true, ..Default::default() })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(UpstreamRemote::Matches) => {}
                Ok(UpstreamRemote::Added) => {
                    this.in_repository(&path, cx, |this, cx| this.refresh(cx));
                }
                Ok(UpstreamRemote::Elsewhere(current)) => this.ask_about_upstream(path, &current, url, cx),
                Err(error) => log::warn!("Adding the upstream remote failed: {}", describe_error(&error)),
            });
        })
        .detach();
    }

    /// "Upstream Already Exists": the remote isn't the fork's parent.
    fn ask_about_upstream(&mut self, path: PathBuf, current: &str, expected: String, cx: &mut Context<Self>) {
        let Some((parent, _)) = self.github.link.as_ref().filter(|_| same_path(&self.repo.path, &path)).and_then(Link::fork_names) else { return };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.repo.waiting_sheets.push(Sheet::Confirm {
            title: "Upstream Already Exists".into(),
            message: format!(
                "The repository {name} is a fork of {parent}, but its upstream remote points elsewhere.\n\nCurrent: {current}\nExpected: {expected}\n\nWould you like to update the remote to use the expected URL?"
            ),
            button: "Update".into(),
            action: Confirmed::UpdateUpstream(path, expected),
            alternative: None,
        });
        cx.notify();
    }

    pub(crate) fn ignore_upstream(&mut self, path: &std::path::Path) {
        if let Some(record) = self.store.record_mut(path) {
            record.ignores_upstream = true;
            self.store.save();
        }
    }

    pub(crate) fn update_upstream(&mut self, repository: PathBuf, url: String, cx: &mut Context<Self>) {
        self.run(
            "Updating upstream".into(),
            cx,
            move |rt, _, opts| espalier_git::update_upstream_remote(rt, &repository, &url, opts),
            |this, result| {
                if let Err(error) = result {
                    this.fail(&error, None);
                }
            },
        );
    }

    /// Opens "Do you want to fork this repository?" after a push that was
    /// refused because the account can't write. False when that isn't why.
    pub(crate) fn offer_fork(&mut self, error: &espalier_git::GitError) -> bool {
        let is_refused = matches!(error, espalier_git::GitError::Failed { stderr, .. } if stderr.contains("403") || stderr.contains("Permission to ") || stderr.contains("Authentication failed"));
        let can_fork = self.github.link.as_ref().is_some_and(|l| !l.is_writable && l.account.is_some());
        if is_refused && can_fork {
            self.repo.sheet = Some(Sheet::CreateFork(ForkStep::Question));
        }
        is_refused && can_fork
    }

    pub(crate) fn fork_sheet(&self, step: &ForkStep, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let link = self.github.link.as_ref();
        let fork = link.and_then(|l| Some(format!("{}/{}", l.account.as_ref()?.login, l.own.1)));
        let text = || sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text2));
        let content = match step {
            ForkStep::Question => {
                let name = link.map(|l| format!("{}/{}", l.own.0, l.own.1)).unwrap_or_default();
                let lead = format!("You don't have write access to {name}. If you should, ask a repository administrator.");
                div().child(text().child(lead)).children(fork.map(|fork| {
                    let question = format!("Do you want to create a fork of this repository at {fork} to continue?");
                    text().child(crate::lfs::with_bold(question, &fork))
                }))
            }
            ForkStep::Forking => {
                let label = fork.map_or("Creating your fork…".into(), |f| format!("Creating your fork {f}…"));
                div().child(text().flex().items_center().gap(px(8.)).child(self.spinner_in(14., t.col(d.palette.accent))).child(label))
            }
            ForkStep::Failed(message) => {
                div().child(self.icon_line(Icon::StatusInvalid, d.delete, d.delete, message.clone())).children(link.map(|l| {
                    div().flex().child(self.rich_line("fork-on-github", vec![Run::Link("Create the Fork on GitHub".into(), Go::Page(l.web.clone()))], text_style::BODY, cx))
                }))
            }
        };
        let failed = matches!(step, ForkStep::Failed(_));
        self.modal_card(
            "Do you want to fork this repository?".into(),
            None,
            crate::branches::SHEET_STANDARD_WIDTH,
            Some(content.flex().flex_col().gap(px(12.))),
            (!failed).then(|| "Cancel".into()),
            Some(if failed { "Close".into() } else { "Fork This Repository".into() }),
            *step != ForkStep::Forking,
            cx.listener(|this, _, _, cx| this.confirm_sheet(cx)),
            cx,
        )
    }

    /// Forks on GitHub, then points the remotes at the fork.
    pub(crate) fn fork_now(&mut self, cx: &mut Context<Self>) {
        let Some((link, account)) = self.github.link.clone().and_then(|l| l.account.clone().map(|a| (l, a))) else {
            self.repo.sheet = None;
            return;
        };
        let Some(runtime) = self.runtime.clone().filter(|_| self.repo.busy.is_none()) else {
            self.repo.sheet = Some(Sheet::CreateFork(ForkStep::Failed("Another operation is running. Try again when it's done.".into())));
            return;
        };
        self.repo.sheet = Some(Sheet::CreateFork(ForkStep::Forking));
        self.repo.busy = Some("Creating fork".into());
        cx.notify();
        let transport = self.github.transport.clone();
        let path = self.repo.path.clone();
        let task = self.locked(path.clone(), cx, {
            let path = path.clone();
            move || {
                let options = ExecOptions::default();
                espalier_git::check_can_fork(&runtime, &path, &options).map_err(|e| describe_error(&e))?;
                let api = Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport };
                let fork = api.fork(&link.own.0, &link.own.1).map_err(|error| {
                    let why = match error {
                        ApiError::Status { message, .. } => message,
                        ApiError::Unreadable => "GitHub's answer couldn't be read.".into(),
                        _ => "Check your internet connection and try again.".into(),
                    };
                    format!("Creating your fork {}/{} failed. {why}", account.login, link.own.1)
                })?;
                let elsewhere = espalier_git::convert_to_fork(&runtime, &path, &fork.repository.clone_url, &options).map_err(|e| describe_error(&e))?;
                Ok::<_, String>((fork, elsewhere))
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.in_repository(&path.clone(), cx, |this, cx| {
                this.repo.busy = None;
                let is_open = matches!(this.repo.sheet, Some(Sheet::CreateFork(_)));
                match result {
                    Ok((fork, elsewhere)) => {
                        if let Some(record) = this.store.record_mut(&path) {
                            record.remote = Some(fork.repository.clone_url.clone());
                            this.store.save();
                        }
                        let own = format!("{}/{}", fork.repository.owner.login, fork.repository.name);
                        let parent = fork.parent.as_ref().map(|p| format!("{}/{}", p.owner.login, p.name));
                        if is_open {
                            this.repo.sheet = parent.map(|parent| Sheet::ForkUse {
                                is_for_fork: this.store.record(&path).is_some_and(|r| r.contributes_to_fork),
                                path,
                                parent,
                                fork: own,
                            });
                        }
                        if elsewhere.is_some() {
                            // Asked about once GitHub has told of the parent.
                            this.repo.protection.upstream = None;
                        }
                        this.github.accounts_changed();
                        this.reload(cx);
                    }
                    Err(message) if is_open => this.repo.sheet = Some(Sheet::CreateFork(ForkStep::Failed(message))),
                    Err(message) => this.repo.notice = Some(Notice::error(message)),
                }
                cx.notify();
            }));
        })
        .detach();
    }

    // MARK: Drawing

    /// A sentence with bold parts and links.
    pub(crate) fn rich_line(&self, id: &'static str, runs: Vec<Run>, size: f32, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let mut text = String::new();
        let (mut looks, mut links, mut places) = (Vec::new(), Vec::new(), Vec::new());
        for run in runs {
            let start = text.len();
            match run {
                Run::Plain(s) => text.push_str(&s),
                Run::Bold(s) => {
                    text.push_str(&s);
                    looks.push((start..text.len(), HighlightStyle { font_weight: Some(FontWeight(700.)), ..Default::default() }));
                }
                Run::Link(s, go) => {
                    text.push_str(&s);
                    looks.push((start..text.len(), HighlightStyle { color: Some(t.col(d.link)), ..Default::default() }));
                    links.push(start..text.len());
                    places.push(go);
                }
            }
        }
        let this = cx.entity().downgrade();
        let styled = StyledText::new(text).with_highlights(looks);
        sans(div().min_w_0(), &t, size, 400).child(InteractiveText::new(id, styled).on_click(links, move |ix, window, cx| {
            let go = places[ix].clone();
            this.update(cx, |this, cx| match go {
                Go::Page(url) => cx.open_url(&url),
                Go::CreateFork => {
                    this.repo.sheet = Some(Sheet::CreateFork(ForkStep::Question));
                    cx.notify();
                }
                Go::SwitchBranches => this.toggle_branch_popover(None, window, cx),
                Go::CheckAgain => this.check_repository_again(cx),
                Go::Integrations => this.open_settings(Some(crate::settings::Pane::Integrations), cx),
            })
            .ok();
        }))
    }

    /// The composer's one warning about the repository or the branch.
    pub(crate) fn commit_warning_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        const RULES: &str = "Repository rules";
        let (warning, name) = self.commit_warning()?;
        let link = self.github.link.as_ref()?;
        let t = self.theme;
        let d = &t.definition;
        let (before, after) = warning.text();
        let mut runs = match before.strip_prefix(RULES) {
            Some(rest) => vec![Run::Link(RULES.into(), Go::Page(rules_page(link, &name))), Run::Plain(rest.into())],
            None => vec![Run::Plain(before.into())],
        };
        runs.extend([Run::Bold(name), Run::Plain(after.into())]);
        let offer = match warning {
            CommitWarning::NoWriteAccess => Some(("create a fork", Go::CreateFork)),
            w if w.offers_switching() => Some(("switch branches", Go::SwitchBranches)),
            _ => None,
        };
        if let Some((words, go)) = offer {
            runs.extend([Run::Plain(" Want to ".into()), Run::Link(words.into(), go), Run::Plain("?".into())]);
        }
        let (glyph, tint) = if warning.is_error() { (Icon::Failed, d.delete) } else { (Icon::StatusWarning, d.modified) };
        let message = self.rich_line("commit-warning", runs, 12., cx).flex_1().text_color(t.col(d.text));
        Some(if d.is_frost() {
            div().flex().gap(px(8.)).child(div().pt(px(2.)).flex_shrink_0().child(icon(glyph, 12., t.col(tint)))).child(message)
        } else {
            div()
                .min_h(px(40.))
                .pl(px(9.))
                .pr(px(8.))
                .py(px(7.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(d.radii.card))
                .bg(hsla(t.c(tint.at_alpha(0.12, 0.2))))
                .child(div().w(px(18.)).flex_shrink_0().flex().justify_center().child(icon(glyph, 14., t.col(tint))))
                .child(message)
        })
    }

    /// Beside the summary while the message breaks the branch's rules.
    pub(crate) fn message_rules_hint(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let failures = self.message_failures(cx)?;
        let t = self.theme;
        let d = &t.definition;
        let can_bypass = failures.failed.is_empty();
        let (glyph, tint) = if can_bypass { (Icon::StatusWarning, d.modified) } else { (Icon::Failed, d.delete) };
        let help = if can_bypass { "The commit message fails repository rules you can bypass" } else { "The commit message fails repository rules" };
        Some(
            div()
                .id("message-rules")
                .flex_shrink_0()
                .cursor_pointer().icon_wash(self.hover_color())
                .child(icon(glyph, 14., t.col(tint)))
                .when(self.repo.protection.popover.is_none(), |b| b.tooltip(tooltip(&t, help)))
                .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                    this.repo.protection.popover = Some((event.position(), Popover::MessageRules));
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    fn author(&self) -> Author {
        let link = self.github.link.as_ref();
        let account = link.and_then(|l| l.account.as_ref());
        let source = self.commit_identity();
        let mut author = Author { name: String::new(), email: None, account: None, problem: None, warning: None, emails: Vec::new(), preferred: String::new() };
        match source {
            Some((IdentitySource::Unavailable(problem), _)) => {
                author.problem = Some(problem.clone());
                return author;
            }
            Some((IdentitySource::Override { name, email }, from)) => {
                (author.name, author.email) = (name.clone(), Some(email.clone()));
                author.account = Some(from);
            }
            None => match self.repo.snapshot.as_ref().ok().and_then(|s| s.author.clone()) {
                Some((name, email)) => (author.name, author.email) = (name, Some(email)),
                None => return author,
            },
        }
        let email = author.email.clone().unwrap_or_default();
        let failures = self.repo.protection.current.rules.as_ref().map(|r| r.author_failures(&email)).filter(|f| f.count() > 0);
        author.warning = match (failures, account) {
            (Some(failures), _) => Some(EmailWarning::Disallowed { failures }),
            (None, Some(account)) if !is_email_of(account, &email) => Some(EmailWarning::Misattributed { is_enterprise: !is_dot_com(&account.endpoint) }),
            _ => None,
        };
        if let (Some(_), Some(account)) = (&author.warning, account) {
            author.emails = crate::commit_identities::email_choices(std::slice::from_ref(account)).into_iter().map(|(email, _)| email).collect();
            let preferred = preferred_email(account);
            author.preferred = author.emails.iter().find(|e| e.eq_ignore_ascii_case(&preferred)).or(author.emails.first()).cloned().unwrap_or_default();
        }
        author
    }

    /// The author's avatar, with a mark while something is wrong.
    fn author_avatar(&self, author: &Author, size: f32) -> Div {
        let t = self.theme;
        let d = &t.definition;
        div()
            .relative()
            .flex_shrink_0()
            .size(px(size))
            .child(match &author.email {
                Some(email) => self.avatar(&author.name, email, size),
                None => div().child(icon(Icon::Accounts, size, t.col(d.text2))),
            })
            .children((author.warning.is_some() || author.problem.is_some()).then(|| {
                div().absolute().right(px(-4.)).bottom(px(-4.)).child(icon(Icon::StatusWarning, 11., t.col(d.modified)))
            }))
    }

    /// The avatar at the end of the composer's footer: who commits, and a
    /// popover about it.
    pub(crate) fn author_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let author = self.author();
        let t = self.theme;
        div()
            .id("author")
            .flex_shrink_0()
            .cursor_pointer().dims()
            .child(self.author_avatar(&author, AVATAR))
            .when(self.repo.protection.popover.is_none(), |b| b.tooltip(tooltip(&t, author.title())))
            .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                this.repo.protection.email = None;
                this.repo.protection.popover = Some((event.position(), Popover::Author));
                cx.notify();
            }))
            .into_any_element()
    }

    pub(crate) fn close_composer_popover(&mut self) -> bool {
        self.repo.protection.popover.take().is_some()
    }

    pub(crate) fn choose_author_email(&mut self, email: String) {
        self.repo.protection.email = Some(email);
    }

    pub(crate) fn composer_popover(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, popover) = self.repo.protection.popover?;
        let content = match popover {
            Popover::Author => self.author_popover(cx),
            Popover::MessageRules => self.message_rules_popover(&self.message_failures(cx)?, cx),
        };
        let t = self.theme;
        let d = &t.definition;
        let viewport = window.viewport_size();
        let card = div()
            .id("composer-popover")
            .absolute()
            .left((at.x - px(24.)).min(viewport.width - px(POPOVER_WIDTH + 12.)).max(px(12.)))
            .bottom((viewport.height - at.y + px(20.)).max(px(12.)))
            .w(px(POPOVER_WIDTH))
            .p(px(16.))
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .text_color(t.col(d.text))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(content);
        let close = cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
            this.repo.protection.popover = None;
            cx.notify();
        });
        Some(div().id("composer-popover-layer").absolute().inset_0().occlude().on_mouse_down(gpui::MouseButton::Left, close).child(card).into_any_element())
    }

    fn author_popover(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let author = self.author();
        let quiet = |text: String| sans(div(), &t, 12., 400).text_color(t.col(d.text2)).child(text);
        let mut lines = div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(sans(div(), &t, 13., 600).child(author.title()));
        lines = match (&author.email, &author.problem) {
            (Some(email), _) => lines.child(sans(div(), &t, 12., 400).text_color(t.col(d.text2)).child(crate::selectable::selectable(&t, "author-email", email.clone()))).children(author.account.clone().map(quiet)),
            (None, Some(problem)) => lines.child(quiet(problem.clone())),
            (None, None) => lines.child(quiet("Set your name and email in Git settings.".into())),
        };
        let mut content = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().flex().items_center().gap(px(8.)).child(self.author_avatar(&author, AVATAR * 2.)).child(lines));
        if let Some(warning) = author.warning_text() {
            content = content.child(self.icon_line(Icon::StatusWarning, d.modified, d.text, warning));
            if !author.emails.is_empty() {
                let chosen = self.repo.protection.email.clone().unwrap_or(author.preferred.clone());
                let entries = author.emails.iter().map(|email| {
                    MenuEntry::choice(email, "", *email == chosen, MenuAction::ChooseInRepositorySheet(RepositoryChoice::AuthorEmail(email.clone())))
                });
                let is_accounts = author.account.is_some();
                let help = if is_accounts { "Use this address for every repository that commits as this account" } else { "Use this address as the email in your global Git config" };
                let update = div()
                    .id("update-email")
                    .h(px(espalier_theme::metrics::control::SMALL))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .cursor_pointer().dims()
                    .bg(t.col(d.palette.prominent))
                    .text_color(t.col(d.palette.prominent_text))
                    .tooltip(tooltip(&t, help))
                    .on_click({
                        let email = chosen.clone();
                        cx.listener(move |this, _, _, cx| this.update_author_email(&email, cx))
                    })
                    .child("Update Email");
                content = content.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(quiet("Your Account Emails".into()))
                        .child(self.sheet_pop_up("account-emails", chosen.clone(), entries.collect(), cx).min_w_0().overflow_hidden())
                        .child(sans(div(), &t, 12., d.prominent_button_weight).flex().justify_end().child(update)),
                );
            }
        }
        let settings = author.account.is_none().then(|| {
            self.small_button("author-repository-settings", "Repository Settings…").on_click(cx.listener(|this, _, _, cx| {
                this.repo.protection.popover = None;
                this.open_repository_settings(this.repo.path.clone(), cx);
                cx.notify();
            }))
        });
        let git = self.small_button("author-git-settings", "Git Settings…").on_click(cx.listener(|this, _, _, cx| {
            this.repo.protection.popover = None;
            this.open_settings(Some(crate::settings::Pane::Git), cx);
            cx.notify();
        }));
        content.child(div().flex().justify_end().gap(px(8.)).children(settings).child(git))
    }

    /// Changes the address the author's popover warns about: the account's
    /// where it commits as its account, else git's global one.
    fn update_author_email(&mut self, email: &str, cx: &mut Context<Self>) {
        self.repo.protection.popover = None;
        if let Some(key) = self.identity_key() {
            let email = email.to_string();
            self.change_preferences(
                |p| {
                    if let Some(identity) = p.identities.iter_mut().find(|i| i.key == key) {
                        (identity.email, identity.email_edited) = (email, true);
                    }
                },
                cx,
            );
        } else if let Some(runtime) = &self.runtime {
            match espalier_git::set_global_value(runtime, &self.repo.path, "user.email", email, &ExecOptions::default()) {
                Ok(()) => self.refresh(cx),
                Err(error) => self.fail(&error, None),
            }
        }
        cx.notify();
    }

    fn message_rules_popover(&self, failures: &RuleFailures, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let link = self.github.link.as_ref();
        let branch = self.repo.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone());
        let list = |ids: &'static str, title: &'static str, rules: &[(String, u64)], cx: &mut Context<Self>| {
            (!rules.is_empty()).then(|| {
                let mut list = div().flex().flex_col().gap(px(4.)).child(sans(div(), &t, 11., 600).child(title));
                for (ix, (description, ruleset)) in rules.iter().enumerate() {
                    let run = match link {
                        Some(link) => Run::Link(description.clone(), Go::Page(format!("{}/rules/{ruleset}", link.web))),
                        None => Run::Plain(description.clone()),
                    };
                    let bullet = sans(div(), &t, 12., 400).text_color(t.col(t.definition.text2)).child("•");
                    list = list.child(div().id((ids, ix)).flex().gap(px(4.)).child(bullet).child(self.rich_line(ids, vec![run], 12., cx).flex_1()));
                }
                list
            })
        };
        let all = link.zip(branch).map(|(link, branch)| Run::Link("View all rulesets for this branch".into(), Go::Page(rules_page(link, &branch))));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(sans(div(), &t, 13., 600).child("Commit Message Rule Failures"))
            .child(sans(div(), &t, 12., 400).child(failures.summary("This commit message").unwrap_or_default()))
            .children(all.map(|run| self.rich_line("all-rulesets", vec![run], 12., cx)))
            .children(list("failed-rules", "Failed Rules", &failures.failed, cx))
            .children(list("bypassed-rules", "Bypassed Rules", &failures.bypassed, cx))
    }
}

/// The accent wash behind the composer's field with focus.
pub(crate) fn focus_wash(t: &espalier_theme::Theme, is_first: bool) -> Div {
    let d = &t.definition;
    let wash = div().absolute().inset_0().bg(hsla(t.accent_faint()));
    if d.is_frost() {
        wash.when(is_first, |w| w.rounded_t(px(d.radii.card)))
    } else {
        wash.left(px(4.)).right(px(4.)).when(is_first, |w| w.top(px(4.))).rounded(px(d.radii.row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_read_the_message_as_git_keeps_it() {
        assert_eq!(formatted("Fix", "", &[]), "Fix\n");
        assert_eq!(formatted("Fix", "Why.\n\n", &[("Co-Authored-By".into(), "A <a@b>".into())]), "Fix\n\nWhy.\n\nCo-Authored-By: A <a@b>\n");
    }
}
