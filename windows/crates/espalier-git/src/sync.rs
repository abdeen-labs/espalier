// Fetch, pull, and push. Ported from GitKit's GitFetch, GitPull, GitPush and
// GitRemote, and what EspalierCore's SyncAction offers.
//
// Credentials: the bundled git's system config names Git Credential
// Manager, which shows its own sign-in window, and GIT_TERMINAL_PROMPT=0
// keeps git from waiting on a terminal the app doesn't have.

use std::path::Path;

use crate::{ExecOptions, GitError, GitRuntime, StatusResult};

/// The repository's remotes' names, `origin` first.
pub fn get_remotes(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<Vec<String>, GitError> {
    let output = runtime.git(&["remote"], path, "getRemotes", base)?;
    let mut remotes: Vec<String> = output.stdout_text().lines().map(str::trim).filter(|l| !l.is_empty()).map(Into::into).collect();
    remotes.sort_by_key(|r| r != "origin");
    Ok(remotes)
}

/// What the toolbar's sync button does now (SyncAction).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncAction {
    /// No remote to sync with.
    NoRemote,
    /// HEAD isn't on a branch.
    DetachedHead,
    /// The branch has no upstream yet, or it's gone: push it.
    PublishBranch { remote: String },
    /// Up to date as far as the app knows: fetch to find out.
    Fetch { remote: String },
    /// Behind its upstream (and perhaps ahead).
    Pull { remote: String, ahead: u32, behind: u32 },
    /// Diverged because the app rewrote the branch: replace the upstream.
    ForcePush { remote: String, ahead: u32, behind: u32 },
    /// Only ahead of its upstream.
    Push { remote: String, ahead: u32 },
}

impl SyncAction {
    /// The action for a repository's status and remotes.
    pub fn for_status(status: &StatusResult, remotes: &[String]) -> Self {
        let Some(default_remote) = remotes.first() else {
            return SyncAction::NoRemote;
        };
        let Some(branch) = status.current_branch.as_deref() else {
            return SyncAction::DetachedHead;
        };
        if status.current_tip.is_none() {
            return SyncAction::Fetch { remote: default_remote.clone() };
        }
        let Some(upstream) = status.current_upstream_branch.as_deref() else {
            return SyncAction::PublishBranch { remote: default_remote.clone() };
        };
        let (remote, remote_branch) = split_upstream(upstream, remotes);
        // An upstream with another name is named in full, as on the Mac.
        let remote = if remote_branch == branch { remote } else { upstream.to_string() };
        match status.ahead_behind {
            Some((ahead, behind)) if behind > 0 => SyncAction::Pull { remote, ahead, behind },
            Some((ahead, 0)) if ahead > 0 => SyncAction::Push { remote, ahead },
            // The upstream is gone from the remote: publish it there again.
            None => SyncAction::PublishBranch { remote },
            _ => SyncAction::Fetch { remote },
        }
    }
}

/// An upstream such as `origin/main` as its remote and branch: the remote
/// is the longest one it starts with, as a remote's name can hold a slash.
pub fn split_upstream(upstream: &str, remotes: &[String]) -> (String, String) {
    remotes
        .iter()
        .filter(|r| upstream.strip_prefix(r.as_str()).is_some_and(|rest| rest.starts_with('/')))
        .max_by_key(|r| r.len())
        .map(|r| (r.clone(), upstream[r.len() + 1..].to_string()))
        .or_else(|| upstream.split_once('/').map(|(r, b)| (r.to_string(), b.to_string())))
        .unwrap_or_else(|| (upstream.to_string(), String::new()))
}

/// Fetches `remote`, pruning branches it no longer has.
pub fn fetch(runtime: &GitRuntime, path: &Path, remote: &str, base: &ExecOptions) -> Result<(), GitError> {
    let mut args = vec!["fetch", "--prune", "--recurse-submodules=on-demand", "--", remote];
    if base.stop.is_some() {
        args.insert(1, "--progress");
    }
    runtime.git(&args, path, "fetch", base)?;
    Ok(())
}

/// The remotes a fetch fetches, each once: the current branch's, then the
/// default one; with `including_others`, then the rest. `remotes` has the
/// default one first.
pub fn remotes_to_fetch(upstream: Option<&str>, remotes: &[String], including_others: bool) -> Vec<String> {
    let current = upstream.map(|u| split_upstream(u, remotes).0).filter(|r| remotes.contains(r));
    let others = if including_others { remotes } else { &[] };
    let mut unique: Vec<String> = Vec::new();
    for remote in current.iter().chain(remotes.first()).chain(others) {
        if !unique.contains(remote) {
            unique.push(remote.clone());
        }
    }
    unique
}

