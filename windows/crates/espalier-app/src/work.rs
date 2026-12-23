// The work in every listed repository: reading each worktree's status in
// the background, what's remembered of them, and what Home and the shelf
// do with them (AppModel+Work, WorktreeActivityModel, HomeActions,
// HomeBatchReport). work_view.rs draws them.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use espalier_core::watch::WatchedPaths;
use espalier_core::work::{self, Head, Headline, Input, Operation, Piece, Record, State};
use espalier_git::{CleanUpKind, CleanUpOutcome, CleanUpPlan, CleanUpRequest, ExecOptions, GitError, GitRuntime};
use gpui::{Context, Task};
use serde::{Deserialize, Serialize};

use crate::branches::{Notice, Question};
use crate::discarding::Confirmed;
use crate::home::repository_name;
use crate::store::same_path;
use crate::views::{MainWindow, Place};

/// How often every repository's status is read again.
const REFRESH_INTERVAL: Duration = Duration::from_secs(15 * 60);
/// A repository fetched more recently isn't fetched for its status.
const MINIMUM_FETCH_AGE: Duration = Duration::from_secs(60 * 60);
/// How many repositories are read, fetched and pushed at once.
const READS_AT_ONCE: usize = 3;
const FETCHES_AT_ONCE: usize = 6;
const PUSHES_AT_ONCE: usize = 3;
/// How long activity waits to be saved.
const SAVE_DELAY: Duration = Duration::from_secs(5);
/// How long a burst of file events is gathered.
const QUIET_PERIOD: Duration = Duration::from_secs(2);
const MAXIMUM_DELAY: Duration = Duration::from_secs(15);
/// How long a watched folder's last look stays fresh.
const SCAN_AGE: Duration = Duration::from_secs(5 * 60);
/// How many lines an alert lists before "and N more".
const LISTED: usize = 10;

/// A path as Windows compares it: what repositories and worktrees are
/// known by here.
pub(crate) fn key_of(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// What's saved: each worktree's record, the pinned repositories, and
/// whether Home's quiet repositories show.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    records: BTreeMap<String, Record>,
    pinned: Vec<String>,
    quiet_open: bool,
}

fn file() -> Option<PathBuf> {
    crate::store::data_dir().map(|d| d.join("work.json"))
}

impl Saved {
    fn load() -> Self {
        file().and_then(|f| std::fs::read(f).ok()).and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    fn save(&self) {
        let (Some(path), Ok(json)) = (file(), serde_json::to_vec(self)) else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let temp = path.with_extension("json.tmp");
        if std::fs::write(&temp, json).is_ok() {
            let _ = std::fs::rename(&temp, &path);
        }
    }
}

/// What reading a repository found.
struct Reading {
    worktrees: Vec<(PathBuf, State)>,
    default_branch: Option<String>,
    watched: Vec<WatchedPaths>,
}

/// A repository as Home knows it once it has been read.
struct Known {
    worktrees: Vec<PathBuf>,
    default_branch: Option<String>,
    watched: Vec<WatchedPaths>,
}

/// Fetch All while it runs.
pub(crate) struct FetchAll {
    pub done: usize,
    pub total: usize,
    stop: Arc<AtomicBool>,
}

pub struct WorkState {
    /// Whether the window shows Home.
    pub is_home: bool,
    /// The card with the keyboard.
    pub focused: Option<String>,
    saved: Saved,
    known: HashMap<String, Known>,
    /// Repositories git couldn't read.
    unreadable: HashSet<String>,
    queue: VecDeque<(PathBuf, bool)>,
    reading: HashSet<String>,
    save_is_due: bool,
    /// Worktrees a step is running in.
    pub running: HashSet<String>,
    pub fetch_all: Option<FetchAll>,
    pub is_pushing_all: bool,
    watcher: Option<(Vec<PathBuf>, notify::RecommendedWatcher)>,
    tasks: Vec<Task<()>>,
    /// The folders waiting to be looked in, and whether to say what each
    /// look found.
    scans: VecDeque<(PathBuf, bool)>,
    pub is_scanning: bool,
    last_scan: Option<Instant>,
    /// What the last look in a folder found, for Settings.
    pub scan_report: Option<(bool, String)>,
}

impl WorkState {
    pub fn load() -> Self {
        Self {
            is_home: false,
            focused: None,
            saved: Saved::load(),
            known: HashMap::new(),
            unreadable: HashSet::new(),
            queue: VecDeque::new(),
            reading: HashSet::new(),
            save_is_due: false,
            running: HashSet::new(),
            fetch_all: None,
            is_pushing_all: false,
            watcher: None,
            tasks: Vec::new(),
            scans: VecDeque::new(),
            is_scanning: false,
            last_scan: None,
            scan_report: None,
        }
    }

    pub fn pinned(&self) -> &[String] {
        &self.saved.pinned
    }

    pub fn quiet_is_open(&self) -> bool {
        self.saved.quiet_open
    }

    pub fn default_branch(&self, repository: &str) -> Option<&str> {
        self.known.get(repository)?.default_branch.as_deref()
    }

