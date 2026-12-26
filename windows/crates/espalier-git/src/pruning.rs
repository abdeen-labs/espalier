//! Tidying away branches that are merged and gone from their remote, and
//! bringing one back (BranchPruner.swift, from GitHub Desktop).

use std::path::{Path, PathBuf};

use crate::branching::check_branch_name;
use crate::{ExecOptions, GitError, GitRuntime};

/// How long after it was checked out a branch is kept.
const RECENT_CHECKOUT: i64 = 14 * 24 * 60 * 60;

/// Branches that are never pruned.
const RESERVED: [&str; 9] = ["main", "master", "gh-pages", "develop", "dev", "development", "trunk", "devel", "release"];

/// A branch that was pruned, and the commit it was at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrunedBranch {
    pub name: String,
    pub sha: String,
}

/// The local branches whose commits are all in `default` (a full ref) and
/// whose upstream was deleted. Reserved ones stay, and those checked out
/// here in the last two weeks before `now`, or anywhere now, or being
/// rebased.
pub fn branches_to_prune(runtime: &GitRuntime, path: &Path, default: &str, now: i64, base: &ExecOptions) -> Result<Vec<PrunedBranch>, GitError> {
    let merged = format!("--merged={default}");
    let format = "--format=%(refname)%00%(objectname)%00%(upstream)%00%(upstream:track)%00%(symref)%00%(worktreepath)";
    let refs = runtime.git(&["for-each-ref", &merged, format, "refs/heads"], path, "mergedBranches", base)?.stdout_text();
    let candidates: Vec<PrunedBranch> = refs
        .lines()
        .map(|line| line.split('\0').collect::<Vec<_>>())
        .filter(|f| f.len() == 6 && f[0] != default && f[2].starts_with("refs/remotes/") && f[3] == "[gone]" && f[4].is_empty() && f[5].is_empty())
        .filter_map(|f| Some(PrunedBranch { name: f[0].strip_prefix("refs/heads/")?.into(), sha: f[1].into() }))
        .filter(|b| !RESERVED.contains(&b.name.as_str()))
        .collect();
    if candidates.is_empty() {
        return Ok(candidates);
    }
    let recent = checked_out_since(runtime, path, now - RECENT_CHECKOUT, base)?;
    let rebasing = branches_being_rebased(runtime, path, base)?;
    Ok(candidates.into_iter().filter(|b| !recent.contains(&b.name) && !rebasing.contains(&b.name)).collect())
}

/// The branches HEAD moved to since then, from its reflog.
fn checked_out_since(runtime: &GitRuntime, path: &Path, since: i64, base: &ExecOptions) -> Result<Vec<String>, GitError> {
    let mut options = base.clone();
    // 128: HEAD's branch has no commits.
    options.success_exit_codes = vec![0, 128];
    let args = ["reflog", "show", "--date=unix", "--format=%gd%x00%gs", "--grep-reflog=^checkout: moving from ", "HEAD", "--"];
    let output = runtime.git(&args, path, "getCheckoutsAfterDate", &options)?;
    if output.exit_code == 128 {
        return Ok(Vec::new());
    }
    Ok(output
        .stdout_text()
        .lines()
        .filter_map(|line| {
            let (selector, subject) = line.split_once('\0')?;
            let at: i64 = selector.split_once("@{")?.1.strip_suffix('}')?.parse().ok()?;
            let (_, to) = subject.rsplit_once(" to ")?;
            (at >= since).then(|| to.strip_prefix("refs/heads/").unwrap_or(to).to_string())
        })
        .collect())
}

/// The branches a rebase has under way in any worktree. HEAD is detached
/// meanwhile, so git doesn't list them as checked out.
fn branches_being_rebased(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<Vec<String>, GitError> {
    let common = runtime.git(&["rev-parse", "--path-format=absolute", "--git-common-dir"], path, "getCommonDirectory", base)?.stdout_text();
    let common = PathBuf::from(common.trim_end_matches(['\r', '\n']));
    let linked = std::fs::read_dir(common.join("worktrees")).into_iter().flatten().flatten().map(|e| e.path());
    let mut names = Vec::new();
    for git_dir in std::iter::once(common.clone()).chain(linked) {
        for name in ["rebase-merge", "rebase-apply"] {
            let head = std::fs::read_to_string(git_dir.join(name).join("head-name")).unwrap_or_default();
            names.extend(head.trim().strip_prefix("refs/heads/").map(String::from));
        }
    }
    Ok(names)
}

/// Deletes a branch `branches_to_prune` found, unless it moved or was
/// checked out since. Answers whether it did.
pub fn prune_branch(runtime: &GitRuntime, path: &Path, branch: &PrunedBranch, base: &ExecOptions) -> Result<bool, GitError> {
    let reference = format!("refs/heads/{}", branch.name);
    let holder = runtime.git(&["for-each-ref", "--format=%(refname)%00%(worktreepath)", &reference], path, "getBranchWorktree", base)?.stdout_text();
    if holder.lines().filter_map(|l| l.split_once('\0')).any(|(name, worktree)| name == reference && !worktree.is_empty()) {
        return Ok(false);
    }
    let mut options = base.clone();
    // 1: it's at another commit now.
    options.success_exit_codes = vec![0, 1];
    let deleted = runtime.git(&["update-ref", "--no-deref", "-d", &reference, &branch.sha], path, "deleteRefIfAt", &options)?;
    if deleted.exit_code != 0 {
        return Ok(false);
    }
    // 128: it has no configuration.
    options.success_exit_codes = vec![0, 128];
    let section = format!("branch.{}", branch.name);
    if runtime.git(&["config", "--remove-section", &section], path, "removeBranchConfiguration", &options).is_err() {
        log::warn!("Removing a pruned branch's configuration failed");
    }
    Ok(true)
}

/// Makes a pruned branch again, where it was.
pub fn restore_branch(runtime: &GitRuntime, path: &Path, branch: &PrunedBranch, base: &ExecOptions) -> Result<(), GitError> {
    check_branch_name(runtime, path, &branch.name, base).map_err(GitError::Parse)?;
    runtime.git(&["branch", "--no-track", "--", &branch.name, &branch.sha], path, "createBranch", base).map(|_| ())
}
