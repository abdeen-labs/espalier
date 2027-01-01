// What the window keeps for one repository, and which one a result belongs
// to. The window shows one repository; the others with an operation running
// or a commit message typed are parked, whole. An operation that ends goes
// back to the repository it ran in, open or parked, so what it does next
// (reading it again, pushing the commit) is done there.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use espalier_git::{Changeset, GitRuntime};
use gpui::Context;

use crate::branches::Notice;
use crate::changes::ChangesState;
use crate::repo::RepoSnapshot;
use crate::store::same_path;
use crate::views::{MainWindow, Place};

/// Puts what a read brought into the repository it was for.
type Apply = Box<dyn FnOnce(&mut MainWindow, &mut Context<MainWindow>) + Send>;
/// Reads something with git, off the main thread.
type Read = Box<dyn FnOnce(&GitRuntime, &Path) -> Apply + Send>;

pub(crate) struct RepositoryModel {
    pub(crate) path: PathBuf,
    pub(crate) snapshot: Result<Rc<RepoSnapshot>, String>,
    pub(crate) place: Place,
    pub(crate) changes: ChangesState,
    pub(crate) all_work: crate::all_work::AllWorkState,
    /// The sheet that comes back when the one in front closes.
    pub(crate) sheet_behind: Option<crate::branches::Sheet>,
    /// Shown one by one once no other is.
    pub(crate) waiting_sheets: Vec<crate::branches::Sheet>,
    /// The hook git runs for the commit.
    pub(crate) hook: crate::hooks::HookLine,
    pub(crate) refresh: crate::refreshing::RefreshState,
    pub(crate) upkeep: Option<crate::refreshing::Upkeep>,
    pub(crate) selected_commit: Option<usize>,
    /// The selected commits' SHAs while there are several, and where a
    /// range of them starts.
    pub(crate) chosen_commits: Vec<String>,
    pub(crate) commit_anchor: Option<String>,
    /// The commits whose changes the files and diff are, for a range.
    pub(crate) loaded_range: Option<(String, String)>,
    /// Commit Reachability is open, on its Reachable tab or the other.
    pub(crate) reachability: Option<bool>,
    pub(crate) reorder: Option<crate::rewriting::KeyboardReorder>,
    /// The selected commit's files, and the selected file's diff.
    pub(crate) changeset: Option<Result<Rc<Changeset>, String>>,
    pub(crate) selected_file: Option<usize>,
    pub(crate) diff: crate::diff_view::DiffPane,
    /// The branch or sync operation running, as the toolbar names it.
    pub(crate) busy: Option<String>,
    /// What the last operation needs to tell.
    pub(crate) notice: Option<crate::branches::Notice>,
    pub(crate) undo: crate::undo::UndoState,
    pub(crate) syncing: crate::syncing::Syncing,
    /// Whether Stop shows beside the sync button.
    pub(crate) offers_stop: bool,
    /// History shows the uncommitted changes, not a commit.
    pub(crate) is_working_copy_selected: bool,
    /// Why the open repository can't be shown.
    pub(crate) unavailable: Option<crate::messages::Unavailable>,
    /// A commit to select once the repository is read again.
    pub(crate) select_next: Option<String>,
    /// The New Branch sheet to open: its name, and the commits to copy.
    pub(crate) branch_for_picks: Option<(String, Vec<String>)>,
    pub(crate) whitespace_hint: Option<gpui::Point<gpui::Pixels>>,
    pub(crate) conflicts: crate::conflicts::ConflictState,
    pub(crate) stash: crate::stashes::StashView,
    pub(crate) branch: crate::branch_place::BranchState,
    pub(crate) protection: crate::protection::ProtectionState,
    pub(crate) pull: crate::pull_requests::PullRequestView,
    pub(crate) ai_conflicts: crate::ai_conflicts::AiConflicts,
    pub(crate) assisted: crate::assisted::Assisted,
    /// The push running is for a new pull request.
    pub(crate) creates_pull_request: bool,
    /// The repository has to be read again, then this commit shown, by its
    /// SHA and what it's called.
    pub(crate) next_reveal: Option<(String, String)>,
    /// What the next draw starts to read.
    reads: Vec<Read>,
    /// What waits for the repository to be read the first time.
    pub(crate) when_loaded: Vec<Box<dyn FnOnce(&mut MainWindow, &mut Context<MainWindow>)>>,
    /// Where the current branch was before a rewrite that's running.
    pub(crate) rewrite: Option<crate::worktrees::RewriteStart>,
    /// The worktree to show, and the branch to check out, once the running
    /// operation is done.
    pub(crate) next_worktree: Option<std::path::PathBuf>,
    pub(crate) next_checkout: Option<String>,
    /// Runs once the changes in its way are stashed.
    pub(crate) next_retry: Option<crate::failures::Retry>,
    /// Runs once the sign-in it needs is done.
    pub(crate) retry_after_sign_in: Option<crate::failures::Retry>,
    /// How many commits History loads.
    pub(crate) history_limit: usize,
    /// The selected commit's description shows whole.
    pub(crate) body_expanded: bool,
    pub(crate) search: crate::searching::SearchState,
    pub(crate) simple: crate::simple::SimpleState,
    pub(crate) sheet: Option<crate::branches::Sheet>,
    /// A commit message to put in the composer at the next draw.
    pub(crate) pending_message: Option<String>,
}

