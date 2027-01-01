// Renaming, deleting and comparing branches, checking out a remote's, and
// the branches checked out lately. Ported from GitKit's GitBranch and
// GitReflog, and EspalierCore's BranchOperations.

use std::path::Path;

use crate::branching::{checkout_target, get_stashes, stash_message, CheckoutTarget};
use crate::{drop_stash, git_dir, in_progress, ExecOptions, GitError, GitRuntime, InProgress};

fn require_no_operation(runtime: &GitRuntime, path: &Path, rebase_only: bool, base: &ExecOptions) -> Result<(), GitError> {
    let Some(operation) = in_progress(&git_dir(runtime, path, base)?) else { return Ok(()) };
    if rebase_only && !matches!(operation, InProgress::Rebase { .. }) {
        return Ok(());
    }
    Err(GitError::Parse(format!("Finish or abort the {} first.", operation.name().to_lowercase())))
}

/// Renames a local branch, and moves the stashes the app made on it along.
pub fn rename_branch(runtime: &GitRuntime, path: &Path, old: &str, new: &str, base: &ExecOptions) -> Result<(), GitError> {
    require_no_operation(runtime, path, true, base)?;
    let rename = |flag: &str| runtime.git(&["branch", flag, "--", old, new], path, "renameBranch", base);
    if let Err(error) = rename("-m") {
        // On a disk that ignores case, a rename that only changes case finds
        // the branch itself in the way, and has to be forced. It is only
        // forced when no other branch has the new name.
        let in_the_way = matches!(&error, GitError::Failed { stderr, .. } if stderr.contains("already exists"));
        if !in_the_way || old == new || old.to_lowercase() != new.to_lowercase() {
            return Err(error);
        }
        let names = runtime.git(&["for-each-ref", "--format=%(refname:strip=2)", "refs/heads"], path, "getBranchNames", base);
        if names.map_or(true, |n| n.stdout_text().lines().any(|l| l == new)) {
            return Err(error);
        }
        rename("-M")?;
    }
    // Oldest first, so they keep their order, the newest on top.
    for entry in get_stashes(runtime, path, base)?.into_iter().rev().filter(|e| e.branch.as_deref() == Some(old)) {
        let message = format!("On {new}: {}", stash_message(new));
        let tree = format!("{}^{{tree}}", entry.sha);
        let mut args = vec!["commit-tree"];
        for parent in &entry.parents {
            args.extend(["-p", parent.as_str()]);
        }
        args.extend(["-m", &message, "--no-gpg-sign", &tree]);
        let moved = runtime.git(&args, path, "moveStashEntryToBranch", base)?.stdout_text();
        runtime.git(&["stash", "store", "-m", &message, moved.trim()], path, "moveStashEntryToBranch", base)?;
        drop_stash(runtime, path, &entry.sha, base)?;
    }
    Ok(())
}

/// Deletes a local branch, first checking out `leave_for` when it's the
/// current one, then its `(remote, branch)` upstream when one is given.
pub fn delete_branch(
    runtime: &GitRuntime,
    path: &Path,
    name: &str,
    leave_for: Option<&CheckoutTarget>,
    upstream: Option<(&str, &str)>,
    base: &ExecOptions,
) -> Result<(), GitError> {
    require_no_operation(runtime, path, leave_for.is_none(), base)?;
    if let Some(target) = leave_for {
        checkout_target(runtime, path, target, base)?;
    }
    runtime.git(&["branch", "-D", "--", name], path, "deleteLocalBranch", base)?;
    if let Some((remote, branch)) = upstream {
        delete_remote_branch(runtime, path, remote, branch, base)?;
    }
    Ok(())
}

/// Deletes `branch` on `remote`. One already gone there only loses the ref
/// kept of it here.
pub fn delete_remote_branch(runtime: &GitRuntime, path: &Path, remote: &str, branch: &str, base: &ExecOptions) -> Result<(), GitError> {
    require_no_operation(runtime, path, true, base)?;
    // The full ref: a tag of the same name would make a short one ambiguous.
    let refspec = format!(":refs/heads/{branch}");
    match runtime.git(&["push", "--", remote, &refspec], path, "deleteRemoteBranch", base) {
        Err(GitError::Failed { stderr, .. }) if stderr.contains("remote ref does not exist") => {
            let reference = format!("refs/remotes/{remote}/{branch}");
            runtime.git(&["update-ref", "-d", &reference], path, "deleteRef", base).map(|_| ())
        }
        result => result.map(|_| ()),
    }
}

