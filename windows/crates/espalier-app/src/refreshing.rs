// Keeping the window current: the repository's folder is watched, and a
// change git would report reads the repository again off the main thread
// (RepositoryWatcher, RefreshScheduler); its remotes are fetched every hour
// (BackgroundFetcher).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use espalier_core::watch::{Change, WatchedPaths};
use espalier_git::{ExecOptions, GitRuntime};
use gpui::{Context, Task};
use notify::Watcher;

use crate::repo::RepoSnapshot;
use crate::views::MainWindow;

/// A burst of events ends after this long without one, or in any case
/// after the maximum.
const QUIET_PERIOD: Duration = Duration::from_millis(300);
const MAXIMUM_DELAY: Duration = Duration::from_secs(1);

const FETCH_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// A repository fetched more recently than this isn't fetched again.
const MINIMUM_FETCH_AGE: Duration = Duration::from_secs(30 * 60);

/// The current repository's watcher and hourly fetch; both end when this
/// is dropped.
pub struct Upkeep {
    _watcher: Option<notify::RecommendedWatcher>,
    _tasks: Vec<Task<()>>,
}

/// Where the background refresh stands.
#[derive(Default)]
pub struct RefreshState {
    /// Counts the reads of the repository started, and the newest shown: a
    /// read that a newer one overtook is dropped.
    started: u64,
    shown: u64,
    is_running: bool,
    /// Something changed since the running refresh started.
    is_stale: bool,
}

impl RefreshState {
    pub fn start(&mut self) -> u64 {
        self.started += 1;
        self.started
    }

    /// Whether read `ticket` is newer than what shows, which it then is.
    pub fn takes(&mut self, ticket: u64) -> bool {
        let is_newer = ticket > self.shown;
        self.shown = self.shown.max(ticket);
        is_newer
    }

    pub fn has_loaded(&self) -> bool {
        self.shown > 0
    }

    /// Which read shows.
    pub fn version(&self) -> u64 {
        self.shown
    }
}

