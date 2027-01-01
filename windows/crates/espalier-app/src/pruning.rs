// Tidying away merged branches that are gone from GitHub, once a day, and
// bringing one back (BranchPruner.swift, BranchesSectionHeader).

use std::path::PathBuf;
use std::time::Duration;

use espalier_git::{branches_to_prune, prune_branch, restore_branch, ExecOptions, PrunedBranch};
use gpui::{Context, Task};

use crate::formatting::now;
use crate::menu::{MenuAction, MenuEntry};
use crate::store::same_path;
use crate::views::MainWindow;

const LOOKS_EVERY: Duration = Duration::from_secs(4 * 60 * 60);
/// The first look waits for the launch, and for what GitHub knows of the
/// repository.
const FIRST_LOOK: Duration = Duration::from_secs(5);
/// A repository is pruned at most this often, in seconds.
const PRUNES_EVERY: i64 = 24 * 60 * 60;

/// A branch pruned since the app started.
pub struct Pruned {
    repository: PathBuf,
    branch: PrunedBranch,
    at: i64,
}

impl MainWindow {
    /// Looks for branches to prune now and then, while the repository's
    /// open.
    pub(crate) fn pruning(&self, cx: &mut Context<Self>) -> Task<()> {
        let path = self.repo.path.clone();
        cx.spawn(async move |this, cx| {
            let mut delay = FIRST_LOOK;
            loop {
                cx.background_executor().timer(delay).await;
                delay = LOOKS_EVERY;
                let Ok(job) = this.update(cx, |this, _| this.look_for_pruning()) else { return };
                let Some(job) = job else { continue };
                let found = cx.background_executor().spawn(async move { job() }).await;
                if this.update(cx, |this, cx| this.prune(&path, found, cx)).is_err() {
                    return;
                }
            }
        })
    }

    fn look_for_pruning(&mut self) -> Option<impl FnOnce() -> Vec<PrunedBranch> + Send + use<>> {
        // Only a GitHub repository's; between operations.
        self.github.link.as_ref()?;
        let (runtime, path, now) = (self.runtime.clone()?, self.repo.path.clone(), now());
        let default = self.repo.snapshot.as_ref().ok()?.default_ref.clone()?;
        let record = self.store.record(&path).filter(|_| self.repo.busy.is_none())?;
        if record.last_pruned.is_some_and(|at| (0..PRUNES_EVERY).contains(&(now - at))) {
            return None;
        }
        self.store.record_mut(&path)?.last_pruned = Some(now);
        self.store.save();
        Some(move || {
            branches_to_prune(&runtime, &path, &default, now, &ExecOptions { is_background: true, ..Default::default() }).unwrap_or_else(|_| {
                log::warn!("Finding branches to prune failed");
                Vec::new()
            })
        })
    }

    /// Deletes them with the repository to itself, so that no operation of
    /// the app checks one out meanwhile.
    fn prune(&mut self, path: &std::path::Path, found: Vec<PrunedBranch>, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone().filter(|_| self.repo.busy.is_none() && !found.is_empty() && same_path(path, &self.repo.path)) else { return };
        let path = path.to_path_buf();
        let task = self.locked(path.clone(), cx, {
            let path = path.clone();
            move || {
                found
                    .into_iter()
                    .filter(|branch| {
                        prune_branch(&runtime, &path, branch, &ExecOptions::default()).unwrap_or_else(|_| {
                            log::warn!("Pruning a branch failed");
                            false
                        })
                    })
                    .collect::<Vec<_>>()
            }
        });
        cx.spawn(async move |this, cx| {
            let gone = task.await;
            this.update(cx, |this, cx| {
                this.pruned.extend(gone.into_iter().map(|branch| Pruned { repository: path.clone(), branch, at: now() }));
                this.in_repository(&path, cx, |this, cx| this.refresh(cx));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Restore Pruned Branch, for the Branches section, when there's one.
    pub(crate) fn pruned_menu(&self) -> Option<Vec<MenuEntry>> {
        let entries: Vec<MenuEntry> = self
            .pruned
            .iter()
            .filter(|p| same_path(&p.repository, &self.repo.path))
            .map(|p| {
                let day = crate::formatting::day(p.at);
                let when = if day == crate::formatting::day(now()) { "today".into() } else { day };
                MenuEntry::item(format!("{} (deleted {when})", p.branch.name), MenuAction::RestorePruned(p.branch.clone()))
            })
            .collect();
        (!entries.is_empty()).then(|| vec![MenuEntry::Submenu { label: "Restore Pruned Branch".into(), entries }])
    }

    pub(crate) fn restore_pruned(&mut self, branch: PrunedBranch, cx: &mut Context<Self>) {
        let restored = branch.clone();
        self.run(format!("Restoring {}", branch.name), cx, move |rt, path, opts| restore_branch(rt, path, &branch, opts), move |this, result| match result {
            Ok(()) => {
                let path = this.repo.path.clone();
                this.pruned.retain(|p| p.branch != restored || !same_path(&p.repository, &path));
            }
            Err(error) => this.fail(&error, None),
        });
    }
}
