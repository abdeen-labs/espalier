//! Making a checked plan's commits, and undoing them
//! (AssistedCommitExecution.swift, AssistedCommitRefs.swift).
//!
//! Each commit is made in the private repository, checked, and only then
//! put on the branch, by an update that fails unless the branch is where
//! the run left it. The index is replaced last. A run that stops takes back
//! what it did, and only that.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use super::private::IndexState;
use super::{failed, Assisted, AssistedError, AssistedProgress, AssistedRun, AssistedSnapshot, Origin, ValidPlan};
use crate::working::with_trailers;

/// A lock file git respects. While it's held nothing else can remove it.
struct Lock {
    path: PathBuf,
    file: Option<File>,
}

impl Lock {
    fn acquire(path: PathBuf) -> Assisted<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut options = File::options();
        options.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Others may read it, not write, rename, or delete it.
            options.share_mode(1);
        }
        match options.open(&path) {
            Ok(file) => Ok(Self { path, file: Some(file) }),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                failed(format!("Another Git process is using the repository ({name} exists)."))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Writes `state` and puts it in `target`'s place.
    fn commit(mut self, state: &IndexState, target: &Path) -> Assisted<()> {
        let Some(mut file) = self.file.take() else { return failed("The index's lock is no longer held.") };
        let written = file.write_all(state.bytes.as_deref().unwrap_or_default()).and_then(|()| {
            if let Some(modified) = state.modified {
                file.set_modified(modified)?;
            }
            file.sync_all()
        });
        drop(file);
        let mut result = written;
        if result.is_ok() {
            // A program reading the index, as a virus scanner does, holds it
            // for a moment.
            for _ in 0..20 {
                result = fs::rename(&self.path, target);
                if !result.as_ref().is_err_and(|e| e.kind() == ErrorKind::PermissionDenied) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        if result.is_err() {
            let _ = fs::remove_file(&self.path);
        }
        Ok(result?)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if self.file.take().is_some() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Origin {
    /// Moves `reference` from one commit to another, or deletes it. Once
    /// git holds its lock, `verify` has the last word.
    fn update_ref(&self, from: Option<&str>, to: Option<&str>, reason: &str, verify: impl FnOnce() -> Assisted<()>) -> Assisted<()> {
        let reference = self.moved_ref();
        let from = from.unwrap_or(&self.zero);
        let command = match to {
            Some(to) => format!("update {reference}\0{to}\0{from}\0"),
            None => format!("delete {reference}\0{from}\0"),
        };
        let args = ["update-ref", "-m", reason, "--stdin", "-z"];
        let mut child = self.rt.command(&args, &self.root, &self.options)?.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let (Some(mut stdin), Some(stdout), Some(mut stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return failed("Espalier couldn't run Git.");
        };
        let mut lines = BufReader::new(stdout).lines().map_while(Result::ok);
        let asked = stdin.write_all(format!("start\0option no-deref\0{command}prepare\0").as_bytes()).and_then(|()| stdin.flush());
        let is_prepared = asked.is_ok() && lines.any(|line| line == "prepare: ok");
        let verified = if is_prepared { verify() } else { Ok(()) };
        if is_prepared {
            let _ = stdin.write_all(if verified.is_ok() { b"commit\0" } else { b"abort\0" });
        }
        drop(stdin);
        let is_committed = lines.any(|line| line == "commit: ok");
        let mut said = String::new();
        let _ = stderr.read_to_string(&mut said);
        let has_succeeded = child.wait()?.success();
        verified?;
        if is_committed && has_succeeded {
            return Ok(());
        }
        let said = said.trim();
        failed(format!("Git couldn't update {reference}: it changed during the assisted commit.{}{said}", if said.is_empty() { "" } else { "\n" }))
    }

    /// Runs `action` while HEAD and the branch, at `tip`, can't move.
    fn with_refs_locked<T>(&self, tip: Option<&str>, action: impl FnOnce() -> Assisted<T>) -> Assisted<T> {
        let mut locks = Vec::new();
        for name in ["HEAD"].into_iter().chain(self.head.branch.as_deref()) {
            let mut path = self.git_path(name)?.into_os_string();
            path.push(".lock");
            locks.push(Lock::acquire(path.into())?);
        }
        if self.commit_at(self.moved_ref())?.as_deref() != tip {
            return failed("The branch moved during the assisted commit.");
        }
        action()
    }

    fn lock_index(&self) -> Assisted<Lock> {
        let mut path = self.index_path.clone().into_os_string();
        path.push(".lock");
        Lock::acquire(path.into())
    }
}

/// What a run has done so far.
#[derive(Default)]
struct Done {
    created: Vec<String>,
    tip: Option<String>,
    installed: Option<IndexState>,
}

/// A finished run's commits, which can still be undone until they're
/// accepted. Or one that couldn't be undone, to try that again.
pub struct AssistedTransaction {
    pub commits: Vec<String>,
    origin: Origin,
    tip: Option<String>,
    installed: Option<IndexState>,
}

impl std::fmt::Debug for AssistedTransaction {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("AssistedTransaction").field("commits", &self.commits).finish_non_exhaustive()
    }
}

impl AssistedSnapshot {
    /// Makes the plan's commits. A failure undoes the ones it made.
    pub fn execute(self, plan: ValidPlan, run: AssistedRun) -> Assisted<AssistedTransaction> {
        let mut done = Done { tip: self.origin.head.sha.clone(), ..Done::default() };
        let result = self.commit_all(&plan, run, &mut done);
        let transaction = AssistedTransaction { commits: done.created, origin: self.origin, tip: done.tip, installed: done.installed };
        match result {
            Ok(()) => Ok(transaction),
            Err(error) => Err(transaction.undo_after(error, run)),
        }
    }

    fn verify(&self, tip: Option<&str>) -> Assisted<()> {
        self.origin.verify_head(tip)?;
        self.origin.verify_index(&self.origin.index)?;
        self.origin.verify_files()
    }

    fn commit_all(&self, plan: &ValidPlan, run: AssistedRun, done: &mut Done) -> Assisted<()> {
        let origin = &self.origin;
        run.check()?;
        self.verify(done.tip.as_deref())?;
        let index_lock = origin.lock_index()?;
        let total = plan.commits.len();
        for (index, (commit, tree)) in plan.commits.iter().zip(&plan.trees).enumerate() {
            (run.progress)(AssistedProgress::Committing { index, total, title: commit.title.clone() });
            run.check()?;
            self.verify(done.tip.as_deref())?;
            origin.ensure_idle()?;
            let description = commit.description.as_deref().map(str::trim_end).filter(|d| !d.trim().is_empty());
            let message = description.map_or_else(|| commit.title.clone(), |d| format!("{}\n\n{d}", commit.title));
            let message = with_trailers(&origin.rt, &origin.root, &message, &self.how.trailers, &origin.options)?;
            self.private.git_on(&self.private.index(), &["read-tree", tree], None)?;
            run.check()?;

            let mut args = vec!["commit", "-F", "-"];
            args.extend(self.how.skip_hooks.then_some("--no-verify"));
            args.extend(self.how.sign_off.then_some("--signoff"));
            args.extend(self.units.is_empty().then_some("--allow-empty"));
            let committed = self.private.git(&args, Some(message.into_bytes()));
            // Even a failed commit can have moved the private branch.
            let made = self.private.tip()?.filter(|sha| Some(sha) != done.tip.as_ref());
            if let Some(sha) = &made {
                self.verify_commit(sha, done.tip.as_deref(), tree)?;
                done.created.push(sha.clone());
            }
            run.check()?;
            committed?;
            let Some(sha) = made else { return failed(format!("Git couldn't make the commit “{}”.", commit.title)) };

            let reason = format!("commit{}: {}", if done.tip.is_none() { " (initial)" } else { "" }, commit.title);
            let updated = origin.update_ref(done.tip.as_deref(), Some(&sha), &reason, || {
                self.verify(done.tip.as_deref())?;
                run.check()
            });
            // The update may have happened even when it seemed to fail.
            if updated.is_ok() || origin.read_head().is_ok_and(|h| h.branch == origin.head.branch && h.sha.as_ref() == Some(&sha)) {
                done.tip = Some(sha);
            }
            updated?;
        }
        run.check()?;

        // The index becomes the selected changes' tree, as an ordinary
        // commit leaves it, with the times of the files that didn't change.
        let path = self.private.folder.path().join("final-index");
        let merged = origin.index.bytes.as_ref().is_some_and(|bytes| {
            fs::write(&path, bytes).is_ok() && self.private.git_on(&path, &["read-tree", "-i", "-m", &self.selected_tree], None).is_ok()
        });
        if !merged {
            let _ = fs::remove_file(&path);
            self.private.git_on(&path, &["read-tree", &self.selected_tree], None)?;
        }
        if self.private.tree_of_index(&path)? != self.selected_tree {
            return failed("The final index doesn't match the selected changes.");
        }
        let installed = IndexState { bytes: Some(fs::read(&path)?), modified: None };
        done.installed = Some(installed.clone());
        origin.with_refs_locked(done.tip.as_deref(), || {
            self.verify(done.tip.as_deref())?;
            run.check()?;
            index_lock.commit(&installed, &origin.index_path)
        })
    }

    /// Fails unless the commit is the one planned: a hook can stage or
    /// commit something else.
    fn verify_commit(&self, sha: &str, parent: Option<&str>, tree: &str) -> Assisted<()> {
        let text = self.private.git(&["cat-file", "commit", sha], None)?.stdout_text();
        let (header, message) = text.split_once("\n\n").unwrap_or_default();
        let parents: Vec<&str> = header.lines().filter_map(|l| l.strip_prefix("parent ")).collect();
        let has_title = message.lines().next().is_some_and(|title| !title.trim().is_empty());
        if header.lines().next() != Some(&format!("tree {tree}")) || parents != Vec::from_iter(parent) || !has_title {
            return failed("Git or a hook made a commit other than the one planned.");
        }
        if self.private.tree_of_index(&self.private.index())? != tree {
            return failed("A hook staged changes that weren't planned.");
        }
        Ok(())
    }
}

const INTERFERED: &str = "Something else changed the branch or the index, so Espalier left them as they are.";

impl AssistedTransaction {
    /// Keeps the commits, when nothing changed since they were made.
    /// Otherwise they're undone.
    pub fn accept(self, run: AssistedRun) -> Assisted<Vec<String>> {
        let origin = &self.origin;
        let result = origin.with_refs_locked(self.tip.as_deref(), || {
            origin.ensure_idle()?;
            origin.verify_head(self.tip.as_deref())?;
            origin.verify_index(self.installed.as_ref().unwrap_or(&origin.index))?;
            origin.verify_files()?;
            run.check()
        });
        match result {
            Ok(()) => Ok(self.commits),
            Err(error) => Err(self.undo_after(error, run)),
        }
    }

    /// Takes the commits off the branch and puts the index back.
    pub fn roll_back(self, run: AssistedRun) -> Assisted<()> {
        (run.progress)(AssistedProgress::RollingBack);
        match self.recover() {
            Ok(()) => Ok(()),
            Err(_) => Err(AssistedError::RecoveryNeeded(INTERFERED.into(), Box::new(self))),
        }
    }

    fn undo_after(self, error: AssistedError, run: AssistedRun) -> AssistedError {
        match self.roll_back(run) {
            Ok(()) => error,
            Err(AssistedError::RecoveryNeeded(message, retry)) => {
                let cause = match error {
                    AssistedError::Failed(cause) | AssistedError::UnsafePlan(cause) => format!("\n{cause}"),
                    _ => String::new(),
                };
                AssistedError::RecoveryNeeded(message + &cause, retry)
            }
            Err(other) => other,
        }
    }

    /// Undoes only what the run did: a branch at one of its commits, and an
    /// index it wrote.
    fn recover(&self) -> Assisted<()> {
        let origin = &self.origin;
        let original = origin.head.sha.as_deref();
        let is_published = self.tip != origin.head.sha;
        let head = origin.read_head();
        let ours = head.as_ref().ok().filter(|h| h.branch == origin.head.branch).and_then(|h| h.sha.as_ref()).filter(|sha| self.commits.contains(sha));
        if let Some(tip) = ours {
            origin.update_ref(Some(tip), original, "rollback: assisted commit stopped", || origin.verify_head(Some(tip)))?;
            origin.verify_head(original)?;
        } else if is_published {
            // Undone already, or someone else's now.
            origin.verify_head(original)?;
        }

        let Some(installed) = &self.installed else { return Ok(()) };
        if origin.index_is(&origin.index)? {
            return Ok(());
        }
        // Installed only once every commit was on the branch.
        origin.verify_index(installed)?;
        let lock = origin.lock_index()?;
        origin.with_refs_locked(original, || {
            origin.verify_index(installed)?;
            if origin.index.bytes.is_some() {
                lock.commit(&origin.index, &origin.index_path)
            } else {
                Ok(fs::remove_file(&origin.index_path)?)
            }
        })
    }
}
