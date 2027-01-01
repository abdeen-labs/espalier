//! A push and what follows it (PushOperation.swift, GitPushDestination.swift):
//! the branch with the tags waiting to go along, then the same to the other
//! remotes a push goes to, then a fetch.

use std::path::Path;

use crate::pull_requests::FORK_MARK;
use crate::sync::{fetch_and_fast_forward, get_remotes};
use crate::{ExecOptions, GitError, GitRuntime};

/// Marks a remote as one a push also goes to: `remote.<name>.espalierPush`
/// in the repository's own configuration.
const PUSH_MARK: &str = "espalierPush";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PushRequest {
    pub remote: String,
    pub branch: String,
    /// The branch it tracks on `remote`; None publishes it under its own
    /// name, and it tracks that from then on.
    pub remote_branch: Option<String>,
    /// Replaces the remote's branch, as long as it's still at `lease`, or
    /// without one, where it was last fetched.
    pub force: bool,
    pub lease: Option<String>,
    /// The tags made here that no push took along yet.
    pub tags: Vec<String>,
}

/// What came of a push. The branch is on its own remote.
#[derive(Debug, Default)]
pub struct Pushed {
    /// The other remotes it went to, in order, with what went wrong there.
    pub others: Vec<(String, Option<GitError>)>,
    /// The fetch after the push failed.
    pub fetch_failure: Option<GitError>,
}

fn has_tag(runtime: &GitRuntime, path: &Path, name: &str, base: &ExecOptions) -> Result<bool, GitError> {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1, 128];
    let reference = format!("refs/tags/{name}");
    Ok(runtime.git(&["show-ref", "--verify", "--quiet", &reference], path, "tagExists", &options)?.exit_code == 0)
}

/// Runs the push itself. Both sides are full refs: a short name could be a
/// tag's too.
fn push_refs(runtime: &GitRuntime, path: &Path, request: &PushRequest, tags: &[String], base: &ExecOptions) -> Result<(), GitError> {
    let remote_branch = request.remote_branch.as_deref().filter(|b| !b.is_empty());
    let mut args = vec!["push".to_string()];
    if base.stop.is_some() {
        args.push("--progress".into());
    }
    let refspec = match remote_branch {
        Some(remote_branch) => {
            if request.force {
                let lease = request.lease.as_ref().map(|sha| format!(":{sha}")).unwrap_or_default();
                args.push(format!("--force-with-lease=refs/heads/{remote_branch}{lease}"));
            }
            format!("refs/heads/{}:refs/heads/{remote_branch}", request.branch)
        }
        None if request.force => return Err(GitError::Parse("The current branch has no upstream branch to force push to.".into())),
        None => {
            args.push("--set-upstream".into());
            format!("refs/heads/{}", request.branch)
        }
    };
    args.extend(["--".into(), request.remote.clone(), refspec]);
    args.extend(tags.iter().map(|tag| format!("refs/tags/{tag}")));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    runtime.git(&args, path, "push", base).map(|_| ())
}

/// Pushes, then sends the same to the other remotes a push goes to, then
/// fetches. Only the first push's failure is this one's: after it, the
/// branch is pushed. Stopping ends all of it.
pub fn push_all(runtime: &GitRuntime, path: &Path, request: &PushRequest, base: &ExecOptions) -> Result<Pushed, GitError> {
    // A tag deleted since would fail the whole push.
    let mut tags = Vec::new();
    for tag in &request.tags {
        if has_tag(runtime, path, tag, base)? {
            tags.push(tag.clone());
        }
    }
    push_refs(runtime, path, request, &tags, base)?;
    let mut pushed = Pushed::default();
    let marked = push_remotes(runtime, path, base).unwrap_or_default();
    for (remote, _) in marked.into_iter().filter(|(name, is_on)| *is_on && *name != request.remote) {
        let remote_branch = request.remote_branch.clone().filter(|b| !b.is_empty()).unwrap_or_else(|| request.branch.clone());
        // Named in full, so the branch's upstream stays as it is. The
        // lease is for the first remote's branch.
        let other = PushRequest { remote: remote.clone(), remote_branch: Some(remote_branch), lease: None, ..request.clone() };
        match push_refs(runtime, path, &other, &tags, base) {
            Err(GitError::Stopped) => return Ok(pushed),
            result => pushed.others.push((remote, result.err())),
        }
    }
    pushed.fetch_failure = fetch_and_fast_forward(runtime, path, std::slice::from_ref(&request.remote), base).err();
    Ok(pushed)
}

/// The user's remotes, `origin` first, and whether a push also goes to
/// each. The ones added for a pull request's fork aren't theirs.
pub fn push_remotes(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<Vec<(String, bool)>, GitError> {
    let forks = marked_remotes(runtime, path, FORK_MARK, base).unwrap_or_default();
    // Marks that can't be read mark nothing.
    let marked = marked_remotes(runtime, path, PUSH_MARK, base).unwrap_or_default();
    let remotes = get_remotes(runtime, path, base)?.into_iter().filter(|r| !forks.contains(r));
    Ok(remotes.map(|r| (r.clone(), marked.contains(&r))).collect())
}

fn marked_remotes(runtime: &GitRuntime, path: &Path, mark: &str, base: &ExecOptions) -> Result<Vec<String>, GitError> {
    let mut options = base.clone();
    // 1: nothing matches.
    options.success_exit_codes = vec![0, 1];
    // Git lowercases a key's section and variable, not the name between.
    let suffix = format!(".{}", mark.to_lowercase());
    let pattern = format!(r"^remote\..+\{suffix}$");
    let output = runtime.git(&["config", "--local", "--null", "--type=bool", "--get-regexp", &pattern], path, "getMarkedRemotes", &options)?.stdout_text();
    Ok(output
        .split('\0')
        .filter_map(|entry| entry.split_once('\n'))
        .filter(|(_, value)| *value == "true")
        .filter_map(|(key, _)| key.strip_prefix("remote.")?.strip_suffix(&suffix).map(String::from))
        .collect())
}

/// Has a push also go to the remote `name`, or no longer.
pub fn set_push_destination(runtime: &GitRuntime, path: &Path, name: &str, is_on: bool, base: &ExecOptions) -> Result<(), GitError> {
    if !get_remotes(runtime, path, base)?.iter().any(|r| r == name) {
        return Err(GitError::Parse(format!("The remote {name} is no longer in this repository.")));
    }
    let key = format!("remote.{name}.{PUSH_MARK}");
    let mut options = base.clone();
    // 5: it wasn't set.
    options.success_exit_codes = if is_on { vec![0] } else { vec![0, 5] };
    let args: &[&str] = if is_on { &["config", "--local", &key, "true"] } else { &["config", "--local", "--unset-all", &key] };
    runtime.git(args, path, "setPushDestination", &options).map(|_| ())
}
