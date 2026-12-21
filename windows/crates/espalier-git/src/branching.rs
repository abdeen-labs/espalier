// Switching and creating branches, and the stash entries that carry
// uncommitted changes between them. Ported from GitKit's GitCheckout,
// GitBranch and GitStash, and EspalierCore's CheckoutOperation.

use std::path::Path;

use crate::{get_status, AppFileStatusKind, ExecOptions, GitError, GitOutput, GitRuntime};

/// The marker in the message of a stash entry the app made, before the
/// branch's name in angle brackets.
pub const STASH_MARKER: &str = "!!Espalier";
/// GitHub Desktop's marker, which the app also reads.
const DESKTOP_STASH_MARKER: &str = "!!GitHub_Desktop";

/// What to do with uncommitted changes when switching branches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangesStrategy {
    /// Stash them on the branch being left, for when the user comes back.
    LeaveOnCurrent,
    /// Take them to the other branch: when git refuses because they'd be
    /// overwritten, they're stashed, the branch switched, and restored.
    Bring,
}

/// How a switch ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitchOutcome {
    Switched,
    /// Switched, but the changes brought along conflicted with the other
    /// branch: they're applied with conflict markers, and the stash entry
    /// holding them is kept, so nothing is lost.
    SwitchedWithConflicts,
}

/// One entry of `git stash list`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashEntry {
    /// Its name, such as `stash@{0}`.
    pub name: String,
    /// The stash commit.
    pub sha: String,
    /// The branch the app stashed it for, when the app made it.
    pub branch: Option<String>,
}

/// The message of a stash entry for `branch`.
pub fn stash_message(branch: &str) -> String {
    format!("{STASH_MARKER}<{branch}>")
}

/// The branch an app-made entry's message names (`…!!Espalier<name>` at
/// its end).
fn branch_from_message(message: &str) -> Option<String> {
    let inner = message.strip_suffix('>')?;
    [STASH_MARKER, DESKTOP_STASH_MARKER].iter().find_map(|marker| {
        let at = inner.rfind(&format!("{marker}<"))?;
        let name = &inner[at + marker.len() + 1..];
        (!name.is_empty()).then(|| name.to_string())
    })
}

/// Whether `name` can be a new branch's name. Returns why not otherwise.
pub fn check_branch_name(runtime: &GitRuntime, path: &Path, name: &str, base: &ExecOptions) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Enter a name for the branch.".into());
    }
    // `check-ref-format --branch` would read a leading dash as an option,
    // and git can't check such a branch out by name.
    if name.starts_with('-') {
        return Err("A branch name can't start with a dash.".into());
    }
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1, 128];
    let output = runtime
        .git(&["check-ref-format", "--branch", name], path, "checkBranchName", &options)
        .map_err(|e| e.to_string())?;
    if output.exit_code != 0 {
        return Err(format!("“{name}” isn't a valid branch name."));
    }
    if ref_exists(runtime, path, &format!("refs/heads/{name}"), base) {
        return Err(format!("A branch named {name} already exists."));
    }
    Ok(())
}

fn ref_exists(runtime: &GitRuntime, path: &Path, reference: &str, base: &ExecOptions) -> bool {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1, 128];
    runtime
        .git(&["show-ref", "--verify", "--quiet", reference], path, "refExists", &options)
        .is_ok_and(|o| o.exit_code == 0)
}

/// Creates the branch `name` at HEAD and switches to it. Uncommitted
/// changes stay as they are: the new branch starts on the same commit.
pub fn create_branch(runtime: &GitRuntime, path: &Path, name: &str, base: &ExecOptions) -> Result<(), GitError> {
    check_branch_name(runtime, path, name, base).map_err(GitError::Parse)?;
    // `checkout -b` works on an unborn branch too, which `git branch` can't.
    runtime.git(&["checkout", "-b", name], path, "createBranch", base)?;
    Ok(())
}

/// Creates the branch `name` at `start` and checks it out.
pub fn create_branch_at(runtime: &GitRuntime, path: &Path, name: &str, start: &str, base: &ExecOptions) -> Result<(), GitError> {
    check_branch_name(runtime, path, name, base).map_err(GitError::Parse)?;
    runtime.git(&["checkout", "-q", "-b", name, start, "--"], path, "createBranch", base)?;
    Ok(())
}