    /// Whether a name is the default branch's: the one known, or main or
    /// master until it is.
    pub fn is_default_branch(&self, repository: &str, name: &str) -> bool {
        self.default_branch(repository).map_or(matches!(name, "main" | "master"), |default| default == name)
    }
}

pub(crate) fn now() -> i64 {
    seconds(SystemTime::now()).unwrap_or(0)
}

fn seconds(time: SystemTime) -> Option<i64> {
    time.duration_since(SystemTime::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

/// Git's options in the background, where nothing may ask to sign in.
fn quiet_options() -> ExecOptions {
    let mut options = ExecOptions::default();
    options.is_background = true;
    options
}

fn is_missing(path: &Path) -> bool {
    !path.join(".git").exists()
}

/// Reads every worktree of the repository at `path`, fetching first when
/// asked and it hasn't been fetched lately.
fn read_repository(runtime: &GitRuntime, path: &Path, fetches: bool) -> Result<Reading, GitError> {
    let options = quiet_options();
    let git_dir = espalier_git::git_dir(runtime, path, &options)?;
    let common = crate::refreshing::common_dir(&git_dir);
    if fetches && !was_fetched_lately(&git_dir) {
        let remotes = espalier_git::get_remotes(runtime, path, &options)?;
        // A remote that can't be reached leaves the status it has.
        let _ = espalier_git::fetch_and_fast_forward(runtime, path, &remotes, &options);
    }
    let mut worktrees = Vec::new();
    let mut watched = Vec::new();
    for worktree in espalier_git::list_worktrees(runtime, path, &options)? {
        if is_missing(&worktree.path) {
            continue;
        }
        let Ok(Some(snapshot)) = espalier_git::snapshot_worktree(runtime, &worktree.path, &options) else { continue };
        let head = match (&snapshot.branch, &snapshot.tip) {
            (Some(branch), Some(_)) => Some(Head::Branch(branch.clone())),
            (Some(branch), None) => Some(Head::Unborn(branch.clone())),
            (None, Some(tip)) => Some(Head::Detached(tip.clone())),
            (None, None) => None,
        };
        let operation = snapshot.operation.map(|name| match name {
            "Merge" => Operation::Merge,
            "Cherry-pick" => Operation::CherryPick,
            "Revert" => Operation::Revert,
            _ => Operation::Rebase,
        });
        let state = State {
            head,
            tip: snapshot.tip,
            upstream: snapshot.upstream,
            ahead_behind: snapshot.ahead_behind,
            changed_files: snapshot.changed_files,
            conflicted_files: snapshot.conflicted_files,
            operation,
            fingerprint: snapshot.fingerprint,
            last_changed: snapshot.last_changed.and_then(seconds),
            sample: snapshot.sample.into_iter().map(|(path, kind)| (path, letter(kind))).collect(),
            unpushed: snapshot.unpushed,
        };
        let own = espalier_git::git_dir(runtime, &worktree.path, &options).unwrap_or_else(|_| git_dir.clone());
        watched.push(WatchedPaths { work_tree: worktree.path.clone(), git_dir: own, common_dir: common.clone() });
        worktrees.push((worktree.path, state));
    }
    let mut one_or_none = options;
    one_or_none.success_exit_codes = vec![0, 1];
    let default_branch = runtime
        .git(&["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"], path, "getSymbolicRef", &one_or_none)
        .ok()
        .and_then(|out| out.stdout_text().trim().strip_prefix("origin/").map(Into::into));
    Ok(Reading { worktrees, default_branch, watched })
}

fn letter(kind: espalier_git::AppFileStatusKind) -> char {
    use espalier_git::AppFileStatusKind as K;
    match kind {
        K::New => 'A',
        K::Untracked => 'U',
        K::Deleted => 'D',
        K::Renamed => 'R',
        K::Copied => 'C',
        K::Conflicted => '!',
        _ => 'M',
    }
}

pub(crate) fn kind_of(letter: char) -> espalier_git::AppFileStatusKind {
    use espalier_git::AppFileStatusKind as K;
    match letter {
        'A' => K::New,
        'U' => K::Untracked,
        'D' => K::Deleted,
        'R' => K::Renamed,
        'C' => K::Copied,
        '!' => K::Conflicted,
        _ => K::Modified,
    }
}

fn was_fetched_lately(git_dir: &Path) -> bool {
    let fetched = std::fs::metadata(git_dir.join("FETCH_HEAD")).and_then(|m| m.modified()).ok();
    fetched.and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|age| age < MINIMUM_FETCH_AGE)
}

/// "1 file", "2 files".
pub(crate) fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{} {}", crate::formatting::count(count), if count == 1 { one } else { many })
}

/// An alert's lines as bullets, the first ten and how many more.
fn bullets(lines: &[String]) -> String {
    let mut shown: Vec<String> = lines.iter().take(LISTED).map(|l| format!("• {l}")).collect();
    if lines.len() > LISTED {
        shown.push(format!("and {} more", crate::formatting::count(lines.len() - LISTED)));
    }
    shown.join("\n")
}

/// Runs `job` on each of `items` in the background, `at_once` at a time,
/// and sends each result as it comes.
fn in_batches<T: Send + 'static, R: Send + 'static>(
    items: Vec<T>,
    at_once: usize,
    job: impl Fn(T) -> R + Send + Sync + 'static,
    executor: &gpui::BackgroundExecutor,
) -> async_channel::Receiver<R> {
    let (sender, receiver) = async_channel::unbounded();
    let workers = at_once.min(items.len());
    let items = Arc::new(Mutex::new(VecDeque::from(items)));
    let job = Arc::new(job);
    for _ in 0..workers {
        let (items, job, sender) = (items.clone(), job.clone(), sender.clone());
        executor
            .spawn(async move {
                loop {
                    let next = items.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
                    let Some(item) = next else { return };
                    if sender.send(job(item)).await.is_err() {
                        return;
                    }
                }
            })
            .detach();
    }
    receiver
}

enum Pushed {
    Done,
    Not { branch: Option<String>, why: String },
}

/// Pushes one of Push All's worktrees, after looking again at whether
/// there's still something to push.
fn push_one(runtime: &GitRuntime, path: &Path, tags: &[String]) -> Pushed {
    let options = quiet_options();
    let not = |branch: Option<&str>, why: &str| Pushed::Not { branch: branch.map(Into::into), why: why.into() };
    match espalier_git::push_target(runtime, path, &options) {
        Ok(Ok(target)) => match target.ahead_behind {
            Some((0, _)) => not(Some(&target.branch), "It has nothing to push."),
            Some((_, behind)) if behind > 0 => not(Some(&target.branch), "It needs a pull first."),
            _ => match espalier_git::push_worktree(runtime, path, tags, &options) {
                Ok(_) => Pushed::Done,
                Err(error) => not(Some(&target.branch), &espalier_git::describe_error(&error)),
            },
        },
        Ok(Err(espalier_git::PushRefusal::NoUpstream(branch))) => not(Some(&branch), "It isn't published yet."),
        Ok(Err(refusal)) => not(refusal.branch(), &refusal.message()),
        Err(error) => not(None, &espalier_git::describe_error(&error)),
    }
}

/// Where opening a piece of work leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// Where the repository opens.
    Open,
    Changes,
    AllWork,
    Checks(u64),
    PullRequest(u64),
    Pull,
    CreatePullRequest,
}

