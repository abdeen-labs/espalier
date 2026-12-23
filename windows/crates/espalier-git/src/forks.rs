//! A fork's remotes: `origin` is the fork, `upstream` the repository it was
//! made from (ForkOperations.swift, RemoteOperations.swift).

use std::path::Path;

use crate::runner::{ExecOptions, GitRuntime};
use crate::{add_remote, get_remotes, remote_urls, set_remote_url, urls_match, GitError};

const UPSTREAM: &str = "upstream";

/// What there is of a fork's `upstream` remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpstreamRemote {
    Matches,
    Added,
    /// It has another repository's URL.
    Elsewhere(String),
}

/// Adds the `upstream` remote a fork needs, unless a remote already points
/// at its parent.
pub fn add_upstream_remote(runtime: &GitRuntime, path: &Path, parent_url: &str, base: &ExecOptions) -> Result<UpstreamRemote, GitError> {
    let remotes = remote_urls(runtime, path, base)?;
    if let Some((_, url)) = remotes.iter().find(|(name, _)| name == UPSTREAM) {
        return Ok(if urls_match(url, parent_url) { UpstreamRemote::Matches } else { UpstreamRemote::Elsewhere(url.clone()) });
    }
    add_remote(runtime, path, UPSTREAM, parent_url, base)?;
    Ok(UpstreamRemote::Added)
}

/// Gives `upstream` the parent's URL.
pub fn update_upstream_remote(runtime: &GitRuntime, path: &Path, parent_url: &str, base: &ExecOptions) -> Result<(), GitError> {
    set_remote_url(runtime, path, UPSTREAM, parent_url, base)
}

/// Whether forking can't rename `upstream` to `origin`: there's an `origin`
/// without a URL.
fn is_origin_in_the_way(runtime: &GitRuntime, path: &Path, default: &str, base: &ExecOptions) -> Result<bool, GitError> {
    Ok(default == UPSTREAM && get_remotes(runtime, path, base)?.iter().any(|n| n == "origin"))
}

fn default_remote(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<Option<(String, String)>, GitError> {
    let mut remotes = remote_urls(runtime, path, base)?;
    let at = remotes.iter().position(|(name, _)| name == "origin").unwrap_or(0);
    Ok((!remotes.is_empty()).then(|| remotes.swap_remove(at)))
}

/// Refuses what `convert_to_fork` would, before a fork is made.
pub fn check_can_fork(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<(), GitError> {
    if let Some((name, _)) = default_remote(runtime, path, base)? {
        if is_origin_in_the_way(runtime, path, &name, base)? {
            return Err(GitError::Parse("The origin remote has no URL. Give it a URL or remove it, then fork this repository again.".into()));
        }
    }
    Ok(())
}

/// Points the default remote at the fork, and `upstream` at the repository
/// it was made from. An `upstream` of yet another repository stays: its URL
/// is returned.
pub fn convert_to_fork(runtime: &GitRuntime, path: &Path, fork_url: &str, base: &ExecOptions) -> Result<Option<String>, GitError> {
    check_can_fork(runtime, path, base)?;
    let Some((name, original)) = default_remote(runtime, path, base)? else { return Ok(None) };
    if name == UPSTREAM {
        runtime.git(&["remote", "rename", UPSTREAM, "origin"], path, "renameRemote", base)?;
        let finish = || {
            add_remote(runtime, path, UPSTREAM, &original, base)?;
            set_remote_url(runtime, path, "origin", fork_url, base)
        };
        return finish().map(|()| None).map_err(|error| {
            GitError::Parse(format!(
                "The upstream remote is now named origin, but it still points at the original repository. Try forking again to finish. {error}"
            ))
        });
    }
    set_remote_url(runtime, path, &name, fork_url, base)?;
    let existing = remote_urls(runtime, path, base)?.into_iter().find(|(n, _)| n == UPSTREAM);
    match existing {
        Some((_, url)) => Ok((!urls_match(&url, &original)).then_some(url)),
        // One without a URL is given its own.
        None if get_remotes(runtime, path, base)?.iter().any(|n| n == UPSTREAM) => update_upstream_remote(runtime, path, &original, base).map(|()| None),
        None => add_remote(runtime, path, UPSTREAM, &original, base).map(|()| None),
    }
}