/// Checks a tag name the way git will: refused names say why.
pub fn check_tag_name(runtime: &GitRuntime, path: &Path, name: &str, base: &ExecOptions) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Enter a name for the tag.".into());
    }
    if name.starts_with('-') {
        return Err("A tag name can't start with a dash.".into());
    }
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1, 128];
    let refname = format!("refs/tags/{name}");
    let output = runtime.git(&["check-ref-format", &refname], path, "checkTagName", &options).map_err(|e| e.to_string())?;
    if output.exit_code != 0 {
        return Err(format!("“{name}” isn't a valid tag name."));
    }
    let exists = runtime.git(&["show-ref", "--verify", "--quiet", &refname], path, "tagExists", &options).map_err(|e| e.to_string())?;
    if exists.exit_code == 0 {
        return Err(format!("A tag named “{name}” already exists."));
    }
    Ok(())
}

/// Tags `sha` with a lightweight tag.
pub fn create_tag(runtime: &GitRuntime, path: &Path, name: &str, sha: &str, base: &ExecOptions) -> Result<(), GitError> {
    check_tag_name(runtime, path, name, base).map_err(GitError::Parse)?;
    runtime.git(&["tag", "--", name, sha], path, "createTag", base).map(|_| ())
}

/// Deletes the local tag `name`; a pushed copy stays on its remote.
pub fn delete_tag(runtime: &GitRuntime, path: &Path, name: &str, base: &ExecOptions) -> Result<(), GitError> {
    runtime.git(&["tag", "-d", "--", name], path, "deleteTag", base).map(|_| ())
}

/// Checks out the local branch `name`. Fails, changing nothing, when
/// uncommitted changes would be overwritten.
pub fn checkout_branch(runtime: &GitRuntime, path: &Path, name: &str, base: &ExecOptions) -> Result<GitOutput, GitError> {
    // --end-of-options has git read the name as a branch even when it looks
    // like an option, and the trailing -- keeps it from being read as a path.
    runtime.git(&["checkout", "--end-of-options", name, "--"], path, "checkoutBranch", base)
}

/// Whether git refused a checkout because changes would be overwritten.
pub fn is_local_changes_overwritten(error: &GitError) -> bool {
    match error {
        GitError::Failed { stderr, .. } => {
            stderr.contains("error: Your local changes to the following files would be overwritten by checkout:")
                || stderr.contains("error: The following untracked working tree files would be overwritten by checkout:")
        }
        _ => false,
    }
}

/// Switches to the local branch `target`, doing with uncommitted changes
/// what `strategy` says.
pub fn switch_branch(
    runtime: &GitRuntime,
    path: &Path,
    target: &str,
    strategy: ChangesStrategy,
    base: &ExecOptions,
) -> Result<SwitchOutcome, GitError> {
    let status = get_status(runtime, path, true)?.ok_or_else(|| GitError::Parse("Not a repository.".into()))?;
    let has_changes = !status.files.is_empty();
    // Changes on a detached HEAD have no branch to be left on.
    let strategy = if status.current_branch.is_none() { ChangesStrategy::Bring } else { strategy };
    match strategy {
        ChangesStrategy::LeaveOnCurrent => {
            if let (true, Some(current)) = (has_changes, status.current_branch.as_deref()) {
                create_stash_entry(runtime, path, current, base)?;
            }
            checkout_branch(runtime, path, target, base)?;
            Ok(SwitchOutcome::Switched)
        }
        ChangesStrategy::Bring => {
            let error = match checkout_branch(runtime, path, target, base) {
                Ok(_) => return Ok(SwitchOutcome::Switched),
                Err(error) => error,
            };
            if !is_local_changes_overwritten(&error) || status.current_tip.is_none() {
                return Err(error);
            }
            if !create_stash_entry(runtime, path, target, base)? {
                return Err(error);
            }
            let stash = last_stash_for_branch(runtime, path, target, base)?
                .ok_or_else(|| GitError::Parse("The stashed changes weren't found.".into()))?;
            if let Err(error) = checkout_branch(runtime, path, target, base) {
                // Put the changes back where they were before failing.
                let _ = pop_stash(runtime, path, &stash.sha, base);
                return Err(error);
            }
            Ok(if pop_stash(runtime, path, &stash.sha, base)? {
                SwitchOutcome::Switched
            } else {
                SwitchOutcome::SwitchedWithConflicts
            })
        }
    }
}