/// What a card's button does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Step {
    Go(Route),
    Push,
    CleanUp(CleanUpRequest),
}

pub(crate) fn step(piece: &Piece) -> Option<(&'static str, Step)> {
    Some(match piece.headline.as_ref()? {
        Headline::OperationStopped(..) => ("Resolve", Step::Go(Route::Changes)),
        Headline::ChecksFailing(pull) => ("View Checks", Step::Go(Route::Checks(pull.number))),
        Headline::ChangesRequested(pull) => ("Read Review", Step::Go(Route::PullRequest(pull.number))),
        Headline::FilesChanged(_) => ("Review", Step::Go(Route::AllWork)),
        Headline::CommitsToPush(_) => ("Push", Step::Push),
        Headline::Merged(pull) => {
            let Some(Head::Branch(branch)) = piece.state.as_ref()?.head.clone() else { return None };
            // By its key: git compares folders as Windows does.
            ("Clean Up", Step::CleanUp(CleanUpRequest { worktree: PathBuf::from(&piece.worktree), branch, merged_commit: pull.head.clone() }))
        }
        Headline::CommitsToPull(_) => ("Pull", Step::Go(Route::Pull)),
        Headline::PushedWithoutPullRequest => ("Create Pull Request…", Step::Go(Route::CreatePullRequest)),
    })
}

impl MainWindow {
    // MARK: Home

    /// Whether the window shows Home now.
    pub(crate) fn is_on_home(&self) -> bool {
        self.work.is_home && !self.store.repositories.is_empty() && self.shown_clone().is_none()
    }

    /// Whether the window shows the open repository: not Home, nor a clone.
    pub(crate) fn shows_repository(&self) -> bool {
        self.has_repository() && !self.is_on_home() && self.shown_clone().is_none()
    }

    pub(crate) fn show_home(&mut self, cx: &mut Context<Self>) {
        self.popover = None;
        self.pending_focus = Some(self.work_focus.clone());
        self.scan_watched_folders(cx);
        self.hide_clone();
        self.work.is_home = true;
        self.note_opened();
        cx.notify();
    }

    pub(crate) fn leave_home(&mut self) {
        if std::mem::take(&mut self.work.is_home) {
            self.note_opened();
        }
    }

    pub(crate) fn toggle_quiet(&mut self, cx: &mut Context<Self>) {
        self.work.saved.quiet_open = !self.work.saved.quiet_open;
        self.work.saved.save();
        cx.notify();
    }

    pub(crate) fn toggle_pin(&mut self, repository: &str, cx: &mut Context<Self>) {
        let pinned = &mut self.work.saved.pinned;
        match pinned.iter().position(|p| p == repository) {
            Some(ix) => {
                pinned.remove(ix);
            }
            None => pinned.push(repository.into()),
        }
        self.work.saved.save();
        cx.notify();
    }

    /// Puts work out of Needs You until it changes.
    pub(crate) fn dismiss_work(&mut self, piece: &Piece, cx: &mut Context<Self>) {
        self.work.saved.records.entry(piece.worktree.clone()).or_default().dismissed = piece.reasons.clone();
        self.work.saved.save();
        cx.notify();
    }

    /// Shows a repository's dismissed work in Needs You again.
    pub(crate) fn undismiss_work(&mut self, repository: &str, cx: &mut Context<Self>) {
        let Some(known) = self.work.known.get(repository) else { return };
        for key in known.worktrees.iter().map(|p| key_of(p)) {
            if let Some(record) = self.work.saved.records.get_mut(&key) {
                record.dismissed.clear();
            }
        }
        self.work.saved.save();
        cx.notify();
    }

    /// Notes that the open worktree was opened, or left, now.
    pub(crate) fn note_opened(&mut self) {
        if self.has_repository() {
            self.work.saved.records.entry(key_of(&self.path)).or_default().opened(now());
            self.work.saved.save();
        }
    }

    /// The listed path of a repository, by its key.
    pub(crate) fn listed(&self, repository: &str) -> Option<PathBuf> {
        self.store.repositories.iter().map(|r| &r.path).find(|p| key_of(p) == repository).cloned()
    }

    /// A worktree's folder, by its key.
    pub(crate) fn worktree_path(&self, worktree: &str) -> Option<PathBuf> {
        self.work.known.values().flat_map(|k| &k.worktrees).find(|p| key_of(p) == worktree).cloned()
    }

    /// The owner of a repository's remote, else its folder.
    pub(crate) fn owner_of(&self, path: &Path) -> String {
        let remote = self.store.record(path).and_then(|r| r.remote.as_deref()).and_then(espalier_git::parse_remote);
        remote.map_or_else(|| short_path(path.parent().unwrap_or(path)), |r| r.owner)
    }

    /// Every worktree of every listed repository as a piece of work.
    pub(crate) fn pieces(&self) -> Vec<Piece> {
        struct Row {
            repository: String,
            worktree: String,
            title: String,
            is_current: bool,
        }
        let mut rows = Vec::new();
        for path in self.store.repositories.iter().map(|r| &r.path) {
            let repository = key_of(path);
            if self.work.unreadable.contains(&repository) || is_missing(path) {
                continue;
            }
            let title = self.store.display_name(path);
            let row = |worktree: String, is_current| Row { repository: repository.clone(), worktree, title: title.clone(), is_current };
            rows.push(row(repository.clone(), true));
            let others = self.work.known.get(&repository).into_iter().flat_map(|k| &k.worktrees).map(|p| key_of(p));
            rows.extend(others.filter(|k| *k != repository).map(|k| row(k, false)));
        }
        let open = self.shows_repository().then(|| key_of(&self.path));
        let inputs: Vec<Input> = rows
            .iter()
            .map(|r| Input {
                repository: &r.repository,
                worktree: &r.worktree,
                title: &r.title,
                is_current: r.is_current,
                is_open: open.as_ref() == Some(&r.worktree),
                record: self.work.saved.records.get(&r.worktree),
            })
            .collect();
        work::pieces_of_work(&inputs, &self.store.preferences.work, now())
    }