impl MainWindow {
    /// Reads the repository again off the main thread. A running operation
    /// reads it itself when it ends.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else { return };
        if self.repo.path.as_os_str().is_empty() || self.repo.busy.is_some() {
            return;
        }
        if self.repo.refresh.is_running {
            self.repo.refresh.is_stale = true;
            return;
        }
        self.repo.refresh.is_running = true;
        self.repo.refresh.is_stale = false;
        let ticket = self.repo.refresh.start();
        let (path, theme, request) = (self.repo.path.clone(), self.theme.definition, self.history_request());
        let read = path.clone();
        let task = cx.background_executor().spawn(async move { RepoSnapshot::load(&runtime, &path, &theme, &request).map_err(|e| e.to_string()) });
        cx.spawn(async move |this, cx| {
            let fresh = task.await;
            this.update(cx, |this, cx| this.in_repository(&read, cx, |this, cx| {
                this.repo.refresh.is_running = false;
                if this.repo.busy.is_some() {
                    return;
                }
                if this.repo.refresh.takes(ticket) {
                    this.apply_snapshot(fresh.map(Rc::new));
                    this.reconcile_amending(cx);
                    this.continue_search(cx);
                    this.settle_stash_restore(cx);
                    cx.notify();
                }
                if this.repo.refresh.is_stale {
                    this.refresh(cx);
                }
            }))
            .ok();
        })
        .detach();
    }

    /// Watches the repository that opened, and fetches its remotes from
    /// time to time.
    pub(crate) fn start_upkeep(&mut self, cx: &mut Context<Self>) {
        let is_first = self.repo.upkeep.take().is_none();
        let (Some(runtime), Ok(snapshot)) = (self.runtime.clone(), &self.repo.snapshot) else { return };
        let git_dir = snapshot.git_dir.clone();
        let paths = WatchedPaths { work_tree: self.repo.path.clone(), common_dir: common_dir(&git_dir), git_dir: git_dir.clone() };

        let (sender, receiver) = async_channel::unbounded();
        let watcher = notify::recommended_watcher(move |event| {
            let _ = sender.try_send(event);
        });
        let watcher = watcher.ok().map(|mut watcher| {
            let mut roots = vec![&paths.work_tree];
            for dir in [&paths.common_dir, &paths.git_dir] {
                if !roots.iter().any(|root| dir.starts_with(root)) {
                    roots.push(dir);
                }
            }
            for root in roots {
                // A folder that can't be watched is read when the window
                // comes back to the front.
                let _ = watcher.watch(root, notify::RecursiveMode::Recursive);
            }
            watcher
        });
        let watching = {
            let runtime = runtime.clone();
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
                    let (paths, runtime) = (paths.clone(), runtime.clone());
                    if !cx.background_executor().spawn(async move { is_change(&events, &paths, &runtime) }).await {
                        continue;
                    }
                    if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                        return;
                    }
                }
            })
        };

        // The first repository after launch waits a little, so the launch
        // itself stays light and copies of the app don't fetch in step.
        let skew = skew();
        let fetched = self.repo.path.clone();
        let fetching = cx.spawn(async move |this, cx| {
            let mut delay = if is_first { skew } else { Duration::ZERO };
            loop {
                cx.background_executor().timer(delay).await;
                delay = FETCH_INTERVAL + skew;
                let age = std::fs::metadata(git_dir.join("FETCH_HEAD")).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
                if age.is_some_and(|age| age < MINIMUM_FETCH_AGE) {
                    continue;
                }
                let Ok(job) = this.update(cx, |this, _| this.background_fetch()) else { return };
                let Some(job) = job else { continue };
                // A remote that can't be reached is tried again next time.
                let Ok(running) = this.update(cx, |this, cx| this.locked(fetched.clone(), cx, job)) else { return };
                let result = running.await;
                let told = this.update(cx, |this, cx| {
                    this.in_repository(&fetched, cx, |this, cx| {
                        this.background_fetch_ended(fetched.clone(), result);
                        this.refresh(cx);
                    });
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        });
        self.repo.upkeep = Some(Upkeep { _watcher: watcher, _tasks: vec![watching, fetching, self.pruning(cx)] });
    }

    /// The hourly fetch of every remote, which never asks to sign in.
    fn background_fetch(&self) -> Option<impl FnOnce() -> Result<(), espalier_git::GitError> + Send + use<>> {
        let (Some(runtime), Ok(s)) = (self.runtime.clone(), &self.repo.snapshot) else { return None };
        if self.repo.busy.is_some() || s.remotes.is_empty() {
            return None;
        }
        let remotes = espalier_git::remotes_to_fetch(s.status.current_upstream_branch.as_deref(), &s.remotes, true);
        let path = self.repo.path.clone();
        let mut options = ExecOptions::default();
        options.is_background = true;
        Some(move || espalier_git::fetch_and_fast_forward(&runtime, &path, &remotes, &options))
    }
}

/// Whether any of the events is a change git would report.
pub(crate) fn is_change(events: &[notify::Result<notify::Event>], paths: &WatchedPaths, runtime: &GitRuntime) -> bool {
    use notify::event::{EventKind, ModifyKind};
    let mut files = BTreeSet::new();
    for event in events {
        // Lost events, or a watch that failed: anything may have changed.
        let Ok(event) = event else { return true };
        if event.need_rescan() {
            return true;
        }
        if matches!(event.kind, EventKind::Access(_)) {
            continue;
        }
        // A folder is modified whenever its entries are; they say what.
        let is_listing = matches!(event.kind, EventKind::Modify(kind) if !matches!(kind, ModifyKind::Name(_)));
        for path in &event.paths {
            match paths.classify(path) {
                Change::Repository => return true,
                Change::File(_) if is_listing && path.is_dir() => {}
                Change::File(file) => {
                    files.insert(file);
                }
                Change::Nothing => {}
            }
        }
    }
    !files.is_empty() && !all_ignored(runtime, &paths.work_tree, &files)
}

/// Whether git ignores every one of `files`.
fn all_ignored(runtime: &GitRuntime, work_tree: &Path, files: &BTreeSet<String>) -> bool {
    let stdin = files.iter().flat_map(|f| f.bytes().chain([0])).collect();
    // 1 says none is ignored.
    let options = ExecOptions { stdin: Some(stdin), success_exit_codes: vec![0, 1], ..Default::default() };
    let Ok(output) = runtime.git(&["check-ignore", "-z", "--stdin"], work_tree, "getIgnoredPaths", &options) else { return false };
    output.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()).count() == files.len()
}

/// The git directory a linked worktree's belongs to.
pub(crate) fn common_dir(git_dir: &Path) -> PathBuf {
    match std::fs::read_to_string(git_dir.join("commondir")) {
        // "../..", from the worktree's own.
        Ok(text) => {
            let joined = git_dir.join(text.trim());
            std::path::absolute(&joined).unwrap_or(joined)
        }
        Err(_) => git_dir.to_path_buf(),
    }
}

/// This run's background delay: 1 to 30 seconds.
pub(crate) fn skew() -> Duration {
    let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    Duration::from_millis(1000 + u64::from(nanos / 1000) % 29_001)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(path: &Path) -> notify::Result<notify::Event> {
        Ok(notify::Event::new(notify::EventKind::Create(notify::event::CreateKind::File)).add_path(path.to_path_buf()))
    }

    #[test]
    fn ignored_files_are_no_change() {
        let runtime = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let dir = std::env::temp_dir().join(format!("espalier-watch-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("build")).unwrap();
        runtime.git(&["init"], &dir, "test", &ExecOptions::default()).unwrap();
        std::fs::write(dir.join(".gitignore"), "build/\n").unwrap();
        std::fs::write(dir.join("build/out.txt"), "x").unwrap();
        std::fs::write(dir.join("caf\u{e9}.txt"), "x").unwrap();
        let paths = WatchedPaths { work_tree: dir.clone(), git_dir: dir.join(".git"), common_dir: dir.join(".git") };
        let changes = |names: &[&str]| is_change(&names.iter().map(|n| event(&dir.join(n))).collect::<Vec<_>>(), &paths, &runtime);
        let results = [changes(&["build/out.txt"]), changes(&["build/out.txt", "caf\u{e9}.txt"]), changes(&[".git/index.lock"]), changes(&[".git/index"])];
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(results, [false, true, false, true]);
    }
}