impl RepositoryModel {
    pub fn new(path: PathBuf, changes: ChangesState) -> Self {
        Self {
            path,
            snapshot: Err(String::new()),
            place: Place::History,
            changes,
            all_work: Default::default(),
            refresh: Default::default(),
            upkeep: None,
            selected_commit: None,
            chosen_commits: Vec::new(),
            commit_anchor: None,
            loaded_range: None,
            reachability: None,
            reorder: None,
            changeset: None,
            selected_file: None,
            diff: Default::default(),
            busy: None,
            notice: None,
            undo: Default::default(),
            syncing: Default::default(),
            offers_stop: false,
            is_working_copy_selected: false,
            unavailable: None,
            select_next: None,
            branch_for_picks: None,
            whitespace_hint: None,
            sheet: None,
            conflicts: Default::default(),
            stash: Default::default(),
            branch: Default::default(),
            protection: Default::default(),
            pull: Default::default(),
            ai_conflicts: Default::default(),
            assisted: Default::default(),
            creates_pull_request: false,
            next_reveal: None,
            reads: Vec::new(),
            when_loaded: Vec::new(),
            rewrite: None,
            next_worktree: None,
            next_checkout: None,
            next_retry: None,
            retry_after_sign_in: None,
            history_limit: crate::repo::HISTORY_PAGE,
            body_expanded: false,
            search: Default::default(),
            simple: Default::default(),
            sheet_behind: None,
            waiting_sheets: Vec::new(),
            hook: Default::default(),
            pending_message: None,
        }
    }

    /// Whether leaving it would lose something: a running operation, what's
    /// typed in the composer, or what an operation left to tell or ask.
    fn is_kept(&self, cx: &gpui::App) -> bool {
        self.busy.is_some() || self.changes.has_draft(cx) || self.notice.as_ref().is_some_and(Notice::is_error) || self.sheet.is_some() || !self.waiting_sheets.is_empty()
    }
}

/// The repositories that aren't open, and whether one of them has the
/// window for a moment.
#[derive(Default)]
pub(crate) struct Parked {
    models: Vec<RepositoryModel>,
    pub is_elsewhere: bool,
}