/// The stash's entries, newest first.
pub fn get_stashes(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<Vec<StashEntry>, GitError> {
    if !ref_exists(runtime, path, "refs/stash", base) {
        return Ok(Vec::new());
    }
    let output = runtime.git(&["log", "-g", "-z", "--format=%gd%x1f%H%x1f%gs", "refs/stash", "--"], path, "getStashes", base)?;
    Ok(output
        .stdout_text()
        .split('\0')
        .filter_map(|record| {
            let mut parts = record.trim_start_matches('\n').splitn(3, '\u{1f}');
            let name = parts.next()?.to_string();
            let sha = parts.next()?.to_string();
            let message = parts.next().unwrap_or("");
            (!name.is_empty()).then(|| StashEntry { name, sha, branch: branch_from_message(message) })
        })
        .collect())
}

/// The newest entry the app stashed for `branch`.
pub fn last_stash_for_branch(runtime: &GitRuntime, path: &Path, branch: &str, base: &ExecOptions) -> Result<Option<StashEntry>, GitError> {
    Ok(get_stashes(runtime, path, base)?.into_iter().find(|e| e.branch.as_deref() == Some(branch)))
}

fn stash_tip(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Option<String> {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1, 128];
    let output = runtime.git(&["rev-parse", "--verify", "--quiet", "refs/stash"], path, "stashTip", &options).ok()?;
    (output.exit_code == 0).then(|| output.stdout_text().trim().to_string())
}

/// Stashes every uncommitted change, untracked files included, in an entry
/// for `branch`. Returns false when there was nothing to stash.
pub fn create_stash_entry(runtime: &GitRuntime, path: &Path, branch: &str, base: &ExecOptions) -> Result<bool, GitError> {
    // Untracked files are staged first, so the entry holds them as added
    // files: `stash push` alone leaves them behind.
    let status = get_status(runtime, path, true)?.ok_or_else(|| GitError::Parse("Not a repository.".into()))?;
    let untracked: Vec<&str> = status
        .files
        .iter()
        .filter(|f| f.status.kind() == AppFileStatusKind::Untracked)
        .map(|f| f.path.as_str())
        .collect();
    if !untracked.is_empty() {
        let mut options = base.clone();
        let mut input = Vec::new();
        for p in &untracked {
            input.extend_from_slice(p.as_bytes());
            input.push(0);
        }
        options.stdin = Some(input);
        // Paths on stdin are read as they are, not as patterns.
        runtime.git(&["update-index", "--add", "-z", "--stdin"], path, "stageUntracked", &options)?;
    }

    let before = stash_tip(runtime, path, base);
    let message = stash_message(branch);
    let output = match runtime.git(&["stash", "push", "-m", &message], path, "createStashEntry", base) {
        Ok(output) => output,
        Err(GitError::Failed { exit_code, stderr, name }) if exit_code == 1 || exit_code == 128 => {
            // `stash push` can fail after making the entry (resetting the
            // working directory, say). A line starting "error: " means it
            // made none; otherwise whether refs/stash moved tells.
            let made = !stderr.lines().any(|l| l.starts_with("error: ")) && {
                let after = stash_tip(runtime, path, base);
                after.is_some() && after != before
            };
            if !made {
                return Err(GitError::Failed { exit_code, stderr, name });
            }
            return Ok(true);
        }
        Err(error) => return Err(error),
    };
    Ok(output.stdout_text() != "No local changes to save\n")
}

/// Applies the entry whose commit is `sha` and drops it. Returns false when
/// its changes conflicted: they're applied with conflict markers and the
/// entry is kept, as `git stash pop` does, so nothing is lost.
pub fn pop_stash(runtime: &GitRuntime, path: &Path, sha: &str, base: &ExecOptions) -> Result<bool, GitError> {
    let find = || -> Result<Option<StashEntry>, GitError> {
        Ok(get_stashes(runtime, path, base)?.into_iter().find(|e| e.sha == sha))
    };
    if find()?.is_none() {
        return Err(GitError::Parse("The stashed changes weren't found.".into()));
    }
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    let output = runtime.git(&["stash", "apply", "--quiet", sha], path, "popStashEntry", &options)?;
    if output.exit_code == 1 {
        if output.stderr.iter().all(|b| b.is_ascii_whitespace()) || output.stdout_text().contains("CONFLICT") || output.stderr_text().contains("CONFLICT") {
            return Ok(false);
        }
        return Err(GitError::Failed { name: "popStashEntry".into(), exit_code: 1, stderr: output.stderr_text() });
    }
    // Found again: its index may have changed since.
    if let Some(entry) = find()? {
        runtime.git(&["stash", "drop", "--quiet", &entry.name], path, "dropStashEntry", base)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_branch_from_a_stash_message() {
        assert_eq!(branch_from_message("On main: !!Espalier<main>"), Some("main".into()));
        assert_eq!(branch_from_message("On a: !!GitHub_Desktop<feature/x>"), Some("feature/x".into()));
        assert_eq!(branch_from_message("On a: !!Espalier<a<b>>"), Some("a<b>".into()));
        assert_eq!(branch_from_message("WIP on main: 1234 Fix"), None);
        assert_eq!(branch_from_message("On main: !!Espalier<>"), None);
    }
}
