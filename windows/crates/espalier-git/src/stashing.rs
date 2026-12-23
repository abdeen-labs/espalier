// Restoring, applying and dropping stash entries, whoever made them, and how
// an entry is named (GitStash.swift, StashModel.swift).

use std::path::Path;

use crate::branching::{get_stashes, StashEntry};
use crate::changes::literal_pathspec;
use crate::{get_status, is_conflicted, ExecOptions, GitError, GitRuntime};

impl StashEntry {
    /// What the sidebar calls the entry: the branch the app stashed it for,
    /// else the message it was given, else the branch git made it on.
    pub fn title(&self) -> &str {
        if let Some(branch) = &self.branch {
            return branch;
        }
        match message_parts(&self.message) {
            Some((false, _, rest)) if !rest.is_empty() => rest,
            _ => self.origin_branch().unwrap_or(&self.message),
        }
    }

    /// The branch the changes came from. None on a detached HEAD, or for a
    /// message git didn't write.
    pub fn origin_branch(&self) -> Option<&str> {
        self.branch.as_deref().or_else(|| message_parts(&self.message).map(|(_, branch, _)| branch).filter(|b| *b != "(no branch)"))
    }
}

/// Git's message in its parts: "WIP on <branch>: <commit> <subject>" (true)
/// for an entry git named, "On <branch>: <message>" for one given a message.
/// A branch name can't have a colon, so the first ": " ends it.
fn message_parts(message: &str) -> Option<(bool, &str, &str)> {
    [("WIP on ", true), ("On ", false)].into_iter().find_map(|(prefix, wip)| {
        let (branch, rest) = message.strip_prefix(prefix)?.split_once(": ")?;
        Some((wip, branch, rest))
    })
}

fn require_entry(runtime: &GitRuntime, path: &Path, sha: &str, base: &ExecOptions) -> Result<StashEntry, GitError> {
    get_stashes(runtime, path, base)?
        .into_iter()
        .find(|e| e.sha == sha)
        .ok_or_else(|| GitError::Parse("These stashed changes are no longer in the stash list.".into()))
}

fn files_in_the_way(files: &[String]) -> GitError {
    GitError::Parse(format!("The stashed changes can't be restored because these files are in the way: {}", files.join(", ")))
}

/// Applies the entry whose commit is `sha` and keeps it. Returns false when
/// its changes conflicted: they're applied with conflict markers. When a
/// file the entry adds is already there, nothing is applied.
pub fn apply_stash(runtime: &GitRuntime, path: &Path, sha: &str, base: &ExecOptions) -> Result<bool, GitError> {
    apply_named(runtime, path, sha, "applyStashEntry", base)
}

fn apply_named(runtime: &GitRuntime, path: &Path, sha: &str, name: &str, base: &ExecOptions) -> Result<bool, GitError> {
    let entry = require_entry(runtime, path, sha, base)?;
    // An entry made with `--include-untracked` restores its untracked files
    // last, and stops at one in the way with the rest restored, so
    // restoring it again would apply them twice. Checked first instead.
    if let Some(untracked) = entry.parents.get(2) {
        let output = runtime.git(&["ls-tree", "-r", "-z", "--name-only", "--full-tree", untracked], path, name, base)?;
        let blocked: Vec<String> = output
            .stdout_text()
            .split('\0')
            .filter(|p| !p.is_empty() && path.join(p).symlink_metadata().is_ok())
            .map(Into::into)
            .collect();
        if !blocked.is_empty() {
            return Err(files_in_the_way(&blocked));
        }
    }

    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1, 128];
    let output = runtime.git(&["stash", "apply", "--quiet", sha], path, name, &options)?;
    if output.exit_code == 0 {
        return Ok(true);
    }
    let stderr = output.stderr_text();
    if stderr.contains("untracked working tree files would be overwritten by merge") {
        // Git refused before changing anything, and lists the files.
        let files: Vec<String> = stderr.lines().filter_map(|l| l.strip_prefix('\t')).map(|l| l.trim_end().to_string()).collect();
        return Err(files_in_the_way(&files));
    }
    let conflicted = output.stdout_text().contains("CONFLICT") || stderr.contains("CONFLICT");
    if output.exit_code == 1 && (stderr.trim().is_empty() || conflicted) {
        return Ok(false);
    }
    Err(GitError::Failed { name: name.into(), exit_code: output.exit_code, stderr })
}

/// Applies the entry whose commit is `sha` and drops it. Returns false when
/// its changes conflicted: the entry is kept, as `git stash pop` does, so
/// discarding the conflicted changes doesn't lose them.
pub fn pop_stash(runtime: &GitRuntime, path: &Path, sha: &str, base: &ExecOptions) -> Result<bool, GitError> {
    if !apply_named(runtime, path, sha, "popStashEntry", base)? {
        return Ok(false);
    }
    // Found again: its index may have changed since. Gone already, it was
    // dropped as popping would have.
    if let Some(entry) = get_stashes(runtime, path, base)?.into_iter().find(|e| e.sha == sha) {
        runtime.git(&["stash", "drop", "--quiet", &entry.name], path, "popStashEntry", base)?;
    }
    Ok(true)
}