/// The names of the branches checked out last, newest first, at most
/// `limit`, from HEAD's reflog.
pub fn recent_branch_names(runtime: &GitRuntime, path: &Path, limit: usize, base: &ExecOptions) -> Result<Vec<String>, GitError> {
    let mut options = base.clone();
    // 128: HEAD has no commits yet.
    options.success_exit_codes = vec![0, 128];
    let output = runtime.git(&["log", "-g", "--no-abbrev-commit", "--pretty=oneline", "HEAD", "-n", "2500", "--"], path, "getRecentBranches", &options)?;
    if output.exit_code == 128 {
        return Ok(Vec::new());
    }
    Ok(recent_from_reflog(&output.stdout_text(), limit))
}

fn recent_from_reflog(reflog: &str, limit: usize) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut renamed_away: Vec<String> = Vec::new();
    let short = |r: &str| r.strip_prefix("refs/heads/").unwrap_or(r).to_string();
    for line in reflog.lines() {
        let (is_rename, rest) = if let Some((_, rest)) = line.split_once(" checkout: moving from ") {
            (false, rest)
        } else if let Some((_, rest)) = line.split_once(" renamed ") {
            (true, rest)
        } else {
            continue;
        };
        let Some((from, to)) = rest.split_once(" to ") else { continue };
        let (from, to) = (short(from), short(to));
        if is_rename {
            renamed_away.push(from);
        }
        if !renamed_away.contains(&to) && !names.contains(&to) {
            names.push(to);
        }
        if names.len() == limit {
            break;
        }
    }
    names
}

/// How many commits `theirs` has that `ours` lacks, and the reverse.
pub fn ahead_behind(runtime: &GitRuntime, path: &Path, ours: &str, theirs: &str, base: &ExecOptions) -> Result<(u32, u32), GitError> {
    let range = format!("{ours}...{theirs}");
    let output = runtime.git(&["rev-list", "--left-right", "--count", &range, "--"], path, "getAheadBehind", base)?.stdout_text();
    let mut counts = output.split_whitespace().filter_map(|n| n.parse().ok());
    match (counts.next(), counts.next()) {
        (Some(ours), Some(theirs)) => Ok((theirs, ours)),
        _ => Err(GitError::Parse("Git's commit counts couldn't be read.".into())),
    }
}

/// What merging another branch into the current one would do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mergeability {
    Clean,
    Conflicts(usize),
    /// The two have no history in common.
    Unrelated,
}

/// Tries merging the commit `theirs` into `ours`, touching no files.
pub fn mergeability(runtime: &GitRuntime, path: &Path, ours: &str, theirs: &str, base: &ExecOptions) -> Result<Mergeability, GitError> {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    let args = ["merge-tree", "--write-tree", "--name-only", "--no-messages", "-z", ours, theirs];
    let output = match runtime.git(&args, path, "determineMergeability", &options) {
        Err(GitError::Failed { stderr, .. }) if stderr.contains("refusing to merge unrelated histories") => return Ok(Mergeability::Unrelated),
        result => result?,
    };
    // The merged tree, then each conflicted file, each ended by a NUL.
    match output.stdout.iter().filter(|b| **b == 0).count() {
        0 => Err(GitError::Failed { name: "determineMergeability".into(), exit_code: output.exit_code, stderr: output.stderr_text() }),
        1 => Ok(Mergeability::Clean),
        n => Ok(Mergeability::Conflicts(n - 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_recent_branches_from_the_reflog() {
        let reflog = "\
a HEAD@{0}: checkout: moving from old to main
b HEAD@{1}: commit: checkout the docs to see
c HEAD@{2}: Branch: renamed refs/heads/draft to refs/heads/feature/x
d HEAD@{3}: checkout: moving from main to draft
e HEAD@{4}: checkout: moving from side to main
f HEAD@{5}: checkout: moving from main to side
";
        assert_eq!(recent_from_reflog(reflog, 6), ["main", "feature/x", "side"]);
        assert_eq!(recent_from_reflog(reflog, 2), ["main", "feature/x"]);
    }
}
