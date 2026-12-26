// Cloning: the Clone sheet with an account's repositories or a URL
// (CloneSheet.swift, CloneableRepositoryList.swift), the clones that run
// (CloneCoordinator.swift), and what the window shows meanwhile
// (CloningRepositoryView.swift).

use crate::motion::Washed;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use espalier_git::{clone_folder_name, clone_repository, describe_error, parse_remote, parse_repository_identifier, validate_clone_path, CloneProgress, ExecOptions, GitError, Stop};
use espalier_github::{group_by_owner, is_dot_com, resolve_clone, Account, Api, CloneInfo, Named, OwnerGroup, Repository};
use espalier_theme::{metrics, text_style};
use gpui::{div, prelude::*, px, uniform_list, AnyElement, Context, Div, Entity, Focusable, ScrollStrategy, UniformListScrollHandle, Window};
use serde::{Deserialize, Serialize};

use crate::branches::{CapsuleKind, Sheet, SHEET_STANDARD_WIDTH};
use crate::discarding::Confirmed;
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::messages::Tiles;
use crate::repository_settings::RepositoryChoice;
use crate::store::{default_location, same_path};
use crate::style::{card_shadow, mono, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, ListKey, TextField};
use crate::views::MainWindow;

const LIST_HEIGHT: f32 = 240.;
/// Between a sheet's parts.
const SPACING: f32 = 12.;
const GLYPH_WIDTH: f32 = 18.;
const GROUP_AVATAR: f32 = 18.;
const BAR_HEIGHT: f32 = 3.;
const BAR_TRACK: f32 = 0.18;
/// How much of the bar moves along it while how far it is isn't known, and
/// a sweep's time.
const BAR_SEGMENT: f32 = 0.3;
const SWEEP: std::time::Duration = std::time::Duration::from_millis(1400);
const POLL: std::time::Duration = std::time::Duration::from_millis(100);

// MARK: What runs

#[derive(Clone, Debug)]
pub struct CloneRequest {
    pub url: String,
    pub path: PathBuf,
    pub default_branch: Option<String>,
    /// The account whose list it was picked from.
    pub account: Option<String>,
    /// The link that asked for it, gone on with after.
    pub link: Option<crate::external::PendingLink>,
    /// The missing repository it brings back is in the list already.
    pub is_again: bool,
}

pub struct CloneTask {
    id: u64,
    pub(crate) request: CloneRequest,
    progress: CloneProgress,
    is_cancelling: bool,
    stop: Stop,
}

#[derive(Default)]
struct AccountList {
    repositories: Vec<Repository>,
    is_loading: bool,
    has_failed: bool,
}

#[derive(Default)]
pub struct Cloning {
    pub(crate) tasks: Vec<CloneTask>,
    /// The clone the window shows.
    shown: Option<u64>,
    last_id: u64,
    /// Each account's repositories, by its key.
    lists: HashMap<String, AccountList>,
    /// The account last picked in the sheet, for as long as the app runs.
    account: Option<String>,
    start: Option<StartList>,
    /// Opens Clone with a URL, or Create for a folder, at the next draw.
    opens: Option<String>,
    pub(crate) creates_in: Option<PathBuf>,
    /// Quits once the clones it cancelled are gone.
    quits: bool,
}

/// Get Started's list.
struct StartList {
    list: RepositoryPick,
    account: Option<String>,
}

// MARK: The sheet

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CloneSource {
    #[default]
    GitHub,
    Url,
}

/// A filtered list of an account's repositories, and the one picked.
#[derive(Clone)]
struct RepositoryPick {
    filter: Entity<TextField>,
    /// By its URL.
    selected: Option<String>,
    scroll: UniformListScrollHandle,
}

/// What one of the sheet's sources has.
#[derive(Clone)]
struct Tab {
    url: Entity<TextField>,
    path: Entity<TextField>,
    /// The URL the path last followed.
    followed: String,
    /// The URL and path the problem is about.
    checked: Option<(String, String)>,
    problem: Option<String>,
}

#[derive(Clone)]
pub struct CloneSheet {
    pub(crate) source: CloneSource,
    tabs: [Tab; 2],
    list: RepositoryPick,
    /// The account whose repositories are listed.
    account: Option<String>,
    initial_path: String,
    pub(crate) is_resolving: bool,
    pub(crate) link: Option<crate::external::PendingLink>,
}

impl CloneSheet {
    fn tab(&self) -> &Tab {
        &self.tabs[self.source as usize]
    }

    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.source as usize]
    }

    pub(crate) fn path_field(&self) -> &Entity<TextField> {
        &self.tab().path
    }

    /// The folder's checked again, which may have changed.
    pub(crate) fn check_again(&mut self) {
        for tab in &mut self.tabs {
            tab.checked = None;
        }
    }

    pub(crate) fn can_clone(&self, cx: &gpui::App) -> bool {
        let tab = self.tab();
        let is_ready = self.source == CloneSource::Url || self.account.is_some();
        is_ready && !self.is_resolving && tab.problem.is_none() && !tab.url.read(cx).text().trim().is_empty() && !tab.path.read(cx).text().is_empty()
    }
}

