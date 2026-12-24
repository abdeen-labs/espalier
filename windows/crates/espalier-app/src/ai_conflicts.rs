// Conflicts resolved by a model the user set up: Resolve with AI in the
// operation panel, the sheet that shows the model at work and what it made
// of each file, and applying that and going on (AIConflictSheet,
// AIConflictSummary, AIResolutionChanges, RepositoryAIModel).

use crate::motion::Washed;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use espalier_ai::{
    pull_request_numbers, repository_instructions, resolve_conflicts, AiError, ConflictCommit, ConflictContents, ConflictContext, ConflictFile,
    ConflictOutcome, ConflictPullRequest, ConflictSide, Feature, Reference, Resolution, RetryPolicy, Status, MAX_FILE_SIZE,
};
use espalier_git::{
    apply_resolutions, commits_of_sides, deleted_side, merge_head_branch, read_conflicted, resolution_source, AppFileStatusKind, Commit, ConflictedText,
    DiffLineKind, ExecOptions, FileChange, GitRuntime, InProgress, Side, WorkingDirectoryFile,
};
use espalier_github::Api;
use espalier_theme::{metrics, text_style};
use gpui::{div, prelude::*, px, AnyElement, Context, Div, MouseButton, Pixels, Point, SharedString, Stateful};

use crate::branches::Sheet;
use crate::changes::{checkbox, Check};
use crate::conflicts::FileConflict;
use crate::diff_view::{DiffPane, DiffPlace};
use crate::formatting::count;
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::style::{card_shadow, hsla, mono, sans, ThemeExt};
use crate::views::MainWindow;

const FEATURE: Feature = Feature::ConflictResolution;
const WIDTH: f32 = 820.;
const HEIGHT: f32 = 620.;
const LIST_WIDTH: f32 = 220.;
const MOST_COMMITS: usize = 10;
const MOST_PULL_REQUESTS: usize = 10;
const LINE_INTERVAL: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_millis(250);

/// The conflicts a round is about: the operation, its step, and HEAD.
type Key = (InProgress, Option<String>);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Progress {
    is_analyzing: bool,
    done: usize,
    total: usize,
}

/// A model at work. Dropping it stops the work.
struct Round {
    files: Vec<String>,
    progress: Arc<Mutex<Progress>>,
    cancelled: Arc<AtomicBool>,
    started: Instant,
}

impl Round {
    fn new(files: Vec<String>) -> Self {
        Self { files, progress: Arc::default(), cancelled: Arc::default(), started: Instant::now() }
    }

    fn progress(&self) -> Progress {
        self.progress.lock().map(|p| *p).unwrap_or_default()
    }
}

impl Drop for Round {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

struct Results {
    context: ConflictContext,
    outcome: ConflictOutcome,
    /// The failed files being asked about again.
    retry: Option<Round>,
}

impl Results {
    /// Why the model has nothing for a file.
    fn problem(&self, path: &str) -> Option<String> {
        let failed = self.outcome.failed.iter().find(|(p, _)| p == path).map(|(_, error)| error.message.clone());
        failed.or_else(|| self.outcome.not_attempted.iter().any(|p| p == path).then(|| "Not attempted after an earlier request failed.".into()))
    }
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Resolving(Round),
    Resolved(Box<Results>),
    Failed(AiError),
}

#[derive(Default)]
pub struct AiConflicts {
    state: State,
    model: String,
    key: Option<Key>,
    /// The last round started, which doesn't start again by itself.
    last: Option<Key>,
    /// The operation whose later conflicts are the model's too.
    opted_in: Option<InProgress>,
    /// The sides picked over the model's suggestions.
    choices: HashMap<String, Side>,
    pub start_error: Option<String>,
    apply_error: Option<String>,
    /// The operation goes on once the repository is read again.
    pub continues: bool,
    shows_changes: bool,
    selected: Option<String>,
    /// The file and side the diff is of.
    shown: Option<(String, Option<Side>)>,
    pub diff: DiffPane,
}

impl AiConflicts {
    pub fn is_shown(&self) -> bool {
        !matches!(self.state, State::Idle)
    }

    fn round(&self) -> Option<&Round> {
        match &self.state {
            State::Resolving(round) => Some(round),
            State::Resolved(results) => results.retry.as_ref(),
            _ => None,
        }
    }

    fn close(&mut self) {
        self.state = State::Idle;
        self.key = None;
        self.opted_in = None;
        self.choices.clear();
        self.apply_error = None;
        self.shows_changes = false;
        self.selected = None;
        self.shown = None;
        self.diff.clear();
    }
}

fn is_same_operation(a: &InProgress, b: &InProgress) -> bool {
    match (a, b) {
        (InProgress::Rebase { onto: a, branch: x, .. }, InProgress::Rebase { onto: b, branch: y, .. }) => (a, x) == (b, y),
        _ => a == b,
    }
}

// MARK: - What the model is told

/// Everything read off the main thread before the model is asked.
struct Gathering {
    runtime: GitRuntime,
    root: std::path::PathBuf,
    files: Vec<WorkingDirectoryFile>,
    is_merge: bool,
    ours: String,
    theirs: Option<String>,
    /// What the other side is called without a branch.
    theirs_fallback: &'static str,
    ours_is_branch: bool,
    local_commits: std::collections::HashSet<String>,
    current: Option<ConflictPullRequest>,
    open: Vec<ConflictPullRequest>,
    github: Option<(espalier_github::Account, (String, String), Arc<dyn espalier_github::Transport>)>,
}

impl Gathering {
    fn context(self) -> ConflictContext {
        let options = ExecOptions::default();
        let theirs = self.theirs.clone().or_else(|| self.is_merge.then(|| merge_head_branch(&self.runtime, &self.root, &options)).flatten());
        let files = self.files.iter().map(|file| {
            let contents = match read_conflicted(&self.root, file, MAX_FILE_SIZE) {
                ConflictedText::Text(text) => ConflictContents::Text(text),
                ConflictedText::DeletedBy(Side::Ours) => ConflictContents::DeletedBy(ConflictSide::Ours),
                ConflictedText::DeletedBy(Side::Theirs) => ConflictContents::DeletedBy(ConflictSide::Theirs),
                ConflictedText::UnresolvablePath => ConflictContents::UnresolvablePath,
                ConflictedText::OutsideRepository => ConflictContents::OutsideRepository,
                ConflictedText::TooLarge => ConflictContents::TooLarge,
                ConflictedText::Unreadable => ConflictContents::Unreadable,
            };
            ConflictFile::new(&file.path, contents)
        });
        let files = files.collect();
        let branches = theirs.as_ref().filter(|_| self.ours_is_branch);
        let commits = branches.and_then(|theirs| commits_of_sides(&self.runtime, &self.root, &self.ours, theirs, MOST_COMMITS, &options));
        let (ours_commits, theirs_commits) = commits.unwrap_or_default();
        let numbers = pull_request_numbers(ours_commits.iter().chain(&theirs_commits).flat_map(|c| [c.summary.as_str(), c.body.as_str()]));
        let commit = |c: Commit| ConflictCommit { is_on_remote: !self.local_commits.contains(&c.sha), sha: c.sha, short_sha: c.short_sha, summary: c.summary };
        ConflictContext {
            pull_requests: self.pull_requests(numbers),
            our_commits: ours_commits.into_iter().map(commit).collect(),
            their_commits: theirs_commits.into_iter().map(commit).collect(),
            ours: self.ours,
            theirs: theirs.unwrap_or_else(|| self.theirs_fallback.into()),
            files,
        }
    }

