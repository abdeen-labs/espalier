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
    /// The branch has no upstream yet: push it and track it.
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
    runtime.git(&["fetch", "--prune", "--recurse-submodules=on-demand", "--", remote], path, "fetch", base)?;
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
    args.extend(["--recurse-submodules", "--", remote]);
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    let output = runtime.git(&args, path, "pull", &options)?;
    if output.exit_code != 0 {
        // A merge's conflicts are reported on standard output.
        return Err(GitError::Failed {
            name: "pull".into(),
            exit_code: output.exit_code,
            stderr: format!("{}{}", output.stdout_text(), output.stderr_text()),
        });
    }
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

/// What the user is told when a sync fails, from git's standard error.
pub fn describe_sync_error(error: &GitError) -> String {
    let GitError::Failed { stderr, .. } = error else {
        return error.to_string();
    };
    let has = |s: &str| stderr.contains(s);
    if has("Authentication failed") || has("could not read Username") || has("Permission denied (publickey)") || has("terminal prompts disabled") {
        "Git couldn't sign in to the remote. Check your credentials and try again.".into()
    } else if has("[rejected]") && (has("fetch first") || has("non-fast-forward")) {
        "The remote has commits you don't have. Pull first, then push.".into()
    } else if has("stale info") {
        "The remote branch has commits you haven't fetched, so it wasn't overwritten. Fetch, then look at them before you force push.".into()
    } else if has("CONFLICT") || has("Automatic merge failed") || has("could not apply") {
        "The pull stopped on conflicts. Resolve them in the files, then commit.".into()
    } else if has("would be overwritten by merge") {
        "Your uncommitted changes would be overwritten by the pull. Commit or stash them first.".into()
    } else if has("Could not resolve host") || has("unable to access") {
        "The remote couldn't be reached. Check your connection and try again.".into()
    } else if has("does not appear to be a git repository") || has("Repository not found") {
        "The remote repository wasn't found.".into()
    } else {
        let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Git failed.");
        last.trim_start_matches("fatal: ").trim_start_matches("error: ").to_string()
    }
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