/// The clone path after the URL changes (clonePath): the repository's name
/// replaces the last one it put there, or is added to a plain folder.
fn follow_url(path: &str, previous_url: &str, url: &str) -> String {
    let path_buf = PathBuf::from(path);
    let name = clone_folder_name(url);
    if let Some(previous) = clone_folder_name(previous_url) {
        if path_buf.file_name().is_some_and(|n| n.to_string_lossy() == previous) {
            let parent = path_buf.parent().map(Path::to_path_buf).unwrap_or_default();
            return name.map_or(parent.clone(), |name| parent.join(name)).to_string_lossy().into_owned();
        }
        return path.to_string();
    }
    match name {
        Some(name) => path_buf.join(name).to_string_lossy().into_owned(),
        None => path.to_string(),
    }
}

/// A line of the list.
#[derive(Clone)]
enum Line {
    Owner(espalier_github::Owner, bool),
    Repository(Box<Repository>),
}

fn lines(groups: Vec<OwnerGroup>) -> Vec<Line> {
    groups
        .into_iter()
        .flat_map(|g| std::iter::once(Line::Owner(g.owner, g.is_own)).chain(g.repositories.into_iter().map(|r| Line::Repository(Box::new(r)))))
        .collect()
}

/// Which of the lists.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Sheet,
    Start,
}

/// "GitHub.com" or an Enterprise server's name.
fn server_name(account: &Account) -> String {
    if is_dot_com(&account.endpoint) { "GitHub.com".into() } else { account.host() }
}

impl MainWindow {
    // MARK: Opening the sheet

    fn repository_pick(&self, shown: Shown, cx: &mut Context<Self>) -> RepositoryPick {
        let look = FieldLook::body(&self.theme);
        let filter = cx.new(|cx| {
            let mut field = TextField::new(cx, "Filter your repositories", false, look).searching();
            field.set_completing(true);
            field
        });
        cx.subscribe(&filter, move |this, _, event, cx| {
            match event {
                FieldEvent::Key(key @ (ListKey::Up | ListKey::Down)) => this.step_cloneable(shown, matches!(key, ListKey::Down), cx),
                FieldEvent::Submit | FieldEvent::Next | FieldEvent::Key(ListKey::Accept) => this.activate_cloneable(shown, cx),
                FieldEvent::Key(ListKey::Close) => return this.close_front(cx),
                _ => {}
            }
            cx.notify();
        })
        .detach();
        RepositoryPick { filter, selected: None, scroll: UniformListScrollHandle::new() }
    }

    pub(crate) fn open_clone_sheet(&mut self, url: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        let initial_path = self.store.last_clone_location.clone().unwrap_or_else(default_location).to_string_lossy().into_owned();
        let tab = |cx: &mut Context<Self>| Tab {
            url: self.plain_field("URL or username/repository", "", cx),
            path: self.plain_field("", &initial_path, cx),
            followed: String::new(),
            checked: None,
            problem: None,
        };
        let tabs = [tab(cx), tab(cx)];
        let source = if url.is_some() { CloneSource::Url } else { self.store.clone_source };
        if let Some(url) = url {
            tabs[1].url.update(cx, |f, cx| f.set_text(&url, cx));
        }
        let list = self.repository_pick(Shown::Sheet, cx);
        let focused = if source == CloneSource::Url { &tabs[1].url } else { &list.filter };
        window.focus(&focused.focus_handle(cx), cx);
        self.repo.sheet = Some(Sheet::CloneRepository(Box::new(CloneSheet { source, tabs, list, account: None, initial_path, is_resolving: false, link: None })));
        cx.notify();
    }

    fn choose_clone_source(&mut self, source: CloneSource, cx: &mut Context<Self>) {
        self.store.clone_source = source;
        self.store.save();
        if let Some(Sheet::CloneRepository(sheet)) = &mut self.repo.sheet {
            sheet.source = source;
            let focused = if source == CloneSource::Url { &sheet.tabs[1].url } else { &sheet.list.filter };
            self.pending_focus = Some(focused.focus_handle(cx));
        }
        cx.notify();
    }

    /// GitHub.com's accounts, then the other servers'.
    pub(crate) fn picker_accounts(&self) -> Vec<Account> {
        let (mut accounts, mut others): (Vec<Account>, Vec<Account>) = self.github.accounts.accounts().iter().cloned().partition(|a| is_dot_com(&a.endpoint));
        others.sort_by_key(|a| a.host());
        accounts.append(&mut others);
        accounts
    }

    pub(crate) fn choose_clone_account(&mut self, key: String, is_start: bool, cx: &mut Context<Self>) {
        match self.cloning.start.as_mut().filter(|_| is_start) {
            Some(start) => {
                start.account = Some(key);
                start.list.selected = None;
            }
            None => self.cloning.account = Some(key),
        }
        cx.notify();
    }

    // MARK: Following what's typed