    /// The current branch's pull request, then the ones the commits
    /// mention. One that can't be read is left out.
    fn pull_requests(&self, numbers: Vec<u64>) -> Vec<ConflictPullRequest> {
        let Some((account, (owner, name), transport)) = &self.github else { return self.current.clone().into_iter().collect() };
        let current = self.current.as_ref().map(|p| p.number);
        let numbers: Vec<u64> = numbers.into_iter().filter(|n| Some(*n) != current).take(MOST_PULL_REQUESTS).collect();
        let read = |number: u64| {
            let open = self.open.iter().find(|p| p.number == number).cloned();
            open.or_else(|| {
                let api = Api { endpoint: &account.endpoint, token: &account.token, transport: &**transport };
                api.pull_request(owner, name, number).ok().map(|p| ConflictPullRequest { number, title: p.title, body: p.body })
            })
        };
        let found: Vec<_> = std::thread::scope(|scope| {
            let threads: Vec<_> = numbers.iter().map(|n| scope.spawn(|| read(*n))).collect();
            threads.into_iter().filter_map(|t| t.join().ok().flatten()).collect()
        });
        self.current.iter().cloned().chain(found).collect()
    }
}

impl MainWindow {
    // MARK: Rounds

    fn conflict_key(&self) -> Option<Key> {
        Some((self.operation()?, self.current_tip()))
    }

    /// The files still to resolve that no side was picked for.
    fn files_to_resolve(&self) -> Vec<WorkingDirectoryFile> {
        let Ok(s) = &self.repo.snapshot else { return Vec::new() };
        let is_open = |f: &&WorkingDirectoryFile| matches!(self.file_conflict(f), Some(FileConflict::Markers(_) | FileConflict::Manual { .. }));
        s.status.files.iter().filter(is_open).filter(|f| !self.repo.ai_conflicts.choices.contains_key(&f.path)).cloned().collect()
    }

    /// Resolve with AI: asks for a provider, a model, and the user's
    /// agreement, whichever is missing, then sends the conflicts.
    pub(crate) fn start_ai_conflicts(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        self.repo.ai_conflicts.start_error = None;
        cx.notify();
        if !self.store.preferences.ai_enabled {
            return;
        }
        let at = at.unwrap_or_else(|| gpui::point(px(self.window_width / 2.), px(100.)));
        match self.ai.settings.status(FEATURE) {
            Status::NeedsProvider => self.ask_for_model(at, FEATURE, true),
            Status::NeedsModelChoice => self.ask_for_model(at, FEATURE, false),
            Status::NeedsConsent(disclosure) => self.repo.sheet = Some(Sheet::AiConsent(disclosure, FEATURE)),
            Status::Ready => {
                if let Err(message) = self.begin_round(cx) {
                    self.repo.ai_conflicts.start_error = Some(message);
                }
            }
        }
    }

    fn begin_round(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let (Some(key), Some(runtime)) = (self.conflict_key(), self.runtime.clone()) else { return Err("There are no conflicts to resolve.".into()) };
        if self.repo.ai_conflicts.round().is_some() || self.repo.busy.is_some() {
            return Err("Wait for what's running to finish.".into());
        }
        let files = self.files_to_resolve();
        if files.is_empty() {
            return Err("There are no conflicted files to resolve.".into());
        }
        let s = self.repo.snapshot.as_ref().map_err(String::clone)?;
        let names = self.side_names();
        let ours_is_branch = names.ours.as_ref().is_some_and(|ours| s.branches.iter().any(|b| b.name == *ours));
        let ours = match names.ours {
            Some(name) if ours_is_branch || !name.chars().all(|c| c.is_ascii_hexdigit()) => name,
            Some(sha) => sha.chars().take(9).collect(),
            None => "HEAD".into(),
        };
        let described = |p: &espalier_github::PullRequest| ConflictPullRequest { number: p.number, title: p.title.clone(), body: p.body.clone() };
        let link = self.github.link.as_ref();
        let gathering = Gathering {
            runtime,
            root: self.repo.path.clone(),
            is_merge: matches!(key.0, InProgress::Merge { .. }),
            theirs_fallback: match key.0 {
                InProgress::Merge { .. } => "incoming branch",
                InProgress::Rebase { .. } => "incoming commit",
                InProgress::CherryPick => "cherry-picked commit",
                InProgress::Revert => "reverted commit",
            },
            ours,
            theirs: names.theirs,
            ours_is_branch,
            local_commits: s.local_commits.clone(),
            current: self.current_pull_request().map(described),
            open: self.github.pulls.iter().flatten().map(described).collect(),
            github: link.and_then(|l| Some((l.account.clone()?, l.target.clone(), self.github.transport.clone()))),
            files,
        };
        let round = Round::new(gathering.files.iter().map(|f| f.path.clone()).collect());
        self.repo.ai_conflicts.close();
        self.repo.ai_conflicts.last = Some(key.clone());
        self.repo.ai_conflicts.key = Some(key);
        self.ask_model(round, move || gathering.context(), cx)
    }

