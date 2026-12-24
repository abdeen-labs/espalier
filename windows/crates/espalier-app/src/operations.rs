// Whose turn it is in a repository. Everything that writes to one (its
// worktrees included: they share branches and stashes) holds its lock while
// it does, a commit and the background fetch too, and waits for what's
// running to finish first.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_lock::MutexGuardArc;
use espalier_git::{ExecOptions, GitError, GitRuntime};
use gpui::{Context, Task};

use crate::views::MainWindow;

#[derive(Clone, Default)]
pub(crate) struct Locks(Arc<Mutex<HashMap<String, Arc<async_lock::Mutex<()>>>>>);

impl Locks {
    /// Waits for the repository at `path`, then holds it until the guard is
    /// dropped.
    pub async fn take(&self, path: &Path) -> MutexGuardArc<()> {
        self.lock_of(path).lock_arc().await
    }

    #[cfg(test)]
    pub fn try_take(&self, path: &Path) -> Option<MutexGuardArc<()>> {
        self.lock_of(path).try_lock_arc()
    }

    fn lock_of(&self, path: &Path) -> Arc<async_lock::Mutex<()>> {
        let mut locks = self.0.lock().unwrap_or_else(|e| e.into_inner());
        locks.entry(key(path)).or_default().clone()
    }
}

/// The folder a repository's worktrees share, in one spelling.
fn key(path: &Path) -> String {
    let dot_git = path.join(".git");
    let git_dir = std::fs::read_to_string(&dot_git).ok().and_then(|text| text.strip_prefix("gitdir:").map(|dir| path.join(dir.trim()))).unwrap_or(dot_git);
    let shared = crate::refreshing::common_dir(&git_dir);
    let shared = std::fs::canonicalize(&shared).unwrap_or(shared);
    shared.to_string_lossy().to_lowercase()
}

impl MainWindow {
    /// Runs `job` off the main thread once it has the repository at `path`
    /// to itself.
    pub(crate) fn locked<T: Send + 'static>(&self, path: PathBuf, cx: &Context<Self>, job: impl FnOnce() -> T + Send + 'static) -> Task<T> {
        let locks = self.locks.clone();
        cx.background_executor().spawn(async move {
            let _held = locks.take(&path).await;
            job()
        })
    }

    /// Runs `job` with git in the open repository, showing `label`
    /// meanwhile, then hands its result to `done` there and reads the
    /// repository again.
    pub(crate) fn run<T: Send + 'static>(
        &mut self,
        label: String,
        cx: &mut Context<Self>,
        job: impl FnOnce(&GitRuntime, &Path, &ExecOptions) -> Result<T, GitError> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, GitError>) + 'static,
    ) {
        let Some(runtime) = self.runtime.clone() else { return };
        if self.repo.busy.is_some() {
            return;
        }
        let path = self.repo.path.clone();
        self.repo.busy = Some(label);
        self.repo.notice = None;
        self.take_hook_abort();
        cx.notify();
        let task = self.locked(path.clone(), cx, {
            let path = path.clone();
            move || job(&runtime, &path, &ExecOptions::default())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.in_repository(&path, cx, |this, cx| {
                    let label = this.repo.busy.take();
                    done(this, result);
                    if this.take_hook_abort() {
                        this.repo.notice.take_if(|n| n.is_error());
                    }
                    this.settle(label, cx, |_, _| {});
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// After an operation: reads the repository again, still busy as
    /// `label` unless another has started, then goes on with what waited
    /// for it, and `then`.
    pub(crate) fn settle(&mut self, label: Option<String>, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static) {
        // The operation may have left for another worktree.
        if let Some(path) = self.repo.next_worktree.take() {
            self.switch_worktree(path, cx);
            return then(self, cx);
        }
        let holds = self.repo.busy.is_none();
        if holds {
            self.repo.busy = label;
        }
        self.reload_then(cx, move |this, cx| {
            if holds {
                this.repo.busy = None;
            }
            this.finish_rewrite();
            this.settle_stash_restore(cx);
            if let Some(reference) = this.repo.next_checkout.take() {
                this.request_switch(&reference, cx);
            }
            if let Some(retry) = this.repo.next_retry.take() {
                retry(this, cx);
            }
            if std::mem::take(&mut this.repo.ai_conflicts.continues) {
                this.continue_operation(cx);
            }
            if std::mem::take(&mut this.repo.creates_pull_request) {
                this.open_new_pull_request(cx);
            }
            then(this, cx);
        });
    }
}