impl MainWindow {
    /// Reads something of the open repository off the main thread, then
    /// hands it to `apply` there. `apply` checks that it's still wanted.
    pub(crate) fn read<T: Send + 'static>(
        &mut self,
        job: impl FnOnce(&GitRuntime, &Path) -> T + Send + 'static,
        apply: impl FnOnce(&mut Self, T, &mut Context<Self>) + Send + 'static,
    ) {
        self.repo.reads.push(Box::new(move |runtime, path| {
            let value = job(runtime, path);
            Box::new(move |this, cx| apply(this, value, cx))
        }));
    }

    pub(crate) fn follow_reads(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else { return };
        for read in std::mem::take(&mut self.repo.reads) {
            let (runtime, path) = (runtime.clone(), self.repo.path.clone());
            let task = cx.background_executor().spawn({
                let path = path.clone();
                async move { read(&runtime, &path) }
            });
            cx.spawn(async move |this, cx| {
                let apply = task.await;
                this.update(cx, |this, cx| {
                    this.in_repository(&path, cx, |this, cx| apply(this, cx));
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Opens `path`'s model in place of the open one, which is parked.
    /// False when it's a new one.
    pub(crate) fn take_model(&mut self, path: PathBuf, cx: &mut Context<Self>) -> bool {
        let found = self.parked.models.iter().position(|m| same_path(&m.path, &path));
        let is_parked = found.is_some();
        let mut model = match found {
            Some(ix) => self.parked.models.remove(ix),
            None => RepositoryModel::new(path, ChangesState::new(&self.theme, cx)),
        };
        if is_parked {
            model.changes.restyle(&self.theme, cx);
        }
        let mut left = std::mem::replace(&mut self.repo, model);
        // A sheet or an alert the user moved on from is over.
        left.sheet = None;
        left.sheet_behind = None;
        left.notice = None;
        self.park(left, cx);
        is_parked
    }

    fn park(&mut self, mut model: RepositoryModel, cx: &mut Context<Self>) {
        if model.path.as_os_str().is_empty() || !model.is_kept(cx) {
            return;
        }
        // Only the open repository is watched and fetched.
        model.upkeep = None;
        self.parked.models.push(model);
    }

    /// Forgets a repository taken off the list, unless something runs in it.
    pub(crate) fn forget_model(&mut self, path: &Path) {
        self.parked.models.retain(|m| m.busy.is_some() || !same_path(&m.path, path));
    }

    /// The parked repositories an operation runs in, and those with a
    /// commit message typed.
    pub(crate) fn parked_busy(&self) -> bool {
        self.parked.models.iter().any(|m| m.busy.is_some())
    }

    pub(crate) fn parked_stops(&self) -> Vec<espalier_git::Stop> {
        self.parked.models.iter().filter_map(|m| m.syncing.stop.clone()).collect()
    }

    pub(crate) fn parked_drafts(&self, cx: &gpui::App) -> Vec<PathBuf> {
        self.parked.models.iter().filter(|m| m.changes.has_message(cx)).map(|m| m.path.clone()).collect()
    }

    /// Does `then` with the repository at `path` in the window, whichever is
    /// open. Nothing is done for one that's neither open nor parked.
    pub(crate) fn in_repository<R>(&mut self, path: &Path, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Context<Self>) -> R) -> Option<R> {
        if same_path(&self.repo.path, path) {
            return Some(then(self, cx));
        }
        let ix = self.parked.models.iter().position(|m| same_path(&m.path, path))?;
        let model = self.parked.models.remove(ix);
        let open = std::mem::replace(&mut self.repo, model);
        let was_elsewhere = std::mem::replace(&mut self.parked.is_elsewhere, true);
        let result = then(self, cx);
        self.parked.is_elsewhere = was_elsewhere;
        let left = std::mem::replace(&mut self.repo, open);
        // Its alert shows when it's open again; this one says there's one.
        if left.notice.as_ref().is_some_and(Notice::is_error) && self.repo.notice.is_none() {
            self.repo.notice = Some(Notice::note(format!("Something went wrong in {}", self.store.display_name(&left.path))));
        }
        self.park(left, cx);
        Some(result)
    }
}