    /// Asks again about the files that failed.
    fn retry_ai_conflicts(&mut self, cx: &mut Context<Self>) {
        self.repo.ai_conflicts.apply_error = None;
        let State::Resolved(results) = &self.repo.ai_conflicts.state else { return };
        if results.retry.is_some() || self.repo.busy.is_some() {
            return;
        }
        if let Status::NeedsConsent(disclosure) = self.ai.settings.status(FEATURE) {
            self.repo.sheet = Some(Sheet::AiConsent(disclosure, FEATURE));
            return cx.notify();
        }
        let outcome = &results.outcome;
        let paths: Vec<String> = outcome.failed.iter().map(|(p, _)| p).chain(&outcome.not_attempted).cloned().collect();
        let context = results.context.restricted(&paths);
        if let Err(message) = self.ask_model(Round::new(paths), move || context, cx) {
            self.repo.ai_conflicts.apply_error = Some(message);
        }
        cx.notify();
    }

    fn ask_model(&mut self, round: Round, context: impl FnOnce() -> ConflictContext + Send + 'static, cx: &mut Context<Self>) -> Result<(), String> {
        let request = self.ai.settings.request(FEATURE)?.ok_or("Choose a model in Settings ▸ AI.")?;
        if let Some((_, model)) = self.ai.settings.model(FEATURE) {
            self.repo.ai_conflicts.model = model.reasoning_effort.map_or(model.name.clone(), |e| format!("{} · {}", model.name, e.title()));
        }
        let (path, transport) = (self.repo.path.clone(), self.ai.transport.clone());
        let (cancelled, progress) = (round.cancelled.clone(), round.progress.clone());
        match &mut self.repo.ai_conflicts.state {
            State::Resolved(results) => results.retry = Some(round),
            state => *state = State::Resolving(round),
        }
        let task = {
            let cancelled = cancelled.clone();
            cx.background_executor().spawn(async move {
                let context = context();
                let report = |done, total| {
                    if let Ok(mut progress) = progress.lock() {
                        // Requests finish in any order.
                        *progress = Progress { is_analyzing: true, done: progress.done.max(done), total };
                    }
                };
                report(0, 0);
                let result = resolve_conflicts(&*transport, RetryPolicy::default(), &request, &context, &repository_instructions(&path), &cancelled, &report);
                (context, result)
            })
        };
        let is_running = move |this: &Self| this.repo.ai_conflicts.round().is_some_and(|r| Arc::ptr_eq(&r.cancelled, &cancelled));
        let is_current = is_running.clone();
        cx.spawn(async move |this, cx| {
            let (context, result) = task.await;
            this.update(cx, |this, cx| {
                if is_current(this) {
                    this.finish_round(context, result);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        // The sheet's progress and its passing lines. Agreement taken back
        // in Settings stops the work.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let goes_on = this.update(cx, |this, cx| {
                if !is_running(this) {
                    return false;
                }
                if this.ai.settings.status(FEATURE) != Status::Ready {
                    this.stop_ai_conflicts();
                }
                cx.notify();
                true
            });
            if !goes_on.unwrap_or(false) {
                break;
            }
        })
        .detach();
        cx.notify();
        Ok(())
    }

    fn finish_round(&mut self, context: ConflictContext, result: Result<ConflictOutcome, AiError>) {
        let ai = &mut self.repo.ai_conflicts;
        if let State::Resolved(results) = &mut ai.state {
            let round = results.retry.take();
            let retried = result.unwrap_or_else(|error| {
                let failed = round.iter().flat_map(|r| &r.files).map(|path| (path.clone(), error.clone())).collect();
                ConflictOutcome { failed, ..Default::default() }
            });
            results.outcome = std::mem::take(&mut results.outcome).merged(retried);
            // The files may have a resolution to show now.
            ai.shown = None;
            return;
        }
        match result {
            Ok(outcome) => {
                ai.opted_in = ai.key.as_ref().map(|(operation, _)| operation.clone());
                ai.state = State::Resolved(Box::new(Results { context, outcome, retry: None }));
            }
            Err(error) => {
                ai.opted_in = None;
                ai.state = State::Failed(error);
            }
        }
    }

    /// Stop: a retry leaves the results as they were.
    fn stop_ai_conflicts(&mut self) {
        match &mut self.repo.ai_conflicts.state {
            State::Resolved(results) => results.retry = None,
            State::Resolving(_) => self.repo.ai_conflicts.close(),
            _ => {}
        }
    }

    /// Escape: Stop, or Switch to Manual.
    pub(crate) fn leave_ai_conflicts(&mut self, cx: &mut Context<Self>) {
        if self.repo.busy.is_some() {
            return;
        }
        if matches!(self.repo.ai_conflicts.state, State::Resolving(_)) {
            self.stop_ai_conflicts();
        } else {
            let changes: Vec<_> = self.repo.ai_conflicts.choices.drain().map(|(path, side)| (path, FileChange::Side(side))).collect();
            self.repo.ai_conflicts.close();
            // The sides picked in the sheet stay picked.
            if !changes.is_empty() {
                self.run("Resolving".into(), cx, move |rt, path, opts| apply_resolutions(rt, path, &changes, opts), |this, result| {
                    if let Err(error) = result {
                        this.fail(&error, None);
                    }
                });
            }
        }
        cx.notify();
    }

    fn abort_from_ai_conflicts(&mut self, cx: &mut Context<Self>) {
        if self.repo.busy.is_none() {
            self.repo.ai_conflicts.close();
            self.abort_operation(cx);
        }
    }

    /// Follows the operation: what a model made of its conflicts is only
    /// for them, and its next ones may be the model's as well.
    pub(crate) fn follow_ai_conflicts(&mut self, cx: &mut Context<Self>) {
        if self.repo.busy.is_some() || self.repo.snapshot.is_err() {
            return;
        }
        let key = self.conflict_key();
        if self.repo.ai_conflicts.is_shown() && self.repo.ai_conflicts.key != key {
            let opted_in = self.repo.ai_conflicts.opted_in.take();
            self.repo.ai_conflicts.close();
            self.repo.ai_conflicts.opted_in = opted_in;
        }
        let Some(key) = key else {
            self.repo.ai_conflicts.last = None;
            self.repo.ai_conflicts.opted_in = None;
            self.repo.ai_conflicts.start_error = None;
            return;
        };
        self.repo.ai_conflicts.opted_in.take_if(|operation| !is_same_operation(operation, &key.0));
        let p = &self.store.preferences;
        let is_wanted = p.ai_enabled && (p.always_uses_ai_for_conflicts || self.repo.ai_conflicts.opted_in.is_some());
        if is_wanted && !self.repo.ai_conflicts.is_shown() && self.repo.ai_conflicts.last.as_ref() != Some(&key) {
            if !self.files_to_resolve().is_empty() && self.ai.settings.status(FEATURE) == Status::Ready {
                self.repo.ai_conflicts.last = Some(key);
                if let Err(message) = self.begin_round(cx) {
                    self.repo.ai_conflicts.start_error = Some(message);
                }
            }
        }
        self.follow_resolution_diff();
    }

    // MARK: Applying

    /// The files that still need the user: the model has nothing for them,
    /// and no side was picked. Whether it skipped them comes with each.
    fn files_left(&self, results: &Results) -> Vec<bool> {
        let open = self.files_to_resolve();
        let is_open = |path: &String| open.iter().any(|f| f.path == *path);
        let outcome = &results.outcome;
        let skipped = outcome.skipped.iter().map(|(p, _)| (p, true));
        let others = outcome.failed.iter().map(|(p, _)| p).chain(&outcome.not_attempted).map(|p| (p, false));
        skipped.chain(others).filter(|(p, _)| is_open(p)).map(|(_, is_skipped)| is_skipped).collect()
    }

    /// Commit Merge or Continue Rebase: writes the resolutions, stages
    /// them, and goes on with the operation.
    pub(crate) fn apply_ai_conflicts(&mut self, cx: &mut Context<Self>) {
        let State::Resolved(results) = &self.repo.ai_conflicts.state else { return };
        if self.repo.busy.is_some() || results.retry.is_some() || !self.files_left(results).is_empty() {
            return;
        }
        let mut changes = Vec::new();
        for file in &results.context.files {
            let suggested = results.outcome.resolutions.iter().find(|r| r.path == file.path);
            let change = match (self.repo.ai_conflicts.choices.get(&file.path), suggested.map(|r| &r.resolution)) {
                (Some(side), _) => FileChange::Side(*side),
                (None, Some(Resolution::Text(resolved))) => {
                    FileChange::Text { expected: file.text.clone().unwrap_or_default(), resolved: resolved.clone() }
                }
                (None, Some(Resolution::Keep)) => FileChange::Keep,
                (None, Some(Resolution::Delete)) => FileChange::Delete,
                (None, None) => continue,
            };
            changes.push((file.path.clone(), change));
        }
        let key = self.repo.ai_conflicts.key.clone();
        self.repo.ai_conflicts.apply_error = None;
        let root = self.repo.path.clone();
        self.run(
            "Applying resolutions".into(),
            cx,
            move |rt, path, opts| {
                // The operation may have moved on in a terminal.
                let status = espalier_git::get_status(rt, &root, true)?.and_then(|s| s.current_tip);
                let operation = espalier_git::in_progress(&espalier_git::git_dir(rt, path, opts)?);
                if operation.zip(Some(status)) != key {
                    return Err(espalier_git::GitError::Parse("The conflicts have changed since the model resolved them.".into()));
                }
                apply_resolutions(rt, path, &changes, opts)
            },
            |this, result| match result {
                Ok(_) => {
                    this.repo.ai_conflicts.state = State::Idle;
                    this.repo.ai_conflicts.choices.clear();
                    this.repo.ai_conflicts.continues = true;
                }
                Err(error) => this.repo.ai_conflicts.apply_error = Some(crate::branches::describe_branch_error(&error)),
            },
        );
    }

    pub(crate) fn choose_resolution(&mut self, path: String, side: Option<Side>, cx: &mut Context<Self>) {
        match side {
            Some(side) => self.repo.ai_conflicts.choices.insert(path, side),
            None => self.repo.ai_conflicts.choices.remove(&path),
        };
        cx.notify();
    }

    /// Shows the diff of the file selected in the Changes tab, as it's
    /// settled now.
    fn follow_resolution_diff(&mut self) {
        let State::Resolved(results) = &self.repo.ai_conflicts.state else { return };
        if !self.repo.ai_conflicts.shows_changes {
            return;
        }
        let paths = self.resolution_paths(results);
        let selected = self.repo.ai_conflicts.selected.clone().filter(|p| paths.contains(p)).or_else(|| paths.first().cloned());
        let shown = selected.clone().map(|path| {
            let side = self.repo.ai_conflicts.choices.get(&path).copied();
            (path, side)
        });
        if self.repo.ai_conflicts.shown == shown && self.repo.ai_conflicts.selected == selected {
            return;
        }
        let source = shown.as_ref().and_then(|(path, side)| {
            let suggested = results.outcome.resolutions.iter().find(|r| r.path == *path);
            let change = match (side, suggested.map(|r| &r.resolution)) {
                (Some(side), _) => Err(*side),
                (None, Some(Resolution::Text(text))) => Ok(text.as_str()),
                _ => return None,
            };
            Some(resolution_source(self.runtime.as_ref()?, &self.repo.path, path, change, &ExecOptions::default()))
        });
        self.repo.ai_conflicts.selected = selected;
        self.repo.ai_conflicts.shown = shown;
        match source {
            Some(Ok(source)) => self.load_diff(DiffPlace::Resolution, source),
            Some(Err(error)) => {
                self.repo.ai_conflicts.diff.clear();
                self.repo.ai_conflicts.apply_error = Some(error.to_string());
            }
            None => self.repo.ai_conflicts.diff.clear(),
        }
    }

    /// The sheet's files: conflicted, then skipped, then failed.
    fn resolution_paths(&self, results: &Results) -> Vec<String> {
        let (conflicted, failed) = self.conflicted_rows(results);
        conflicted.into_iter().chain(results.outcome.skipped.iter().map(|(p, _)| p.clone())).chain(failed).collect()
    }

    /// The files still conflicted that the model has something for, and the
    /// ones it failed on.
    fn conflicted_rows(&self, results: &Results) -> (Vec<String>, Vec<String>) {
        let files = self.repo.snapshot.as_ref().map(|s| s.status.files.as_slice()).unwrap_or_default();
        let is_skipped = |path: &str| results.outcome.skipped.iter().any(|(p, _)| p == path);
        let conflicted = files.iter().filter(|f| espalier_git::is_conflicted(f) && !is_skipped(&f.path)).map(|f| f.path.clone());
        conflicted.partition(|path| results.problem(path).is_none())
    }

    // MARK: - Drawing

    /// Resolve with AI in the operation panel.
    pub(crate) fn resolve_with_ai_button(&self, has_conflicts: bool, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !has_conflicts || !self.store.preferences.ai_enabled {
            return None;
        }
        let t = self.theme;
        let d = &t.definition;
        let is_enabled = self.repo.busy.is_none() && self.repo.ai_conflicts.round().is_none();
        Some(
            self.small_button("resolve-with-ai", "Resolve with AI")
                .h(px(metrics::control::REGULAR))
                .flex_row_reverse()
                .child(icon(Icon::Sparkles, 13., t.col(d.text)))
                .when(!is_enabled, |b| b.opacity(0.45))
                .when(is_enabled, |b| b.cursor_pointer().on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| this.start_ai_conflicts(Some(event.position()), cx)))),
        )
    }