/// Points the remote's HEAD at what its default branch is now. Nothing the
/// user asked for depends on it, so a failure is only logged.
pub fn update_remote_head(runtime: &GitRuntime, path: &Path, remote: &str, base: &ExecOptions) {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1, 128];
    if runtime.git(&["remote", "set-head", "-a", "--", remote], path, "updateRemoteHEAD", &options).is_err() {
        log::warn!("Updating the remote's HEAD failed");
    }
}

/// Whether pulling rebases (`pull.rebase`).
pub fn pull_rebases(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> bool {
    let value = config_value(runtime, path, "pull.rebase", base).ok().flatten().unwrap_or_default().to_lowercase();
    matches!(value.as_str(), "true" | "yes" | "on" | "1" | "merges" | "m" | "interactive" | "i")
}

/// Fetches `remotes`, then moves the other branches up to their upstreams.
/// A remote that fails doesn't stop the rest; the first failure is
/// returned.
pub fn fetch_and_fast_forward(runtime: &GitRuntime, path: &Path, remotes: &[String], base: &ExecOptions) -> Result<(), GitError> {
    let mut result = Ok(());
    for remote in remotes {
        let fetched = fetch(runtime, path, remote, base);
        if fetched.is_ok() {
            update_remote_head(runtime, path, remote, base);
        }
        if result.is_ok() {
            result = fetched;
        }
    }
    // The fetch is what was asked for; a branch that stays behind is no
    // failure of it.
    if !matches!(result, Err(GitError::Stopped)) {
        let _ = fast_forward_other_branches(runtime, path, base);
    }
    result
}

/// Moves every local branch that's only behind its upstream up to it, but
/// the ones checked out, here or in another worktree. Git itself leaves a
/// branch with commits of its own alone.
pub fn fast_forward_other_branches(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<(), GitError> {
    let output = runtime.git(
        &["for-each-ref", "--format=%(refname)%00%(objectname)%00%(upstream)%00%(symref)%00%(worktreepath)", "refs/heads", "refs/remotes"],
        path,
        "getBranchesDifferingFromUpstream",
        base,
    )?;
    let text = output.stdout_text();
    let refs: Vec<Vec<&str>> = text.lines().map(|l| l.split('\0').collect::<Vec<_>>()).filter(|f| f.len() == 5 && f[3].is_empty()).collect();
    let pairs: Vec<String> = refs
        .iter()
        .filter(|f| f[0].starts_with("refs/heads/") && !f[2].is_empty() && f[4].is_empty())
        .filter(|f| refs.iter().any(|r| r[0] == f[2] && r[0].starts_with("refs/remotes/") && r[1] != f[1]))
        .map(|f| format!("{}:{}", f[2], f[0]))
        .collect();
    if pairs.is_empty() {
        return Ok(());
    }
    let mut options = base.clone();
    // The reflog reads as a pull; 1 says a branch couldn't move.
    options.env.insert("GIT_REFLOG_ACTION".into(), Some("pull".into()));
    options.stdin = Some(pairs.join("\n").into_bytes());
    options.success_exit_codes = vec![0, 1];
    runtime.git(&["fetch", ".", "--show-forced-updates", "--no-write-fetch-head", "--stdin"], path, "fastForwardBranches", &options)?;
    Ok(())
}

/// Pulls the current branch's upstream from `remote`. A merge is the
/// default for diverged branches unless `pull.ff` or `pull.rebase` say
/// otherwise; a rebase uses the merge backend.
pub fn pull(runtime: &GitRuntime, path: &Path, remote: &str, base: &ExecOptions) -> Result<(), GitError> {
    let mut args = vec!["-c", "rebase.backend=merge", "pull"];
    if config_value(runtime, path, "pull.ff", base)?.is_none() {
        args.push("--ff");
    }
    if base.stop.is_some() {
        args.push("--progress");
    }
    args.extend(["--recurse-submodules", "--", remote]);
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    let output = runtime.git(&args, path, "pull", &options)?;
    if output.exit_code != 0 && base.stop.as_ref().is_some_and(|s| s.is_stopped()) {
        return Err(GitError::Stopped);
    }
    if output.exit_code != 0 {
        // A merge's conflicts are reported on standard output.
        return Err(GitError::Failed {
            name: "pull".into(),
            exit_code: output.exit_code,
            stderr: format!("{}{}", output.stdout_text(), output.stderr_text()),
        });
    }
    update_remote_head(runtime, path, remote, base);
    Ok(())
}

/// Pushes the local branch `branch` to `remote`. With no `remote_branch`
/// the branch is published under its own name and tracks it from then on.
pub fn push(
    runtime: &GitRuntime,
    path: &Path,
    remote: &str,
    branch: &str,
    remote_branch: Option<&str>,
    base: &ExecOptions,
) -> Result<(), GitError> {
    let mut args = vec!["push".to_string()];
    let refspec = match remote_branch.filter(|b| !b.is_empty()) {
        Some(remote_branch) => format!("refs/heads/{branch}:refs/heads/{remote_branch}"),
        None => {
            args.push("--set-upstream".into());
            format!("refs/heads/{branch}")
        }
    };
    args.extend(["--".into(), remote.into(), refspec]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    runtime.git(&args, path, "push", base)?;
    Ok(())
}

/// Replaces `remote_branch` with the local branch `branch`, as long as the
/// remote's branch is still at `lease`, so commits someone pushed since are
/// never overwritten. Without a lease the last fetched commit is it.
pub fn force_push(
    runtime: &GitRuntime,
    path: &Path,
    remote: &str,
    branch: &str,
    remote_branch: &str,
    lease: Option<&str>,
    base: &ExecOptions,
) -> Result<(), GitError> {
    if remote_branch.is_empty() {
        return Err(GitError::Parse("The current branch has no upstream branch to force push to.".into()));
    }
    let lease = match lease {
        Some(sha) => format!("--force-with-lease=refs/heads/{remote_branch}:{sha}"),
        None => format!("--force-with-lease=refs/heads/{remote_branch}"),
    };
    let refspec = format!("refs/heads/{branch}:refs/heads/{remote_branch}");
    runtime.git(&["push", &lease, "--", remote, &refspec], path, "push", base).map(|_| ())
}

/// Whether `descendant`'s history has the commit `ancestor`.
pub fn is_ancestor(runtime: &GitRuntime, path: &Path, ancestor: &str, descendant: &str, base: &ExecOptions) -> Result<bool, GitError> {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    let output = runtime.git(&["merge-base", "--is-ancestor", ancestor, descendant], path, "isAncestor", &options)?;
    Ok(output.exit_code == 0)
}

fn config_value(runtime: &GitRuntime, path: &Path, key: &str, base: &ExecOptions) -> Result<Option<String>, GitError> {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    let output = runtime.git(&["config", "--get", key], path, "getConfigValue", &options)?;
    Ok((output.exit_code == 0).then(|| output.stdout_text().trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(branch: Option<&str>, upstream: Option<&str>, ab: Option<(u32, u32)>) -> StatusResult {
        StatusResult {
            current_branch: branch.map(Into::into),
            current_upstream_branch: upstream.map(Into::into),
            current_tip: Some("abc".into()),
            ahead_behind: ab,
            files: vec![],
        }
    }

    #[test]
    fn picks_the_sync_action() {
        let remotes = vec!["origin".to_string(), "my/fork".to_string()];
        assert_eq!(SyncAction::for_status(&status(Some("main"), None, None), &[]), SyncAction::NoRemote);
        assert_eq!(SyncAction::for_status(&status(None, None, None), &remotes), SyncAction::DetachedHead);
        assert_eq!(
            SyncAction::for_status(&status(Some("main"), None, None), &remotes),
            SyncAction::PublishBranch { remote: "origin".into() }
        );
        // Its upstream was deleted on the remote it's on.
        assert_eq!(
            SyncAction::for_status(&status(Some("x"), Some("my/fork/x"), None), &remotes),
            SyncAction::PublishBranch { remote: "my/fork".into() }
        );
        assert_eq!(
            SyncAction::for_status(&status(Some("main"), Some("origin/main"), Some((0, 0))), &remotes),
            SyncAction::Fetch { remote: "origin".into() }
        );
        assert_eq!(
            SyncAction::for_status(&status(Some("main"), Some("origin/main"), Some((2, 0))), &remotes),
            SyncAction::Push { remote: "origin".into(), ahead: 2 }
        );
        assert_eq!(
            SyncAction::for_status(&status(Some("main"), Some("origin/main"), Some((2, 3))), &remotes),
            SyncAction::Pull { remote: "origin".into(), ahead: 2, behind: 3 }
        );
        // A remote with a slash in its name, and an upstream of another name.
        assert_eq!(
            SyncAction::for_status(&status(Some("x"), Some("my/fork/x"), Some((1, 0))), &remotes),
            SyncAction::Push { remote: "my/fork".into(), ahead: 1 }
        );
        assert_eq!(
            SyncAction::for_status(&status(Some("x"), Some("origin/y"), Some((1, 0))), &remotes),
            SyncAction::Push { remote: "origin/y".into(), ahead: 1 }
        );
    }
}