    /// Keeps the sheet and Get Started's list up to date, before each draw.
    pub(crate) fn follow_cloning(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(url) = self.cloning.opens.take() {
            self.open_clone_sheet(Some(url), window, cx);
        }
        if let Some(folder) = self.cloning.creates_in.take_if(|_| self.repo.sheet.is_none()) {
            self.open_create_sheet(Some(folder), window, cx);
        }
        let accounts = self.picker_accounts();
        self.cloning.lists.retain(|key, _| accounts.iter().any(|a| a.key() == *key));
        let pick = |wanted: &Option<String>| accounts.iter().find(|a| Some(a.key()) == *wanted).or(accounts.first()).cloned();
        let starts = !self.has_repository() && self.shown_clone().is_none();
        if starts && self.cloning.start.is_none() {
            self.cloning.start = Some(StartList { list: self.repository_pick(Shown::Start, cx), account: None });
        } else if !starts {
            self.cloning.start = None;
        }
        let mut listed = None;
        if let Some(start) = &mut self.cloning.start {
            listed = pick(&start.account);
            start.account = listed.as_ref().map(Account::key);
        }
        let mut check = None;
        if let Some(Sheet::CloneRepository(sheet)) = &mut self.repo.sheet {
            let account = pick(&self.cloning.account);
            let key = account.as_ref().map(Account::key);
            if sheet.account != key {
                sheet.account = key;
                sheet.list.selected = None;
                sheet.list.filter.update(cx, |f, cx| f.set_text("", cx));
                sheet.tabs[0].url.update(cx, |f, cx| f.set_text("", cx));
            }
            if sheet.source == CloneSource::GitHub {
                listed = listed.or(account);
            }
            let initial = sheet.initial_path.clone();
            let tab = sheet.tab_mut();
            let url = tab.url.read(cx).text().to_string();
            let mut path = tab.path.read(cx).text().to_string();
            if url != tab.followed {
                path = follow_url(&path, &tab.followed, &url);
                tab.followed = url.clone();
                tab.path.update(cx, |f, cx| f.set_text(&path, cx));
            }
            let key = (url, path);
            if tab.checked.as_ref() != Some(&key) {
                if tab.checked.is_some() {
                    tab.problem = None;
                }
                let is_untouched = key.1.is_empty() || (key.1 == initial && key.0.is_empty());
                check = (!is_untouched).then(|| key.clone());
                tab.checked = Some(key);
            }
        }
        if let Some(account) = listed {
            if !self.cloning.lists.contains_key(&account.key()) {
                self.load_cloneable(account, cx);
            }
        }
        if let Some(key) = check {
            // A folder on a server that's away takes long to look at.
            let path = PathBuf::from(&key.1);
            let task = cx.background_executor().spawn(async move { validate_clone_path(&path).err() });
            cx.spawn(async move |this, cx| {
                let problem = task.await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(Sheet::CloneRepository(sheet)) = &mut this.repo.sheet {
                        for tab in sheet.tabs.iter_mut().filter(|t| t.checked.as_ref() == Some(&key)) {
                            tab.problem = problem.clone();
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// Reads the account's repositories, each page as it comes.
    fn load_cloneable(&mut self, account: Account, cx: &mut Context<Self>) {
        let key = account.key();
        let list = self.cloning.lists.entry(key.clone()).or_default();
        if list.is_loading {
            return;
        }
        list.is_loading = true;
        list.has_failed = false;
        let transport = self.github.transport.clone();
        let (sender, pages) = async_channel::unbounded::<Vec<Repository>>();
        let task = cx.background_executor().spawn(async move {
            let api = Api { endpoint: &account.endpoint, token: &account.token, transport: &*transport };
            api.repositories(&mut |page| _ = sender.send_blocking(page)).is_ok()
        });
        cx.spawn(async move |this, cx| {
            let mut fresh: Vec<Repository> = Vec::new();
            while let Ok(page) = pages.recv().await {
                for repository in page {
                    if !fresh.iter().any(|r| r.clone_url == repository.clone_url) {
                        fresh.push(repository);
                    }
                }
                let _ = this.update(cx, |this, cx| {
                    if let Some(list) = this.cloning.lists.get_mut(&key) {
                        // What was listed stays until it's known to be gone.
                        for repository in &fresh {
                            match list.repositories.iter_mut().find(|r| r.clone_url == repository.clone_url) {
                                Some(known) => known.clone_from(repository),
                                None => list.repositories.push(repository.clone()),
                            }
                        }
                        cx.notify();
                    }
                });
            }
            let is_whole = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(list) = this.cloning.lists.get_mut(&key) {
                    if is_whole {
                        list.repositories = fresh;
                    }
                    list.is_loading = false;
                    list.has_failed = !is_whole;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    // MARK: Picking a repository

    fn pick_of(&self, shown: Shown) -> Option<(&RepositoryPick, Account)> {
        let (list, key) = match (shown, &self.repo.sheet, &self.cloning.start) {
            (Shown::Sheet, Some(Sheet::CloneRepository(sheet)), _) => (&sheet.list, &sheet.account),
            (Shown::Start, _, Some(start)) => (&start.list, &start.account),
            _ => return None,
        };
        let account = self.github.accounts.accounts().iter().find(|a| Some(a.key()) == *key)?;
        Some((list, account.clone()))
    }

    fn cloneable_lines(&self, shown: Shown, cx: &gpui::App) -> Vec<Line> {
        let Some((list, account)) = self.pick_of(shown) else { return Vec::new() };
        let repositories = self.cloning.lists.get(&account.key()).map_or(&[][..], |l| &l.repositories);
        lines(group_by_owner(repositories, &account.login, list.filter.read(cx).text()))
    }

    fn select_cloneable(&mut self, shown: Shown, url: String, cx: &mut Context<Self>) {
        match (shown, &mut self.repo.sheet, &mut self.cloning.start) {
            (Shown::Sheet, Some(Sheet::CloneRepository(sheet)), _) if !sheet.is_resolving => {
                sheet.tabs[0].url.update(cx, |f, cx| f.set_text(&url, cx));
                sheet.list.selected = Some(url);
            }
            (Shown::Start, _, Some(start)) => start.list.selected = Some(url),
            _ => {}
        }
        cx.notify();
    }

    fn step_cloneable(&mut self, shown: Shown, forward: bool, cx: &mut Context<Self>) {
        let lines = self.cloneable_lines(shown, cx);
        let Some((list, _)) = self.pick_of(shown) else { return };
        let rows: Vec<(usize, &String)> = lines
            .iter()
            .enumerate()
            .filter_map(|(ix, line)| match line {
                Line::Repository(r) => Some((ix, &r.clone_url)),
                Line::Owner(..) => None,
            })
            .collect();
        let Some(last) = rows.len().checked_sub(1) else { return };
        let at = rows.iter().position(|(_, url)| Some(*url) == list.selected.as_ref());
        let next = match at {
            Some(ix) if forward => (ix + 1).min(last),
            Some(ix) => ix.saturating_sub(1),
            None => if forward { 0 } else { last },
        };
        // The first row keeps its owner in view.
        list.scroll.scroll_to_item(if next == 0 { 0 } else { rows[next].0 }, ScrollStrategy::Nearest);
        let url = rows[next].1.clone();
        self.select_cloneable(shown, url, cx);
    }

    /// Clones the one picked: Return, and a double-click.
    fn activate_cloneable(&mut self, shown: Shown, cx: &mut Context<Self>) {
        match shown {
            Shown::Sheet => self.confirm_sheet(cx),
            Shown::Start => {
                let url = self.cloning.start.as_ref().and_then(|s| s.list.selected.clone());
                self.cloning.opens = url;
            }
        }
        cx.notify();
    }

    // MARK: Cloning

    /// Clone's default button: looks up what to clone, then closes the
    /// sheet and clones in the window.
    pub(crate) fn resolve_and_clone(&mut self, mut sheet: Box<CloneSheet>, cx: &mut Context<Self>) {
        let (typed, path) = (sheet.tab().url.read(cx).text().trim().to_string(), PathBuf::from(sheet.tab().path.read(cx).text().trim()));
        let account = sheet.account.clone().filter(|_| sheet.source == CloneSource::GitHub);
        let accounts = self.github.accounts.accounts().to_vec();
        let transport = self.github.transport.clone();
        sheet.is_resolving = true;
        for tab in &sheet.tabs {
            for field in [&tab.url, &tab.path] {
                field.update(cx, |f, cx| f.set_read_only(true, cx));
            }
        }
        let asked_from = sheet.list.filter.entity_id();
        self.repo.sheet = Some(Sheet::CloneRepository(sheet));
        let task = cx.background_executor().spawn({
            let (typed, path, account) = (typed.clone(), path.clone(), account.clone());
            async move {
                validate_clone_path(&path)?;
                let identifier = parse_repository_identifier(&typed);
                let host = identifier.as_ref().and_then(|i| i.hostname.clone()).map(|h| crate::account_repositories::host_of_remote(&h));
                let is_ssh = host.is_some() && !typed.starts_with("http") && !typed.starts_with("git:");
                let named = identifier.as_ref().map(|i| Named { host: host.as_deref(), owner: &i.owner, name: &i.name, is_ssh });
                let chosen = accounts.iter().find(|a| Some(a.key()) == account);
                resolve_clone(&*transport, &accounts, chosen, &typed, named)
            }
        });
        cx.spawn(async move |this, cx| {
            let resolved: Result<CloneInfo, String> = task.await;
            let _ = this.update(cx, |this, cx| {
                // Cancelling closed it.
                let Some(Sheet::CloneRepository(sheet)) = this.repo.sheet.as_mut().filter(|s| matches!(s, Sheet::CloneRepository(s) if s.list.filter.entity_id() == asked_from)) else { return };
                match resolved {
                    Ok(info) => {
                        // Another repository's address may have been typed.
                        let link = sheet.link.take().filter(|l| l.link.url == typed);
                        this.repo.sheet = None;
                        this.begin_clone(CloneRequest { url: info.url, path, default_branch: info.default_branch, account, link, is_again: false }, cx);
                    }
                    Err(problem) => {
                        sheet.is_resolving = false;
                        sheet.tab_mut().problem = Some(problem);
                        for tab in &sheet.tabs {
                            for field in [&tab.url, &tab.path] {
                                field.update(cx, |f, cx| f.set_read_only(false, cx));
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn begin_clone(&mut self, request: CloneRequest, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else { return };
        let problem = match self.clone_into(&request.path) {
            Some(other) => Some(format!("Espalier is already cloning into {}.", other.request.path.display())),
            None => validate_clone_path(&request.path).err(),
        };
        if let Some(message) = problem {
            self.ask_to_retry(message, request);
            return cx.notify();
        }
        if !request.is_again {
            self.store.last_clone_location = request.path.parent().map(Path::to_path_buf);
            self.store.save();
        }
        self.cloning.last_id += 1;
        let id = self.cloning.last_id;
        let stop = Stop::default();
        let progress = CloneProgress { fraction: 0., description: format!("Cloning into {}", request.path.display()) };
        self.popover = None;
        self.palette = None;
        self.cloning.shown = Some(id);
        self.cloning.tasks.push(CloneTask { id, request: request.clone(), progress, is_cancelling: false, stop: stop.clone() });
        // Git signs in with its account from the first.
        self.follow_prompts(cx);
        cx.notify();

        let latest: Arc<Mutex<Option<CloneProgress>>> = Arc::default();
        let task = cx.background_executor().spawn({
            let latest = latest.clone();
            async move {
                let options = ExecOptions { stop: Some(stop), ..Default::default() };
                clone_repository(&runtime, &request.url, &request.path, request.default_branch.as_deref(), &options, &mut |p| {
                    *latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
                })
            }
        });
        cx.spawn(async move |this, cx| {
            let mut task = std::pin::pin!(task);
            loop {
                let finished = first_of(&mut task, cx.background_executor().timer(POLL)).await;
                let progress = latest.lock().unwrap_or_else(|e| e.into_inner()).take();
                let is_open = this.update(cx, |this, cx| {
                    if let (Some(progress), Some(task)) = (progress, this.cloning.tasks.iter_mut().find(|t| t.id == id)) {
                        task.progress = progress;
                        cx.notify();
                    }
                });
                match finished {
                    Some(result) => {
                        let _ = this.update(cx, |this, cx| this.finish_clone(id, result, cx));
                        break;
                    }
                    None if is_open.is_err() => break,
                    None => {}
                }
            }
        })
        .detach();
    }

    fn finish_clone(&mut self, id: u64, result: Result<(), GitError>, cx: &mut Context<Self>) {
        let Some(at) = self.cloning.tasks.iter().position(|t| t.id == id) else { return };
        let task = self.cloning.tasks.remove(at);
        let was_shown = self.cloning.shown == Some(id);
        if was_shown {
            // What was there before, unless the clone takes its place.
            self.cloning.shown = None;
        }
        cx.notify();
        let CloneRequest { path, account, link, is_again, .. } = task.request.clone();
        match result {
            Ok(()) => {
                let is_missing_here = is_again && same_path(&path, &self.repo.path);
                if was_shown || link.is_some() || is_missing_here {
                    if !self.open_repository(&path, cx) {
                        return;
                    }
                } else if let Some(runtime) = &self.runtime {
                    let remote = crate::work::remote_url(runtime, &path);
                    self.store.preferences.watched_folder_exclusions.retain(|p| !same_path(p, &path));
                    if self.store.record(&path).is_none() {
                        self.store.repositories.push(crate::store::RepositoryRecord { path: path.clone(), remote, ..Default::default() });
                    }
                    self.read_soon(&path, false, cx);
                }
                if let Some(record) = self.store.record_mut(&path).filter(|_| account.is_some()) {
                    record.account = account;
                }
                self.store.save();
                if !is_again {
                    self.ready_link = link;
                    self.asks_fork_use = was_shown.then(|| self.repo.path.clone());
                    self.offer_lfs(vec![path], cx);
                }
            }
            Err(GitError::Stopped) => {}
            Err(error) => self.ask_to_retry(describe_error(&error), task.request),
        }
        if self.cloning.quits && self.cloning.tasks.is_empty() {
            cx.quit();
        }
    }

    fn ask_to_retry(&mut self, message: String, request: CloneRequest) {
        let name = parse_remote(&request.url).map(|r| r.name).or_else(|| clone_folder_name(&request.url)).unwrap_or_else(|| crate::home::repository_name(&request.path));
        self.repo.waiting_sheets.push(Sheet::Confirm {
            title: "Clone Failed".into(),
            message: format!("{message}\n\nWould you like to retry cloning {name}?"),
            button: "Retry Clone".into(),
            action: Confirmed::RetryClone(Box::new(request)),
            alternative: None,
        });
    }

    pub(crate) fn cancel_clone(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(task) = self.cloning.tasks.iter_mut().find(|t| t.id == id) {
            task.is_cancelling = true;
            task.stop.cancel();
        }
        cx.notify();
    }

    /// Cancels every clone, and quits when what they cloned is gone.
    pub(crate) fn quit_now(&mut self, cx: &mut Context<Self>) {
        for id in self.cloning.tasks.iter().map(|t| t.id).collect::<Vec<_>>() {
            self.cancel_clone(id, cx);
        }
        if self.cloning.tasks.is_empty() {
            cx.quit();
        } else {
            self.cloning.quits = true;
        }
    }

    /// Whether quitting would cancel a clone.
    pub(crate) fn is_cloning(&self) -> bool {
        self.cloning.tasks.iter().any(|t| !t.is_cancelling)
    }

    pub(crate) fn clone_into(&self, path: &Path) -> Option<&CloneTask> {
        self.cloning.tasks.iter().find(|t| same_path(&t.request.path, path))
    }

    pub(crate) fn shown_clone(&self) -> Option<&CloneTask> {
        self.cloning.tasks.iter().find(|t| Some(t.id) == self.cloning.shown)
    }

    pub(crate) fn hide_clone(&mut self) {
        self.cloning.shown = None;
    }

    /// Shows the clone that's writing to `path`. Answers whether one is.
    pub(crate) fn show_clone_into(&mut self, path: &Path) -> bool {
        let id = self.clone_into(path).map(|t| t.id);
        if id.is_some() {
            self.cloning.shown = id;
        }
        id.is_some()
    }

    // MARK: Drawing

    pub(crate) fn cloning_view(&self, task: &CloneTask, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let accent = d.palette.accent;
        let fraction = task.progress.fraction.clamp(0., 1.);
        let track = div().relative().w_full().h(px(BAR_HEIGHT)).rounded_full().overflow_hidden().child(div().absolute().size_full().bg(t.col(accent).opacity(BAR_TRACK)));
        let bar = if fraction > 0. {
            track.child(div().absolute().h_full().rounded_full().bg(t.col(accent)).w(gpui::relative(fraction)))
        } else {
            use gpui::AnimationExt;
            let segment = div().absolute().h_full().rounded_full().bg(t.col(accent)).w(gpui::relative(BAR_SEGMENT));
            let sweep = gpui::Animation::new(SWEEP).repeat().with_easing(|x| x * x * (3. - 2. * x));
            track.child(segment.with_animation("clone-sweep", sweep, |s, at| s.left(gpui::relative((1. + BAR_SEGMENT) * at - BAR_SEGMENT))))
        };
        let status = if task.is_cancelling { "Stopping the clone and removing what it cloned…".to_string() } else { task.progress.description.clone() };
        let (size, weight) = if d.is_frost() { (17., 600) } else { (22., 700) };
        let id = task.id;
        let cancel = self.capsule_button(
            "cancel-clone",
            if task.is_cancelling { "Cancelling…".into() } else { "Cancel Clone".into() },
            CapsuleKind::Secondary,
            cx.listener(move |this, _, _, cx| this.cancel_clone(id, cx)),
        );
        let column = div()
            .w_full()
            .max_w(px(620.))
            .p(px(metrics::INSET_LARGE * 2.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .child(div().pb(px(metrics::INSET_SMALL)).child(self.message_symbol(Icon::ArrowDown, Some(accent), Some(Tiles::Drop))))
            .child(sans(div().max_w_full().truncate(), &t, size, weight).text_color(t.col(d.text)).child(format!("Cloning {}", crate::home::repository_name(&task.request.path))))
            .child(bar)
            .child(sans(div().max_w_full().truncate(), &t, 12., 400).text_color(t.col(d.text3)).child(status))
            .child(div().pt(px(4.)).when(task.is_cancelling, |b| b.opacity(0.45)).child(cancel));
        div().flex_1().min_h_0().flex().items_center().justify_center().child(column)
    }

    /// The accounts' pop-up, where there are several.
    fn clone_account_picker(&self, id: &'static str, chosen: Option<&str>, is_start: bool, cx: &mut Context<Self>) -> Option<Div> {
        let accounts = self.picker_accounts();
        if accounts.len() < 2 {
            return None;
        }
        let choose = move |key: Option<String>| RepositoryChoice::CloneAccount { key: key.unwrap_or_default(), is_start };
        let entries: Vec<MenuEntry> = self.account_choices(&accounts, chosen, choose).into_iter().skip(1).collect();
        let title = accounts.iter().find(|a| Some(a.key().as_str()) == chosen).map_or(String::new(), |a| format!("@{}", a.login));
        Some(self.sheet_pop_up(id, title, entries, cx))
    }

    /// An account's repositories, with their filter.
    fn cloneable_list(&self, shown: Shown, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let Some((list, account)) = self.pick_of(shown) else { return div() };
        let is_loading = self.cloning.lists.get(&account.key()).is_none_or(|l| l.is_loading);
        let refresh = {
            let account = account.clone();
            move |this: &mut Self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>| this.load_cloneable(account.clone(), cx)
        };
        let button = div().id("refresh-cloneable").size(px(28.)).flex_shrink_0().flex().items_center().justify_center().rounded_full();
        let button = if is_loading {
            button.child(self.spinner(14.))
        } else {
            button
                .cursor_pointer()
                .button_wash(t.col(d.hover))
                .tooltip(crate::tooltip::tooltip(&t, "Refresh the list of repositories"))
                .on_click(cx.listener(refresh.clone()))
                .child(icon(Icon::Reload, 14., t.col(d.text2)))
        };
        let filter = div()
            .flex_1()
            .min_w_0()
            .h(px(28.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded_full()
            .bg(t.col(d.field))
            .child(icon(Icon::Search, 12., t.col(d.text3)))
            .child(div().flex_1().min_w_0().child(list.filter.clone()));
        let lines = self.cloneable_lines(shown, cx);
        let body = if lines.is_empty() {
            self.cloneable_empty(&account, &list.filter.read(cx).text().to_string(), refresh, cx).into_any_element()
        } else {
            uniform_list(
                "cloneable",
                lines.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| range.map(|ix| this.cloneable_line(shown, ix, &lines[ix], cx)).collect::<Vec<_>>()),
            )
            .track_scroll(&list.scroll)
            .size_full()
            .into_any_element()
        };
        let card = div()
            .flex_1()
            .min_h_0()
            .py(px(4.))
            .flex()
            .flex_col()
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .border_1()
            .border_color(t.col(d.line))
            .overflow_hidden()
            .child(body);
        div().flex_1().min_h_0().flex().flex_col().gap(px(metrics::INSET_SMALL)).child(div().flex().items_center().gap(px(4.)).child(filter).child(button)).child(card)
    }

    fn cloneable_line(&self, shown: Shown, ix: usize, line: &Line, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let height = if d.is_frost() { 32. } else { 36. };
        let glyph = || div().w(px(GLYPH_WIDTH)).flex_shrink_0().flex().justify_center();
        match line {
            Line::Owner(owner, is_own) => div()
                .h(px(height))
                .px(px(14.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(glyph().child(self.github_avatar(&owner.login, &owner.avatar_url, GROUP_AVATAR)))
                .child(
                    sans(div().flex_1().min_w_0().truncate(), &t, 12., 600)
                        .text_color(t.col(d.text2))
                        .child(if *is_own { "Your Repositories".to_string() } else { owner.login.clone() }),
                )
                .into_any_element(),
            Line::Repository(repository) => {
                let url = repository.clone_url.clone();
                let is_selected = self.pick_of(shown).is_some_and(|(list, _)| list.selected.as_ref() == Some(&url));
                let mark = if repository.is_private { Some(Icon::Locked) } else { repository.is_fork.then_some(Icon::Branch) };
                let row = div()
                    .id(("cloneable", ix))
                    .h(px(height - 2.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(d.radii.row))
                    .when(is_selected, |r| r.bg(t.col(d.selection)))
                    .cursor_pointer().row_wash(self.hover_color())
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        this.select_cloneable(shown, url.clone(), cx);
                        if event.click_count() == 2 {
                            this.follow_cloning(window, cx);
                            this.activate_cloneable(shown, cx);
                        }
                    }))
                    .child(glyph())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(sans(div().min_w_0().truncate(), &t, text_style::BODY, 400).text_color(t.col(d.text)).child(repository.name.clone()))
                            .children(mark.map(|glyph| div().flex_shrink_0().child(icon(glyph, 10., t.col(d.text3))))),
                    )
                    .children(repository.archived.then(|| self.quiet_capsule("Archived")));
                div().h(px(height)).px(px(6.)).py(px(1.)).child(row).into_any_element()
            }
        }
    }

    fn cloneable_empty(&self, account: &Account, filter: &str, refresh: impl Fn(&mut Self, &gpui::ClickEvent, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let text = |s: String| sans(div().text_center(), &t, 12., 400).text_color(t.col(d.text2)).child(s);
        let link = |label: &'static str, cx: &mut Context<Self>| {
            sans(div(), &t, 12., 500).id("reload-cloneable").cursor_pointer().dims().text_color(t.col(d.link)).on_click(cx.listener(refresh)).child(label)
        };
        let server = server_name(account);
        let list = self.cloning.lists.get(&account.key());
        let has_any = list.is_some_and(|l| !l.repositories.is_empty());
        let column = div().size_full().p(px(20.)).flex().flex_col().items_center().justify_center().gap(px(8.));
        match list {
            _ if !has_any && list.is_none_or(|l| l.is_loading) => column.child(self.spinner(14.)).child(text(format!("Loading repositories from {server}…"))),
            Some(list) if !has_any && list.has_failed => column.child(text(format!("Couldn't load repositories from {server}."))).child(link("Try Again", cx)),
            _ if !filter.is_empty() => column.child(div().flex().gap(px(4.)).child(text("No repositories match".into())).child(mono(div(), &t, 12., 400).text_color(t.col(d.text2)).child(filter.to_string()))),
            _ => column
                .child(text(format!("{} has no repositories on {server}.", account.login)))
                .child(div().flex().gap(px(4.)).child(link("Refresh this list", cx)).child(text("if you've created a repository recently.".into()))),
        }
    }

    pub(crate) fn clone_layer(&self, sheet: &CloneSheet, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let pill = crate::motion::Pill::new("source-pill", t.col(d.segment_selection), card_shadow(&t));
        let mut sources = div().h(px(metrics::control::REGULAR)).p(px(2.)).flex().gap(px(2.)).rounded_full().bg(t.col(d.field));
        for (ix, (source, title)) in [(CloneSource::GitHub, "GitHub"), (CloneSource::Url, "URL")].into_iter().enumerate() {
            let is_chosen = sheet.source == source;
            sources = sources.child(
                sans(div(), &t, text_style::BODY, 600)
                    .id(title)
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_color(t.col(if is_chosen { d.text } else { d.text2 }))
                    .when(is_chosen, |s| s.child(pill.mark(ix)))
                    .when(!sheet.is_resolving, |s| s.on_click(cx.listener(move |this, _, _, cx| this.choose_clone_source(source, cx))))
                    .child(title),
            );
        }
        let sources = div().relative().rounded_full().bg(t.col(d.field)).child(pill).child(sources.bg(gpui::transparent_black()));
        let tab = sheet.tab();
        let mut pane = div().h(px(LIST_HEIGHT + SPACING + metrics::control::REGULAR)).flex().flex_col().gap(px(SPACING));
        let is_signed_out = sheet.source == CloneSource::GitHub && sheet.account.is_none();
        if is_signed_out {
            pane = pane.justify_center().child(self.sign_in_call(cx));
        } else {
            if sheet.source == CloneSource::GitHub {
                pane = pane.children(self.clone_account_picker("clone-account", sheet.account.as_deref(), false, cx)).child(self.cloneable_list(Shown::Sheet, cx));
            }
            let form = div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(8.))
                .when(sheet.source == CloneSource::Url, |f| f.child(self.form_row("Repository URL", self.capsule_field(&tab.url))))
                .child(self.folder_row(&tab.path, cx))
                .children(tab.problem.as_ref().map(|p| self.message_under(Icon::Failed, d.delete, p)));
            pane = pane.child(form);
        }
        let content = div().flex().flex_col().gap(px(SPACING)).when(sheet.is_resolving, |c| c.opacity(0.6)).child(div().flex().justify_center().child(sources)).child(pane);
        let confirm = cx.listener(|this, _, _, cx| this.confirm_sheet(cx));
        self.modal_card("Clone a Repository".into(), None, SHEET_STANDARD_WIDTH, Some(content), Some("Cancel".into()), Some("Clone".into()), sheet.can_clone(cx), confirm, cx)
    }

    /// "Local Path" with its Choose… button.
    pub(crate) fn folder_row(&self, field: &Entity<TextField>, cx: &mut Context<Self>) -> Div {
        let choose = self.small_button("choose-folder", "Choose…").h(px(metrics::control::REGULAR)).on_click(cx.listener(|this, _, _, cx| this.choose_sheet_folder(cx)));
        self.form_row("Local Path", div().flex().items_center().gap(px(8.)).child(self.capsule_field(field).flex_1().min_w_0()).child(choose))
    }

    /// Get Started's account and its repositories.
    pub(crate) fn start_repositories(&self, cx: &mut Context<Self>) -> Option<Div> {
        let start = self.cloning.start.as_ref()?;
        let (list, _) = self.pick_of(Shown::Start)?;
        let selected = list.selected.clone();
        let title = selected.as_ref().and_then(|url| {
            self.cloneable_lines(Shown::Start, cx).into_iter().find_map(|line| match line {
                Line::Repository(r) if r.clone_url == *url => Some(format!("Clone {}/{}", r.owner.login, r.name)),
                _ => None,
            })
        });
        let can_clone = title.is_some();
        let clone = self.capsule_button(
            "start-clone",
            title.unwrap_or("Clone".into()),
            CapsuleKind::Prominent,
            cx.listener(move |this, _, window, cx| {
                if let Some(url) = selected.clone().filter(|_| can_clone) {
                    this.open_clone_sheet(Some(url), window, cx);
                }
            }),
        );
        Some(
            div()
                .w(px(400.))
                .h(px(LIST_HEIGHT + 130.))
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(metrics::INSET_SMALL))
                .children(self.clone_account_picker("start-account", start.account.as_deref(), true, cx))
                .child(self.cloneable_list(Shown::Start, cx))
                .child(div().flex().justify_end().when(!can_clone, |b| b.opacity(0.45)).child(clone)),
        )
    }

    pub(crate) fn clone_menu(&self, path: &Path) -> Option<Vec<MenuEntry>> {
        // Removing a clone cancels it.
        Some(vec![MenuEntry::item("Remove", MenuAction::CancelClone(self.clone_into(path)?.id))])
    }
}

/// Waits for `task` or `timer`, whichever ends first: `Some` with the
/// task's result, or `None` when the timer ended first.
async fn first_of<T: 'static>(task: &mut std::pin::Pin<&mut gpui::Task<T>>, timer: gpui::Task<()>) -> Option<T> {
    use std::future::Future;
    use std::task::Poll;
    let mut timer = std::pin::pin!(timer);
    std::future::poll_fn(|cx| {
        if let Poll::Ready(value) = task.as_mut().poll(cx) {
            return Poll::Ready(Some(value));
        }
        timer.as_mut().poll(cx).map(|()| None)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clone_path_follows_the_url() {
        let base = "C:\\Users\\me\\Developer";
        let first = follow_url(base, "", "octocat/spoon-knife");
        assert_eq!(first, "C:\\Users\\me\\Developer\\spoon-knife");
        let second = follow_url(&first, "octocat/spoon-knife", "https://github.com/octocat/Hello-World.git");
        assert_eq!(second, "C:\\Users\\me\\Developer\\Hello-World");
        assert_eq!(follow_url(&second, "https://github.com/octocat/Hello-World.git", ""), base);
        // A path the user changed stays.
        assert_eq!(follow_url("D:\\mine", "octocat/spoon-knife", "octocat/x"), "D:\\mine");
        // A URL being typed leaves the folder alone until it names one.
        assert_eq!(follow_url(base, "", "https://gith"), base);
    }
}