    // MARK: Reading

    /// Reads every repository now and every quarter of an hour, and looks
    /// in the watched folders.
    pub(crate) fn start_work(&mut self, cx: &mut Context<Self>) {
        let reading = cx.spawn(async move |this, cx| {
            let mut is_first = true;
            loop {
                let read = this.update(cx, |this, cx| {
                    this.read_all(!is_first, cx);
                    this.scan_watched_folders(cx);
                });
                if read.is_err() {
                    return;
                }
                // The launch only reads; a while later comes the first
                // fetch, so copies of the app don't fetch in step.
                let delay = if is_first { crate::refreshing::skew() } else { REFRESH_INTERVAL };
                is_first = false;
                cx.background_executor().timer(delay).await;
            }
        });
        // Work stops being "changing now" with time alone.
        let ticking = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(60)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                return;
            }
        });
        self.work.tasks = vec![reading, ticking];
        self.start_work_pulls(cx);
    }

    fn read_all(&mut self, fetches: bool, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = self.store.repositories.iter().map(|r| r.path.clone()).collect();
        for path in paths {
            // The open repository has its own hourly fetch.
            let fetches = fetches && !same_path(&path, &self.path);
            self.read_soon(&path, fetches, cx);
        }
    }

    /// Reads a repository's worktrees when its turn comes.
    pub(crate) fn read_soon(&mut self, path: &Path, fetches: bool, cx: &mut Context<Self>) {
        if !self.store.preferences.shows_status_icons {
            return;
        }
        match self.work.queue.iter_mut().find(|(p, _)| same_path(p, path)) {
            Some((_, waiting)) => *waiting |= fetches,
            None => self.work.queue.push_back((path.to_path_buf(), fetches)),
        }
        self.read_next(cx);
    }

    fn read_next(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else { return };
        while self.work.reading.len() < READS_AT_ONCE {
            // One that's being read waits for that to end.
            let Some(ix) = self.work.queue.iter().position(|(p, _)| !self.work.reading.contains(&key_of(p))) else { return };
            let Some((path, fetches)) = self.work.queue.remove(ix) else { return };
            let key = key_of(&path);
            self.work.reading.insert(key.clone());
            let runtime = runtime.clone();
            let job = cx.background_executor().spawn(async move { read_repository(&runtime, &path, fetches) });
            cx.spawn(async move |this, cx| {
                let read = job.await;
                this.update(cx, |this, cx| {
                    this.work.reading.remove(&key);
                    this.take_reading(key, read, cx);
                    this.read_next(cx);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    fn take_reading(&mut self, repository: String, read: Result<Reading, GitError>, cx: &mut Context<Self>) {
        let Ok(read) = read else {
            self.work.unreadable.insert(repository);
            return;
        };
        self.work.unreadable.remove(&repository);
        let open = key_of(&self.path);
        let mut paths = Vec::new();
        for (path, state) in read.worktrees {
            let key = key_of(&path);
            let is_open = self.shows_repository() && key == open;
            let record = self.work.saved.records.entry(key).or_default();
            // Another branch has another pull request.
            if record.state.as_ref().is_some_and(|s| s.head != state.head) {
                record.pull = None;
            }
            record.record(state, is_open, now());
            paths.push(path);
        }
        self.work.known.insert(repository, Known { worktrees: paths, default_branch: read.default_branch, watched: read.watched });
        self.note_work_branches(cx);
        self.save_work_soon(cx);
        if self.work.reading.is_empty() && self.work.queue.is_empty() {
            self.watch_repositories(cx);
        }
    }

    /// The listed repositories read so far, with their worktrees.
    pub(crate) fn read_worktrees(&self) -> Vec<(PathBuf, Vec<String>)> {
        let listed = self.store.repositories.iter().map(|r| &r.path);
        listed.filter_map(|path| Some((path.clone(), self.work.known.get(&key_of(path))?.worktrees.iter().map(|w| key_of(w)).collect()))).collect()
    }

    pub(crate) fn work_record(&self, worktree: &str) -> Option<&Record> {
        self.work.saved.records.get(worktree)
    }

    pub(crate) fn work_record_mut(&mut self, worktree: &str) -> Option<&mut Record> {
        self.work.saved.records.get_mut(worktree)
    }

    pub(crate) fn save_work_soon(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.work.save_is_due, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, _| {
                this.work.save_is_due = false;
                this.work.saved.save();
            })
            .ok();
        })
        .detach();
    }

    /// Forgets a repository taken off the list, and watches the others.
    pub(crate) fn forget_work(&mut self, path: &Path) {
        let key = key_of(path);
        self.work.queue.retain(|(p, _)| key_of(p) != key);
        self.work.saved.pinned.retain(|p| *p != key);
        if let Some(known) = self.work.known.remove(&key) {
            for worktree in &known.worktrees {
                self.work.saved.records.remove(&key_of(worktree));
            }
        }
        self.work.saved.save();
    }

    /// Watches every worktree read, and reads a repository again once what
    /// changed in it settles.
    fn watch_repositories(&mut self, cx: &mut Context<Self>) {
        use notify::Watcher;
        let listed: HashSet<String> = self.store.repositories.iter().map(|r| key_of(&r.path)).collect();
        let watched: Vec<(String, WatchedPaths)> =
            self.work.known.iter().filter(|(k, _)| listed.contains(*k)).flat_map(|(k, known)| known.watched.iter().map(|w| (k.clone(), w.clone()))).collect();
        let mut roots: Vec<PathBuf> = watched.iter().flat_map(|(_, w)| [w.work_tree.clone(), w.common_dir.clone()]).collect();
        roots.sort();
        let mut kept: Vec<PathBuf> = Vec::new();
        for root in roots {
            // Watching a folder watches those in it.
            if !kept.iter().any(|k| root.starts_with(k)) {
                kept.push(root);
            }
        }
        if self.work.watcher.as_ref().is_some_and(|(roots, _)| *roots == kept) {
            return;
        }
        let Some(runtime) = self.runtime.clone() else { return };
        let (sender, receiver) = async_channel::unbounded();
        let Ok(mut watcher) = notify::recommended_watcher(move |event| {
            let _ = sender.try_send(event);
        }) else {
            return;
        };
        for root in &kept {
            // One that can't be watched is still read now and then.
            let _ = watcher.watch(root, notify::RecursiveMode::Recursive);
        }
        // The old watcher's task ends with its channel.
        self.work.watcher = Some((kept, watcher));
        cx.spawn(async move |this, cx| {
            while let Ok(first) = receiver.recv().await {
                let started = Instant::now();
                let mut events = vec![first];
                loop {
                    cx.background_executor().timer(QUIET_PERIOD).await;
                    let before = events.len();
                    while let Ok(event) = receiver.try_recv() {
                        events.push(event);
                    }
                    if events.len() == before || started.elapsed() >= MAXIMUM_DELAY {
                        break;
                    }
                }
                let (watched, runtime) = (watched.clone(), runtime.clone());
                let changed = cx.background_executor().spawn(async move { changed_repositories(events, &watched, &runtime) }).await;
                let read = this.update(cx, |this, cx| {
                    for key in changed {
                        if let Some(path) = this.listed(&key) {
                            this.read_soon(&path, false, cx);
                        }
                    }
                });
                if read.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    // MARK: Opening and steps

    /// Opens a worktree of a listed repository, and goes where `route` says.
    pub(crate) fn open_work(&mut self, repository: &str, worktree: &str, route: Route, cx: &mut Context<Self>) {
        let Some(listed) = self.listed(repository) else { return };
        let path = self.worktree_path(worktree).unwrap_or_else(|| listed.clone());
        if !same_path(&path, &self.path) {
            if self.busy.is_some() {
                self.notice = Some(Notice::note("Another operation is in progress".into()));
                cx.notify();
                return;
            }
            self.note_opened();
            self.store.move_repository(&listed, &path);
            self.show_repository(path, cx);
        }
        self.leave_home();
        self.note_opened();
        match route {
            Route::Open => {}
            Route::Changes => self.show_place(Place::Changes, cx),
            Route::AllWork => {
                self.show_place(Place::Changes, cx);
                self.choose_all_work(true, cx);
            }
            Route::Checks(number) | Route::PullRequest(number) => self.show_place(Place::PullRequest(number), cx),
            Route::Pull => {
                if matches!(self.sync_action(), Some(espalier_git::SyncAction::Pull { .. })) && self.busy.is_none() {
                    self.run_sync(cx);
                }
            }
            Route::CreatePullRequest => self.create_pull_request(None, cx),
        }
        cx.notify();
    }

    pub(crate) fn take_step(&mut self, piece: &Piece, cx: &mut Context<Self>) {
        if self.work.running.contains(&piece.worktree) {
            return;
        }
        self.work.focused = Some(piece.worktree.clone());
        match step(piece) {
            Some((_, Step::Go(route))) => self.open_work(&piece.repository, &piece.worktree, route, cx),
            Some((_, Step::Push)) => self.push_work(piece, cx),
            Some((_, Step::CleanUp(request))) => self.request_clean_up(request, cx),
            None => {}
        }
    }

    /// Whether the open repository is busy with this worktree's files.
    fn is_busy_in(&self, worktree: &str) -> bool {
        self.busy.is_some() && key_of(&self.path) == worktree
    }

    fn after_step(&mut self, worktree: &str, cx: &mut Context<Self>) {
        self.work.running.remove(worktree);
        let repository = self.work.known.iter().find(|(_, k)| k.worktrees.iter().any(|p| key_of(p) == worktree)).map(|(k, _)| k.clone());
        if let Some(path) = repository.and_then(|k| self.listed(&k)) {
            self.read_soon(&path, false, cx);
        }
        self.refresh(cx);
        cx.notify();
    }

    fn push_work(&mut self, piece: &Piece, cx: &mut Context<Self>) {
        let (Some(runtime), Some(path)) = (self.runtime.clone(), self.worktree_path(&piece.worktree)) else { return };
        if self.is_busy_in(&piece.worktree) {
            self.notice = Some(Notice::note("Another operation is in progress".into()));
            return;
        }
        let key = piece.worktree.clone();
        self.work.running.insert(key.clone());
        let listed = self.listed(&piece.repository).unwrap_or_else(|| path.clone());
        let tags = self.store.record(&listed).map(|r| r.tags_to_push.clone()).unwrap_or_default();
        let sent = tags.clone();
        let job = cx.background_executor().spawn(async move { espalier_git::push_worktree(&runtime, &path, &sent, &ExecOptions::default()) });
        cx.spawn(async move |this, cx| {
            let pushed = job.await;
            this.update(cx, |this, cx| {
                match pushed {
                    Ok((target, pushed)) => {
                        this.unqueue_tags(&listed, &tags);
                        this.tell_pushed(&target.branch, &target.remote, pushed);
                    }
                    Err(error) => this.notice = Some(Notice::error(espalier_git::describe_error(&error))),
                }
                this.after_step(&key, cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Asks before cleaning up a merged branch, saying what goes.
    fn request_clean_up(&mut self, request: CleanUpRequest, cx: &mut Context<Self>) {
        let key = key_of(&request.worktree);
        let (Some(runtime), Some(path)) = (self.runtime.clone(), self.worktree_path(&key)) else { return };
        let request = CleanUpRequest { worktree: path.clone(), ..request };
        self.work.running.insert(key.clone());
        let asked = request.clone();
        let job = cx.background_executor().spawn(async move { espalier_git::plan_clean_up(&runtime, &path, &asked, &ExecOptions::default()) });
        cx.spawn(async move |this, cx| {
            let plan = job.await;
            this.update(cx, |this, cx| {
                this.work.running.remove(&key);
                match plan {
                    Ok(plan) => this.ask_clean_up(request, &plan, cx),
                    Err(error) => this.notice = Some(Notice::error(crate::branches::describe_branch_error(&error))),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn ask_clean_up(&mut self, request: CleanUpRequest, plan: &CleanUpPlan, cx: &mut Context<Self>) {
        let branch = &plan.branch;
        let folder = plan.worktree.path.display();
        let (title, what, button) = match plan.kind {
            CleanUpKind::Linked => (
                "Delete Worktree and Branch?",
                format!("Cleaning up deletes the worktree's folder, {folder}, with any files Git ignores in it, and the local branch {branch}."),
                "Delete",
            ),
            CleanUpKind::MissingLinked => (
                "Remove Worktree and Branch?",
                format!("The worktree's folder, {folder}, no longer exists. Cleaning up removes the worktree from Git and deletes the local branch {branch}."),
                "Remove",
            ),
            CleanUpKind::Main => (
                "Delete Branch?",
                format!("Cleaning up checks out {} in {folder} and deletes the local branch {branch}.", plan.default_branch.local_name()),
                "Delete",
            ),
        };
        self.ask(
            Question {
                title: title.into(),
                message: format!("The pull request for {branch} was merged. {what}\n\nThe branch on the remote stays as it is."),
                button: button.into(),
                action: Confirmed::CleanUp { request, kind: plan.kind },
            },
            cx,
        );
    }

    pub(crate) fn clean_up_now(&mut self, request: CleanUpRequest, kind: CleanUpKind, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else { return };
        let key = key_of(&request.worktree);
        if self.is_busy_in(&key) {
            self.notice = Some(Notice::note("Another operation is in progress".into()));
            return;
        }
        self.work.running.insert(key.clone());
        let asked = request.clone();
        let job = cx.background_executor().spawn(async move { espalier_git::clean_up(&runtime, &asked.worktree, &asked, kind, &ExecOptions::default()) });
        cx.spawn(async move |this, cx| {
            let cleaned = job.await;
            this.update(cx, |this, cx| {
                match cleaned {
                    // The repository goes on at its main worktree.
                    Ok(CleanUpOutcome::RemovedWorktree(main)) => {
                        let removed = request.worktree.clone();
                        if this.store.record(&removed).is_some() {
                            let selected = this.store.selected.clone();
                            this.store.move_repository(&removed, &main);
                            if this.store.selected.is_some() && !selected.as_ref().is_some_and(|s| same_path(s, &removed)) {
                                this.store.selected = selected;
                                this.store.save();
                            }
                        }
                        if same_path(&this.path, &removed) {
                            let is_home = this.work.is_home;
                            this.show_repository(main.clone(), cx);
                            this.work.is_home = is_home;
                        }
                        this.read_soon(&main, false, cx);
                    }
                    Ok(CleanUpOutcome::CheckedOut(_)) => {}
                    // What it would do changed since it was asked about.
                    Ok(CleanUpOutcome::AskAgain(plan)) => this.ask_clean_up(request, &plan, cx),
                    Err(error) => this.notice = Some(Notice::error(crate::branches::describe_branch_error(&error))),
                }
                this.after_step(&key, cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // MARK: Fetch All and Push All

    pub(crate) fn fetch_all(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone().filter(|_| self.work.fetch_all.is_none()) else { return };
        let paths: Vec<PathBuf> = self.store.repositories.iter().map(|r| r.path.clone()).filter(|p| !is_missing(p)).collect();
        if paths.is_empty() {
            return;
        }
        let total = paths.len();
        let stop = Arc::new(AtomicBool::new(false));
        self.work.fetch_all = Some(FetchAll { done: 0, total, stop: stop.clone() });
        let results = in_batches(
            paths,
            FETCHES_AT_ONCE,
            move |path: PathBuf| {
                if stop.load(Ordering::Relaxed) {
                    return (path, None);
                }
                let options = quiet_options();
                let fetched = espalier_git::get_remotes(&runtime, &path, &options)
                    .and_then(|remotes| espalier_git::fetch_and_fast_forward(&runtime, &path, &remotes, &options))
                    .map_err(|e| espalier_git::describe_error(&e));
                (path, Some(fetched))
            },
            cx.background_executor(),
        );
        cx.spawn(async move |this, cx| {
            let (mut fetched, mut stopped, mut failures) = (0, 0, Vec::new());
            while let Ok((path, outcome)) = results.recv().await {
                match outcome {
                    Some(Ok(())) => fetched += 1,
                    Some(Err(why)) => {
                        let name = this.read_with(cx, |this, _| this.store.display_name(&path)).unwrap_or_default();
                        failures.push(format!("{name}: {why}"));
                    }
                    None => stopped += 1,
                }
                let told = this.update(cx, |this, cx| {
                    if let Some(all) = &mut this.work.fetch_all {
                        all.done += 1;
                    }
                    this.read_soon(&path, false, cx);
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
            this.update(cx, |this, cx| {
                this.work.fetch_all = None;
                this.refresh(cx);
                this.report_fetch_all(fetched, stopped, total, failures);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn stop_fetch_all(&mut self, cx: &mut Context<Self>) {
        if let Some(all) = &self.work.fetch_all {
            all.stop.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    fn report_fetch_all(&mut self, fetched: usize, stopped: usize, total: usize, mut failures: Vec<String>) {
        let count = crate::formatting::count;
        if failures.is_empty() {
            let repositories = counted(fetched, "repository", "repositories");
            let message = if stopped > 0 { format!("Fetch All stopped after {repositories}.") } else { format!("Fetched {repositories}.") };
            self.notice = Some(Notice::done(message));
            return;
        }
        failures.sort_by_key(|f| f.to_lowercase());
        let mut message = format!("These weren't fetched:\n\n{}", bullets(&failures));
        if stopped > 0 {
            message += &format!("\n\nFetch All was stopped before {} fetched.", counted(stopped, "more was", "more were"));
        }
        let title = if fetched == 0 { "No Repositories Were Fetched".into() } else { format!("Fetched {} of {} Repositories", count(fetched), count(total)) };
        self.report_in_alert(title, message);
    }

    /// An alert with a title of its own, closed with OK.
    fn report_in_alert(&mut self, title: String, message: String) {
        self.sheet = Some(crate::branches::Sheet::Report { title, message });
    }

    /// Push All's worktrees now, with each repository's name and branch.
    fn push_all_lines(&self) -> (Vec<String>, Vec<String>) {
        let pieces = self.pieces();
        let board = work::board(&pieces, self.work.pinned());
        let lines = board.push_all.iter().filter_map(|key| pieces.iter().find(|p| p.worktree == *key)).map(|p| {
            let state = p.state.as_ref();
            let branch = state.and_then(|s| s.head.as_ref()).map(head_name).unwrap_or_default();
            let ahead = state.and_then(|s| s.ahead_behind).map_or(0, |(ahead, _)| ahead);
            format!("{}: {branch} ({})", p.title, counted(ahead as usize, "commit", "commits"))
        });
        (board.push_all.clone(), lines.collect())
    }

    pub(crate) fn request_push_all(&mut self, cx: &mut Context<Self>) {
        let (worktrees, lines) = self.push_all_lines();
        if worktrees.is_empty() || self.work.is_pushing_all {
            return;
        }
        let count = crate::formatting::count(worktrees.len());
        let (title, lead, button) = if worktrees.len() == 1 {
            ("Push 1 Branch?".to_string(), "This branch will be pushed to its upstream branch:", "Push Branch".to_string())
        } else {
            (format!("Push {count} Branches?"), "These branches will be pushed to their upstream branches:", format!("Push {count} Branches"))
        };
        self.ask(Question { title, message: format!("{lead}\n\n{}", bullets(&lines)), button, action: Confirmed::PushAll(worktrees) }, cx);
    }

    pub(crate) fn push_all_now(&mut self, worktrees: Vec<String>, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone().filter(|_| !self.work.is_pushing_all) else { return };
        self.work.is_pushing_all = true;
        let pieces = self.pieces();
        // A repository's worktrees go one after another: they share its refs.
        let mut groups: BTreeMap<String, Vec<(String, PathBuf)>> = BTreeMap::new();
        let mut waiting: BTreeMap<String, (PathBuf, Vec<String>)> = BTreeMap::new();
        let mut problems = Vec::new();
        let total = worktrees.len();
        for key in worktrees {
            let (Some(path), Some(piece)) = (self.worktree_path(&key), pieces.iter().find(|p| p.worktree == key)) else { continue };
            if self.is_busy_in(&key) || self.work.running.contains(&key) {
                let branch = piece.state.as_ref().and_then(|s| s.head.as_ref()).map(head_name).unwrap_or_default();
                problems.push(format!("{}, {branch}: Another operation is in progress.", piece.title));
                continue;
            }
            self.work.running.insert(key);
            if let Some(record) = self.listed(&piece.repository).and_then(|p| self.store.record(&p)) {
                waiting.insert(piece.repository.clone(), (record.path.clone(), record.tags_to_push.clone()));
            }
            groups.entry(piece.repository.clone()).or_default().push((piece.title.clone(), path));
        }
        let results = in_batches(
            groups.into_iter().map(|(key, group)| (waiting.remove(&key).unwrap_or_default(), group)).collect(),
            PUSHES_AT_ONCE,
            move |((listed, tags), group): ((PathBuf, Vec<String>), Vec<(String, PathBuf)>)| {
                let pushed = group.into_iter().map(|(title, path)| (title, push_one(&runtime, &path, &tags), path)).collect::<Vec<_>>();
                (listed, tags, pushed)
            },
            cx.background_executor(),
        );
        cx.spawn(async move |this, cx| {
            let mut pushed = 0;
            while let Ok((listed, tags, group)) = results.recv().await {
                let told = this.update(cx, |this, cx| {
                    if group.iter().any(|(_, outcome, _)| matches!(outcome, Pushed::Done)) {
                        this.unqueue_tags(&listed, &tags);
                    }
                    for (title, outcome, path) in group {
                        match outcome {
                            Pushed::Done => pushed += 1,
                            Pushed::Not { branch: Some(branch), why } => problems.push(format!("{title}, {branch}: {why}")),
                            Pushed::Not { branch: None, why } => problems.push(format!("{title}: {why}")),
                        }
                        this.after_step(&key_of(&path), cx);
                    }
                });
                if told.is_err() {
                    return;
                }
            }
            this.update(cx, |this, cx| {
                this.work.is_pushing_all = false;
                if problems.is_empty() {
                    this.notice = Some(Notice::done(format!("Pushed {}.", counted(pushed, "branch", "branches"))));
                } else {
                    let count = crate::formatting::count;
                    let title = if pushed == 0 { "No Branches Were Pushed".into() } else { format!("Pushed {} of {} Branches", count(pushed), count(total)) };
                    this.report_in_alert(title, format!("These weren't pushed:\n\n{}", bullets(&problems)));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // MARK: Watched folders

    /// The Watch Folder panel.
    pub(crate) fn choose_watched_folder(&mut self, cx: &mut Context<Self>) {
        self.popover = None;
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some("Watch".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            this.update(cx, |this, cx| this.watch_folders(paths, cx)).ok();
        })
        .detach();
    }

    fn watch_folders(&mut self, folders: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut already = Vec::new();
        for folder in folders {
            if self.store.preferences.watched_folders.iter().any(|f| same_path(f, &folder)) {
                already.push(self.folder_name(&folder));
            } else {
                self.store.preferences.watched_folders.push(folder.clone());
                self.work.scans.push_back((folder, true));
            }
        }
        self.store.save();
        if !already.is_empty() {
            self.tell_scan(false, format!("Already watching {}", joined(&already)));
        }
        self.scan_next(cx);
        cx.notify();
    }

    pub(crate) fn stop_watching(&mut self, folder: &Path, cx: &mut Context<Self>) {
        self.store.preferences.watched_folders.retain(|f| !same_path(f, folder));
        self.work.scans.retain(|(f, _)| !same_path(f, folder));
        self.work.scan_report = None;
        self.store.save();
        cx.notify();
    }

    /// Looks in every watched folder again, unless that was just done.
    pub(crate) fn scan_watched_folders(&mut self, cx: &mut Context<Self>) {
        if self.work.last_scan.is_some_and(|at| at.elapsed() < SCAN_AGE) || !self.work.scans.is_empty() || self.work.is_scanning {
            return;
        }
        self.work.last_scan = Some(Instant::now());
        self.work.scans = self.store.preferences.watched_folders.iter().map(|f| (f.clone(), false)).collect();
        self.scan_next(cx);
    }

    fn scan_next(&mut self, cx: &mut Context<Self>) {
        if self.work.is_scanning {
            return;
        }
        let (Some(runtime), Some((folder, tells))) = (self.runtime.clone(), self.work.scans.pop_front()) else { return };
        self.work.is_scanning = true;
        let listed: HashSet<String> = self.store.repositories.iter().map(|r| key_of(&r.path)).collect();
        let excluded: HashSet<String> = self.store.preferences.watched_folder_exclusions.iter().map(|p| key_of(p)).collect();
        let cloning: Vec<String> = self.cloning.tasks.iter().map(|t| key_of(&t.request.path)).collect();
        let looked_in = folder.clone();
        let job = cx.background_executor().spawn(async move {
            let found = espalier_core::discovery::repositories_in(&looked_in, &|| false);
            let is_new = |p: &PathBuf| {
                let key = key_of(p);
                !listed.contains(&key) && !excluded.contains(&key) && !cloning.contains(&key)
            };
            found.into_iter().filter(is_new).map(|p| (remote_url(&runtime, &p), p)).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let found = job.await;
            this.update(cx, |this, cx| {
                this.work.is_scanning = false;
                // It may have been taken off the list while it was looked in.
                if this.store.preferences.watched_folders.iter().any(|f| same_path(f, &folder)) {
                    let mut added = 0;
                    for (remote, path) in found {
                        if this.store.record(&path).is_none() {
                            this.store.repositories.push(crate::store::RepositoryRecord { path: path.clone(), remote, ..Default::default() });
                            this.read_soon(&path, false, cx);
                            added += 1;
                        }
                    }
                    let name = this.folder_name(&folder);
                    if added > 0 {
                        this.store.save();
                        this.tell_scan(true, format!("Added {} from {name}", counted(added, "repository", "repositories")));
                    } else if tells {
                        this.tell_scan(false, format!("No new repositories in {name}"));
                    }
                }
                this.scan_next(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Says what a look in a folder found: in a toast and in Settings.
    fn tell_scan(&mut self, is_success: bool, message: String) {
        if self.notice.is_none() {
            self.notice = Some(if is_success { Notice::done(message.clone()) } else { Notice::note(message.clone()) });
        }
        self.work.scan_report = Some((is_success, message));
    }

    /// A folder's name, or its path when two watched folders share one.
    pub(crate) fn folder_name(&self, folder: &Path) -> String {
        let name = repository_name(folder);
        let shares = |f: &&PathBuf| !same_path(f, folder) && repository_name(f).eq_ignore_ascii_case(&name);
        if self.store.preferences.watched_folders.iter().any(|f| shares(&f)) { short_path(folder) } else { name }
    }

    /// The watched folder a repository is in.
    pub(crate) fn watched_folder_of(&self, path: &Path) -> Option<&PathBuf> {
        let key = key_of(path) + "\\";
        self.store.preferences.watched_folders.iter().find(|f| key.starts_with(&(key_of(f) + "\\")))
    }
}

fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

pub(crate) fn remote_url(runtime: &GitRuntime, path: &Path) -> Option<String> {
    let options = ExecOptions { success_exit_codes: vec![0, 1], ..Default::default() };
    let out = runtime.git(&["config", "--get", "remote.origin.url"], path, "getRemoteURL", &options).ok()?;
    Some(out.stdout_text().trim().to_string()).filter(|url| !url.is_empty())
}

pub(crate) fn head_name(head: &Head) -> String {
    match head {
        Head::Branch(name) | Head::Unborn(name) => name.clone(),
        Head::Detached(sha) => sha.chars().take(7).collect(),
    }
}

/// A path with the home folder as `~`.
pub(crate) fn short_path(path: &Path) -> String {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    match home.as_ref().and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~\\{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The repositories the events changed, by the worktree each path is in.
fn changed_repositories(events: Vec<notify::Result<notify::Event>>, watched: &[(String, WatchedPaths)], runtime: &GitRuntime) -> HashSet<String> {
    let mut changed = HashSet::new();
    for (repository, paths) in watched {
        if changed.contains(repository) {
            continue;
        }
        let concerns = |event: &notify::Event| {
            event.need_rescan() || event.paths.iter().any(|p| p.starts_with(&paths.work_tree) || p.starts_with(&paths.git_dir) || p.starts_with(&paths.common_dir))
        };
        let own: Vec<_> = events.iter().filter_map(|e| e.as_ref().ok()).filter(|e| concerns(e)).cloned().map(Ok).collect();
        if !own.is_empty() && crate::refreshing::is_change(&own, paths, runtime) {
            changed.insert(repository.clone());
        }
    }
    changed
}