    pub(crate) fn ai_conflicts_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let operation = self.repo.ai_conflicts.key.as_ref()?.0.name();
        let content = match &self.repo.ai_conflicts.state {
            State::Idle => return None,
            State::Resolving(round) => self.resolving_content(round, operation, cx),
            State::Resolved(results) => self.results_content(results, operation, cx),
            State::Failed(error) => self.failure_content(error, operation, cx),
        };
        let t = self.theme;
        let d = &t.definition;
        let card = content
            .w(px(WIDTH.min(self.window_width - 40.)))
            .h(px(HEIGHT.min(self.window_height - 40.)))
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(22.))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let scrim = div().id("ai-conflicts-scrim").absolute().inset_0().occlude().flex().justify_center().items_center().bg(t.col(d.scrim)).child(card);
        // A question over the sheet has the keyboard.
        let scrim = scrim.when(self.repo.sheet.is_none(), |s| {
            s.key_context("Sheet")
                .track_focus(&self.sheet_focus)
                .on_action(cx.listener(|this, _: &crate::commands::ConfirmFront, _, cx| this.apply_ai_conflicts(cx)))
        });
        Some(scrim.into_any_element())
    }

    fn text2(&self, size: f32, text: impl Into<SharedString>) -> Div {
        let t = self.theme;
        sans(div(), &t, size, 400).text_color(t.col(t.definition.text2)).child(text.into())
    }

    /// A quiet button of the regular height.
    pub(crate) fn quiet_button(&self, id: &'static str, label: &str) -> Stateful<Div> {
        self.small_button(id, label).h(px(metrics::control::REGULAR)).text_size(px(text_style::BODY * self.theme.definition.fonts.text_scale))
    }

    fn sheet_header(&self, title: String, has_settings: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let chip = mono(div(), &t, 11., 400).px(px(8.)).py(px(2.)).flex_shrink_0().rounded_full().bg(t.col(d.field)).text_color(t.col(d.text2));
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.))
            .child(sans(div().flex_1().min_w_0().truncate(), &t, 17., 600).text_color(t.col(d.text)).child(title))
            .child(chip.child(self.repo.ai_conflicts.model.clone()))
            .children(has_settings.then(|| {
                div()
                    .id("ai-settings")
                    .size(px(metrics::control::REGULAR))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .button_wash(t.col(t.definition.hover))
                    .tooltip(crate::tooltip::tooltip(&t, "AI Settings"))
                    .on_click(cx.listener(|this, _, _, cx| this.open_settings(Some(crate::settings::Pane::Ai), cx)))
                    .child(icon(Icon::Settings, 15., t.col(d.text2)))
            }))
    }

    // MARK: Loading

    fn resolving_content(&self, round: &Round, operation: &str, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let Progress { is_analyzing, done, total } = round.progress();
        let names: Vec<&str> = round.files.iter().map(|p| p.rsplit('/').next().unwrap_or(p)).collect();
        let lines: Vec<String> = if is_analyzing {
            let mut lines: Vec<String> = ["Cross-referencing related files", "Considering both sides of each conflict"].map(String::from).to_vec();
            lines.extend(names.iter().take(6).map(|n| format!("Analyzing {n}")));
            if names.len() > 6 {
                lines.push(format!("…and {} more", count(names.len() - 6)));
            }
            lines
        } else {
            let mut lines: Vec<String> =
                ["Reviewing the changes from each side", "Reading recent commit history", "Looking for related context"].map(String::from).to_vec();
            lines.extend(names.iter().take(4).map(|n| format!("Reading {n}")));
            lines
        };
        let line = lines[(round.started.elapsed().as_secs() / LINE_INTERVAL.as_secs()) as usize % lines.len()].clone();
        let badge = div()
            .size(px(24.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(hsla(t.c(d.palette.accent.at_alpha(0.14, 0.22))))
            .child(icon(Icon::Sparkles, 13., t.col(d.palette.accent)));
        let phase = if is_analyzing { "Analyzing conflicts…" } else { "Gathering context…" };
        let status = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(badge)
            .child(sans(div().flex_1(), &t, text_style::HEADLINE, 700).text_color(t.col(d.text)).child(phase))
            .children((total > 0).then(|| self.text2(text_style::CALLOUT, format!("{} of {} {}", count(done), count(total), if total == 1 { "file" } else { "files" }))));
        let stop = div()
            .relative()
            .child(self.sheet_button("stop-ai-conflicts", "Stop".into(), false, cx.listener(|this, _, _, cx| this.leave_ai_conflicts(cx))));
        let abort = self.quiet_button("abort-ai-conflicts", &format!("Abort {operation}")).on_click(cx.listener(|this, _, _, cx| this.abort_from_ai_conflicts(cx)));
        div()
            .child(self.sheet_header(format!("Resolving conflicts for {}", operation.to_lowercase()), false, cx))
            .child(status)
            .child(div().h(px(1.)).flex_shrink_0().bg(t.col(d.line)))
            .child(self.text2(text_style::CALLOUT, line).flex_1())
            .child(div().flex().justify_end().gap(px(8.)).child(stop).child(abort))
    }

    // MARK: Results

    fn results_content(&self, results: &Results, operation: &str, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let (conflicted, failed) = self.conflicted_rows(results);
        let mut tabs = div().h(px(metrics::control::REGULAR)).p(px(2.)).flex().flex_shrink_0().rounded_full().bg(t.col(d.field));
        for (label, shows_changes) in [("Summary", false), ("Changes", true)] {
            let is_chosen = self.repo.ai_conflicts.shows_changes == shows_changes;
            tabs = tabs.child(
                sans(div(), &t, text_style::BODY, 600)
                    .id(label)
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .cursor_pointer().dims()
                    .text_color(t.col(if is_chosen { d.text } else { d.text2 }))
                    .when(is_chosen, |s| s.bg(t.col(d.segment_selection)).shadow(card_shadow(&t)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.repo.ai_conflicts.shows_changes = shows_changes;
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        let body = if self.repo.ai_conflicts.shows_changes {
            self.resolution_changes(results, cx)
        } else {
            let conflicted_title = format!("{} Conflicted {}", count(conflicted.len()), if conflicted.len() == 1 { "file" } else { "files" });
            let rows = conflicted.iter().map(|p| self.resolution_row(results, p, None, cx)).collect();
            let mut column = div().py(px(4.)).flex().flex_col().gap(px(12.)).child(self.resolution_summary(results, operation, cx));
            column = column.child(self.resolution_section(Icon::Document, conflicted_title, rows));
            let skipped = &results.outcome.skipped;
            if !skipped.is_empty() {
                let rows = skipped.iter().map(|(p, reason)| self.resolution_row(results, p, Some(reason.clone()), cx)).collect();
                column = column.child(self.resolution_section(Icon::StatusWarning, format!("{} Skipped by the model", count(skipped.len())), rows));
            }
            if !failed.is_empty() {
                let rows = failed.iter().map(|p| self.resolution_row(results, p, results.problem(p), cx)).collect();
                column = column.child(self.resolution_section(Icon::Failed, format!("{} Couldn't be resolved", count(failed.len())), rows));
            }
            div().id("resolution-summary").flex_1().min_h_0().overflow_y_scroll().child(column).into_any_element()
        };
        let left = self.files_left(results);
        let is_continuing = self.repo.busy.is_some();
        let can_continue = left.is_empty() && results.retry.is_none() && !is_continuing;
        let help = match (left.contains(&true), left.contains(&false)) {
            (true, false) => Some("The model skipped some files. You'll need to resolve those yourself."),
            (false, true) => Some("Some files couldn't be resolved. Try again, or resolve them yourself."),
            (true, true) => Some("The model skipped some files and couldn't resolve others. Resolve them yourself, or try again."),
            _ => None,
        };
        let title = if operation == "Merge" { "Commit Merge".to_string() } else { format!("Continue {operation}") };
        let proceed = div()
            .id("ai-conflicts-continue")
            .when(!can_continue, |b| b.opacity(0.45))
            .when_some(help, |b, help| b.tooltip(crate::tooltip::tooltip(&t, help)))
            .child(self.sheet_button("continue-ai-conflicts", title, true, cx.listener(|this, _, _, cx| this.apply_ai_conflicts(cx))));
        div()
            .child(self.sheet_header(format!("Resolve conflicts before {operation}"), true, cx))
            .child(div().flex().flex_shrink_0().child(tabs))
            .child(body)
            .children((!failed.is_empty()).then(|| self.failed_bar(results, failed.len(), cx)))
            .children(self.repo.ai_conflicts.apply_error.clone().map(|e| sans(div().flex_shrink_0(), &t, text_style::SUBHEADLINE, 400).text_color(t.col(d.delete)).child(e)))
            .child(self.ai_conflicts_footer(operation, cx).child(proceed))
    }

    /// The preference, Switch to Manual, and Abort, at the sheet's foot.
    fn ai_conflicts_footer(&self, operation: &str, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let is_on = self.store.preferences.always_uses_ai_for_conflicts;
        let toggle = sans(div(), &t, text_style::CALLOUT, 400)
            .id("always-use-ai")
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer().dims()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.change_preferences(|p| p.always_uses_ai_for_conflicts = !is_on, cx);
                cx.notify();
            }))
            .child(checkbox(&t, if is_on { Check::On } else { Check::Off }, true))
            .child("Always use AI when conflicts are detected");
        let is_busy = self.repo.busy.is_some();
        let manual = self.sheet_button("switch-to-manual", "Switch to Manual".into(), false, cx.listener(|this, _, _, cx| this.leave_ai_conflicts(cx)));
        let abort = self.quiet_button("abort-ai-conflicts", &format!("Abort {operation}")).on_click(cx.listener(|this, _, _, cx| this.abort_from_ai_conflicts(cx)));
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.))
            .child(toggle)
            .child(div().when(is_busy, |b| b.opacity(0.45)).child(manual))
            .child(abort.when(is_busy, |b| b.opacity(0.45)))
    }

    fn failed_bar(&self, results: &Results, failed: usize, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let message = if failed == 1 { "1 file couldn't be resolved.".to_string() } else { format!("{} files couldn't be resolved.", count(failed)) };
        let bar = div()
            .flex_shrink_0()
            .pl(px(12.))
            .pr(px(8.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(d.radii.card))
            .bg(hsla(t.c(d.modified.at_alpha(0.14, 0.22))))
            .child(icon(Icon::Failed, 14., t.col(d.delete)))
            .child(sans(div().flex_1(), &t, text_style::CALLOUT, 400).text_color(t.col(d.text)).child(message));
        match &results.retry {
            Some(round) => {
                let Progress { done, total, .. } = round.progress();
                let files = round.files.len();
                let mut text = format!("Retrying {} {}…", count(files), if files == 1 { "file" } else { "files" });
                if total > 0 {
                    text.push_str(&format!(" {} of {}", count(done), count(total)));
                }
                bar.child(self.spinner(14.)).child(self.text2(text_style::CALLOUT, text)).child(self.small_button("stop-retrying", "Stop").on_click(cx.listener(|this, _, _, cx| {
                    this.stop_ai_conflicts();
                    cx.notify();
                })))
            }
            None => bar.child(self.small_button("retry-failed", "Try Again").on_click(cx.listener(|this, _, _, cx| this.retry_ai_conflicts(cx)))),
        }
    }

    fn resolution_section(&self, glyph: Icon, title: String, rows: Vec<AnyElement>) -> Div {
        let t = self.theme;
        let color = t.col(t.definition.text);
        let heading = sans(div(), &t, text_style::HEADLINE, 700).text_color(color).flex().items_center().gap(px(6.)).child(icon(glyph, 14., color)).child(title);
        div().flex().flex_col().gap(px(4.)).child(heading).children(rows)
    }

    /// The names the sheet gives a file's two sides: what picking each does.
    fn side_titles(&self, deleted: Option<Side>) -> (String, String) {
        let names = self.side_names();
        let named = |lead: &str, link: &str, name: &Option<String>| name.as_ref().map_or(lead.to_string(), |n| format!("{lead} {link} {n}"));
        match deleted {
            Some(Side::Ours) => (named("Delete file", "on", &names.ours), named("Keep file", "from", &names.theirs)),
            Some(Side::Theirs) => (named("Keep file", "from", &names.ours), named("Delete file", "on", &names.theirs)),
            None => (names.version_title(Side::Ours), names.version_title(Side::Theirs)),
        }
    }

    /// A file, what becomes of it and why, and the menus that change that.
    /// `problem` is why the model has nothing for it.
    fn resolution_row(&self, results: &Results, path: &str, problem: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let file = self.repo.snapshot.as_ref().ok().and_then(|s| s.status.files.iter().find(|f| f.path == path));
        let is_open = file.is_some_and(|f| matches!(self.file_conflict(f), Some(FileConflict::Markers(_) | FileConflict::Manual { .. })));
        let deleted = file.and_then(deleted_side);
        let choice = self.repo.ai_conflicts.choices.get(path).copied();
        let offers_model = problem.is_none();
        let names = self.side_names();
        let branch = |side: Side| match side {
            Side::Ours => names.ours.clone().unwrap_or_else(|| results.context.ours.clone()),
            Side::Theirs => names.theirs.clone().unwrap_or_else(|| results.context.theirs.clone()),
        };
        let (label, explanation) = match (choice, deleted) {
            _ if !is_open => (String::new(), Some("No conflicts remaining".to_string())),
            (None, _) => {
                let reasoning = results.outcome.resolutions.iter().find(|r| r.path == path).map(|r| r.reasoning.clone());
                (if offers_model { "The Model" } else { "Choose a resolution" }.into(), problem.or(reasoning).filter(|r| !r.is_empty()))
            }
            (Some(side), Some(deleted)) if side == deleted => ("Delete file".into(), Some(format!("Deleting file (deleted on {})", branch(side)))),
            (Some(_), Some(_)) => ("Keep file".into(), Some("Keeping modified file".into())),
            (Some(side), None) => (names.name(side), Some(format!("Using changes from {}", branch(side)))),
        };
        let row = div()
            .id(SharedString::from(format!("resolution-{path}")))
            .py(px(4.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .tooltip(crate::tooltip::tooltip(&t, path.to_string()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(sans(div().truncate(), &t, text_style::BODY, 400).text_color(t.col(d.text)).child(path.to_string()))
                    .children(explanation.map(|e| self.text2(text_style::SUBHEADLINE, e).line_clamp(2))),
            );
        if !is_open {
            let check = div().w(px(metrics::control::REGULAR)).flex().justify_center().child(icon(Icon::StatusClean, 15., t.col(d.add)));
            return row.child(check).into_any_element();
        }
        let (ours, theirs) = self.side_titles(deleted);
        let option = |title: &str, side: Option<Side>| MenuEntry::choice(title, "", choice == side, MenuAction::ChooseResolution { path: path.into(), side });
        let mut options = vec![option(&ours, Some(Side::Ours)), option(&theirs, Some(Side::Theirs))];
        if offers_model {
            options.insert(0, option("Use the model's suggestion", None));
        }
        let full = self.repo.path.join(path.replace('/', "\\"));
        let mut file_options = vec![
            MenuEntry::item("Open with Default App", MenuAction::OpenFile(full.clone())),
            MenuEntry::item("Show in Explorer", MenuAction::ShowInExplorer(full.clone())),
        ];
        if let Some(editor) = self.editor() {
            file_options.insert(0, MenuEntry::item(format!("Open in {}", editor.name), MenuAction::OpenInEditor(full)));
        }
        let opens = |entries: Vec<MenuEntry>| {
            cx.listener(move |this: &mut Self, event: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.open_menu(gpui::point(event.position.x - px(40.), event.position.y + px(16.)), entries.clone(), cx);
            })
        };
        let pick = self.small_button("pick-resolution", &label).child(icon(Icon::ChevronDown, 9., t.col(d.text2))).on_mouse_down(MouseButton::Left, opens(options));
        let more = div()
            .id("file-options")
            .size(px(metrics::control::REGULAR))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .button_wash(t.col(t.definition.hover))
            .on_mouse_down(MouseButton::Left, opens(file_options))
            .child(icon(Icon::More, 15., t.col(d.text2)));
        row.child(pick).child(more).into_any_element()
    }

    /// What the model says it did, and what it went by.
    fn resolution_summary(&self, results: &Results, operation: &str, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let (ours, theirs) = (&results.context.ours, &results.context.theirs);
        let phrase = match operation {
            "Merge" => format!("Merging {theirs} into {ours}"),
            "Rebase" => format!("Rebasing {theirs} onto {ours}"),
            "Revert" => format!("Reverting on {ours}"),
            _ => format!("Cherry-picking from {theirs} into {ours}"),
        };
        let heading = sans(div(), &t, text_style::HEADLINE, 700).text_color(t.col(d.text)).child("Resolution summary");
        let mut card = div()
            .w_full()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(d.radii.card))
            .bg(t.col(d.field))
            .child(div().flex().items_center().gap(px(6.)).child(icon(Icon::Sparkles, 14., t.col(d.palette.accent))).child(heading))
            .child(self.text2(text_style::CALLOUT, phrase));
        for (ix, summary) in results.outcome.summaries.iter().enumerate() {
            // Named only when other requests covered other files.
            let covers_all = results.outcome.resolutions.iter().all(|r| summary.paths.contains(&r.path));
            let names: Vec<&str> = summary.paths.iter().map(|p| p.rsplit('/').next().unwrap_or(p)).collect();
            let files = (!covers_all).then(|| {
                div().flex().gap(px(6.)).child(div().pt(px(1.)).child(icon(Icon::Document, 13., t.col(d.text2)))).child(self.text2(text_style::CALLOUT, names.join(", ")).flex_1().min_w_0())
            });
            card = card.child(
                div().id(("summary", ix)).when(!covers_all, |s| s.pt(px(4.))).flex().flex_col().gap(px(4.)).children(files).child(crate::markdown::document(&t, &summary.markdown)),
            );
        }
        let references = &results.outcome.references;
        if references.is_empty() {
            return card;
        }
        let label = sans(div(), &t, text_style::SUBHEADLINE, 600).text_color(t.col(d.text2)).child("Context");
        let mut list = div().pt(px(4.)).flex().flex_col().gap(px(4.)).child(label);
        for (ix, reference) in references.iter().enumerate() {
            let (glyph, title, url) = match reference {
                Reference::PullRequest(p) => (Icon::PullRequest, &p.title, self.pull_request_url(p.number)),
                Reference::Commit(c) => (Icon::DetachedHead, &c.summary, self.commit_url(&c.sha).filter(|_| c.is_on_remote)),
            };
            let title = sans(div().min_w_0().truncate(), &t, text_style::CALLOUT, 400).id(("reference", ix)).child(title.clone());
            let title = match url {
                Some(url) => title.text_color(t.col(d.palette.accent)).cursor_pointer().dims().on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                None => title.text_color(t.col(d.text)),
            };
            let row = div().flex().items_center().gap(px(8.)).child(div().w(px(16.)).flex_shrink_0().flex().justify_center().child(icon(glyph, 13., t.col(d.text2)))).child(title);
            list = list.child(match reference {
                Reference::PullRequest(p) => row.child(self.text2(text_style::CALLOUT, format!("#{}", p.number)).flex_shrink_0()),
                Reference::Commit(c) => row
                    .child(mono(div().flex_shrink_0(), &t, 11., 400).text_color(t.col(d.text2)).child(c.short_sha.clone()))
                    .children((!c.is_on_remote).then(|| self.text2(text_style::SUBHEADLINE, "Not on remote").flex_shrink_0())),
            });
        }
        card.child(list)
    }

    /// The Changes tab: the files, and what each would become.
    fn resolution_changes(&self, results: &Results, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let names = self.side_names();
        let mut list = div().id("resolution-files").w(px(LIST_WIDTH)).h_full().flex_shrink_0().p(px(6.)).flex().flex_col().overflow_y_scroll().rounded_l(px(d.radii.card)).bg(t.col(d.sidebar));
        for (ix, path) in self.resolution_paths(results).into_iter().enumerate() {
            let choice = self.repo.ai_conflicts.choices.get(&path).map_or("The model's suggestion".to_string(), |side| names.name(*side));
            let is_selected = self.repo.ai_conflicts.selected.as_ref() == Some(&path);
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            list = list.child(
                div()
                    .id(ix)
                    .px(px(10.))
                    .py(px(4.))
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .gap(px(1.))
                    .rounded(px(d.radii.row))
                    .cursor_pointer()
                    .when(is_selected, |r| r.bg(t.col(d.selection)))
                    .when(!is_selected, |r| r.row_wash(t.col(t.definition.hover)))
                    .tooltip(crate::tooltip::tooltip(&t, path.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.repo.ai_conflicts.selected = Some(path.clone());
                        cx.notify();
                    }))
                    .child(sans(div().truncate(), &t, text_style::BODY, 400).text_color(t.col(d.text)).child(name))
                    .child(self.text2(text_style::SUBHEADLINE, choice).truncate()),
            );
        }
        let pane = div().flex_1().min_w_0().h_full().flex().flex_col();
        let pane = match (&self.repo.ai_conflicts.selected, &self.repo.ai_conflicts.diff.value) {
            (Some(path), Some(value)) => {
                let lines = |kind| value.as_ref().map_or(0, |diff| diff.lines.iter().filter(|l| l.kind == kind).count() as u32);
                let counts = self.count_pills(lines(DiffLineKind::Add), lines(DiffLineKind::Delete)).into_any_element();
                let header = self.diff_header(DiffPlace::Resolution, (path, None, AppFileStatusKind::Conflicted), counts, None, cx);
                pane.child(header).child(self.diff_body(DiffPlace::Resolution, None, cx))
            }
            (selected, _) => {
                let note = if selected.is_some() { "No suggested changes for this file" } else { "Select a file to see its resolution" };
                pane.items_center().justify_center().child(self.text2(text_style::BODY, note))
            }
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .overflow_hidden()
            .rounded(px(d.radii.card))
            .border_1()
            .border_color(t.col(d.line))
            .child(list)
            .child(div().w(px(1.)).h_full().flex_shrink_0().bg(t.col(d.line)))
            .child(pane)
            .into_any_element()
    }

    // MARK: Failure

    fn failure_content(&self, error: &AiError, operation: &str, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let red = t.col(t.definition.delete);
        let message = div()
            .flex()
            .gap(px(6.))
            .child(div().pt(px(2.)).flex_shrink_0().child(icon(Icon::Failed, 14., red)))
            .child(sans(div().flex_1().min_w_0(), &t, text_style::BODY, 400).text_color(red).child(error.message.clone()));
        let again = self.quiet_button("retry-ai-conflicts", "Try Again").on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| this.start_ai_conflicts(Some(event.position()), cx)));
        let settings = error.is_fixed_in_settings().then(|| {
            self.quiet_button("open-ai-settings", "Open AI Settings…").on_click(cx.listener(|this, _, _, cx| this.open_settings(Some(crate::settings::Pane::Ai), cx)))
        });
        div()
            .child(self.sheet_header(format!("Resolve conflicts before {operation}"), true, cx))
            .child(message)
            .child(div().flex().gap(px(8.)).child(again).children(settings))
            .child(div().flex_1())
            .child(self.ai_conflicts_footer(operation, cx))
    }
}