/// Drops the entry whose commit is `sha`, permanently.
pub fn drop_stash(runtime: &GitRuntime, path: &Path, sha: &str, base: &ExecOptions) -> Result<(), GitError> {
    let entry = require_entry(runtime, path, sha, base)?;
    runtime.git(&["stash", "drop", "--quiet", &entry.name], path, "dropStashEntry", base).map(|_| ())
}

/// A stash entry whose changes conflicted when they were put back, until
/// the conflicts are resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictedRestore {
    pub entry: StashEntry,
    /// Whether the entry goes once they are; an applied one stays.
    pub drops: bool,
    /// The files that conflicted.
    pub paths: Vec<String>,
    /// HEAD at the time.
    base_tip: Option<String>,
}

/// What came of settling a conflicted restore.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    StillConflicted,
    Dropped,
    /// Some of the entry's changes were discarded or resolved away, so it's
    /// kept.
    Kept,
    /// The entry was gone already.
    Gone,
}

fn conflicted_paths(runtime: &GitRuntime, path: &Path) -> Result<(Vec<String>, Option<String>), GitError> {
    let status = get_status(runtime, path, true)?.ok_or_else(|| GitError::Parse("Not a repository.".into()))?;
    Ok((status.files.iter().filter(|f| is_conflicted(f)).map(|f| f.path.clone()).collect(), status.current_tip.filter(|t| !t.is_empty())))
}

/// Which files the entry `sha` left conflicted, right after it was put
/// back. None when none reads as conflicted.
pub fn conflicted_restore(runtime: &GitRuntime, path: &Path, sha: &str, drops: bool, base: &ExecOptions) -> Result<Option<ConflictedRestore>, GitError> {
    let (paths, base_tip) = conflicted_paths(runtime, path)?;
    if paths.is_empty() {
        return Ok(None);
    }
    Ok(Some(ConflictedRestore { entry: require_entry(runtime, path, sha, base)?, drops, paths, base_tip }))
}

/// Once none of a restore's files is conflicted any more, drops its entry
/// when each still differs from what HEAD had at the restore: the stash's
/// changes were kept, uncommitted or committed since.
pub fn settle_restore(runtime: &GitRuntime, path: &Path, restore: &ConflictedRestore, base: &ExecOptions) -> Result<Settled, GitError> {
    let (conflicted, _) = conflicted_paths(runtime, path)?;
    if restore.paths.iter().any(|p| conflicted.contains(p)) {
        return Ok(Settled::StillConflicted);
    }
    let Some(tip) = restore.base_tip.as_deref().filter(|_| restore.drops && !restore.paths.is_empty()) else { return Ok(Settled::Kept) };
    let paths: Vec<String> = restore.paths.iter().map(|p| literal_pathspec(p)).collect();
    let mut args = vec!["diff", "--no-ext-diff", "--no-renames", "--name-only", "-z", "--end-of-options", tip, "--"];
    args.extend(paths.iter().map(String::as_str));
    let changed = runtime.git(&args, path, "settleConflictedRestore", base)?.stdout_text();
    let changed: Vec<&str> = changed.split('\0').collect();
    if !restore.paths.iter().all(|p| changed.contains(&p.as_str())) {
        return Ok(Settled::Kept);
    }
    if !get_stashes(runtime, path, base)?.iter().any(|e| e.sha == restore.entry.sha) {
        return Ok(Settled::Gone);
    }
    drop_stash(runtime, path, &restore.entry.sha, base).map(|()| Settled::Dropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_an_entry_by_its_branch_or_message() {
        let entry = |branch: Option<&str>, message: &str| StashEntry {
            name: "stash@{0}".into(),
            sha: "a".into(),
            branch: branch.map(Into::into),
            message: message.into(),
            parents: vec![],
        };
        for (entry, title, origin) in [
            (entry(Some("topic"), "On main: !!Espalier<topic>"), "topic", Some("topic")),
            (entry(None, "On main: fix: login"), "fix: login", Some("main")),
            (entry(None, "WIP on feature/x: a1b2c3d Subject"), "feature/x", Some("feature/x")),
            (entry(None, "WIP on (no branch): a1b2c3d Subject"), "WIP on (no branch): a1b2c3d Subject", None),
            (entry(None, "from a script"), "from a script", None),
        ] {
            assert_eq!((entry.title(), entry.origin_branch()), (title, origin));
        }
    }
}
