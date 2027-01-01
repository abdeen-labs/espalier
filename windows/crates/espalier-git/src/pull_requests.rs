// A pull request's branch and changes (EspalierCore's PullRequestOperations
// and PullRequestPreviewModel, GitKit's GitForkRemote).

use std::path::Path;

use crate::branching::create_branch_tracking;
use crate::changes::{get_changed_files_between, Changeset};
use crate::repository::urls_match;
use crate::sync::fetch;
use crate::{ExecOptions, GitError, GitRuntime};

/// The prefix of the remotes Espalier adds for forks, and the variable that
/// marks one as its own.
pub const FORK_REMOTE_PREFIX: &str = "espalier-";
pub(crate) const FORK_MARK: &str = "espalierFork";

/// The branch a pull request is from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestHead {
    pub number: u64,
    pub owner: String,
    pub clone_url: String,
    pub branch: String,
}

/// Where a branch is pushed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchUpstream {
    pub branch: String,
    pub remote: String,
    pub remote_branch: String,
    /// Whether the remote's branch is gone.
    pub is_gone: bool,
}

/// The upstreams of the branches that have one on a remote.
pub fn branch_upstreams(runtime: &GitRuntime, path: &Path, branches: &[&str], base: &ExecOptions) -> Result<Vec<BranchUpstream>, GitError> {
    if branches.is_empty() {
        return Ok(Vec::new());
    }
    let references: Vec<String> = branches.iter().map(|b| format!("refs/heads/{b}")).collect();
    let mut args = vec!["for-each-ref", "--format=%(refname)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream:track)"];
    args.extend(references.iter().map(String::as_str));
    let output = runtime.git(&args, path, "getBranchUpstreams", base)?.stdout_text();
    let upstreams = output.lines().filter_map(|line| {
        let mut fields = line.trim_end_matches('\r').split('\0');
        // A pattern also matches the branches in a folder of its name.
        let branch = fields.next()?.strip_prefix("refs/heads/").filter(|b| branches.contains(b))?;
        let (remote, reference, track) = (fields.next()?, fields.next()?, fields.next()?);
        // "." is this repository itself.
        let remote_branch = reference.strip_prefix("refs/heads/").filter(|b| !b.is_empty() && !remote.is_empty() && remote != ".")?;
        Some(BranchUpstream { branch: branch.into(), remote: remote.into(), remote_branch: remote_branch.into(), is_gone: track == "[gone]" })
    });
    Ok(upstreams.collect())
}

/// Each remote's name and URL.
pub fn remote_urls(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<Vec<(String, String)>, GitError> {
    let mut options = base.clone();
    // 1 says there are none.
    options.success_exit_codes = vec![0, 1];
    let output = runtime.git(&["config", "-z", "--get-regexp", r"^remote\..*\.url$"], path, "getRemotes", &options)?;
    let mut remotes: Vec<(String, String)> = Vec::new();
    for entry in output.stdout_text().split('\0') {
        let Some((key, url)) = entry.split_once('\n') else { continue };
        let Some(name) = key.strip_prefix("remote.").and_then(|k| k.strip_suffix(".url")) else { continue };
        // A remote with several URLs is fetched from its first.
        if !remotes.iter().any(|(n, _)| n == name) {
            remotes.push((name.into(), url.into()));
        }
    }
    Ok(remotes)
}

/// Whether Espalier added this remote for a pull request's fork.
pub fn is_fork_remote_marked(runtime: &GitRuntime, path: &Path, name: &str, base: &ExecOptions) -> bool {
    let key = format!("remote.{name}.{FORK_MARK}");
    runtime.git(&["config", "--local", "--type=bool", "--get", &key], path, "getForkRemoteNames", base).is_ok_and(|o| o.stdout_text().trim() == "true")
}

/// Removes the fork remotes Espalier added that nothing uses: no open pull
/// request comes from one, and no branch tracks it. `open` are the clone
/// URLs of the open pull requests' repositories. Gives how many went.
pub fn prune_fork_remotes(runtime: &GitRuntime, path: &Path, open: &[String], base: &ExecOptions) -> Result<usize, GitError> {
    let mut candidates: Vec<String> = Vec::new();
    for (name, url) in remote_urls(runtime, path, base)? {
        if !open.contains(&url) && is_fork_remote_marked(runtime, path, &name, base) {
            candidates.push(name);
        }
    }
    if candidates.is_empty() {
        return Ok(0);
    }
    let tracked = runtime.git(&["for-each-ref", "--format=%(upstream:remotename)", "refs/heads"], path, "getBranches", base)?.stdout_text();
    candidates.retain(|name| !tracked.lines().any(|t| t == name));
    for name in &candidates {
        runtime.git(&["remote", "remove", "--", name], path, "removeRemote", base)?;
    }
    Ok(candidates.len())
}

fn not_found(branch: &str, remote: Option<&str>) -> GitError {
    let on = remote.map(|r| format!(" on {r}")).unwrap_or_default();
    GitError::Parse(format!("Couldn't find the branch {branch}{on}. The pull request's author may have deleted the branch or the fork."))
}

/// The full ref of the branch to check out for a pull request: the local
/// one tracking it, its remote's, or a new `pr/<number>` tracking a fork's,
/// whose own name is often another branch here. A fork's remote is added,
/// and the branch fetched, when they aren't here yet. Nothing is checked
/// out. `default_remote` is the repository's own.
pub fn pull_request_branch(
    runtime: &GitRuntime,
    path: &Path,
    pull: &PullRequestHead,
    default_remote: Option<&str>,
    base: &ExecOptions,
) -> Result<String, GitError> {
    let known = remote_urls(runtime, path, base)?.into_iter().find(|(_, url)| urls_match(url, &pull.clone_url));
    let remote = match known {
        Some((name, _)) => name,
        None => {
            let name = format!("{FORK_REMOTE_PREFIX}{}", pull.owner);
            runtime.git(&["remote", "add", "--", &name, &pull.clone_url], path, "addRemote", base)?;
            let key = format!("remote.{name}.{FORK_MARK}");
            runtime.git(&["config", "--local", &key, "true"], path, "markForkRemote", base)?;
            name
        }
    };
    let remote_ref = format!("refs/remotes/{remote}/{}", pull.branch);
    let local = runtime.git(&["for-each-ref", "--format=%(refname)%00%(upstream)", "refs/heads"], path, "getBranches", base)?;
    let tracks = |line: &str| line.split_once('\0').filter(|(_, upstream)| *upstream == remote_ref).map(|(name, _)| name.to_string());
    if let Some(existing) = local.stdout_text().lines().find_map(tracks) {
        return Ok(existing);
    }
    if !exists(runtime, path, &remote_ref, base)? {
        fetch(runtime, path, &remote, base)?;
        if !exists(runtime, path, &remote_ref, base)? {
            return Err(not_found(&pull.branch, Some(&remote)));
        }
    }
    if Some(remote.as_str()) == default_remote || remote == "upstream" {
        return Ok(remote_ref);
    }
    let name = format!("pr/{}", pull.number);
    create_branch_tracking(runtime, path, &name, &remote_ref, base)?;
    Ok(format!("refs/heads/{name}"))
}

/// The full ref of the branch named `name`: the local one, else the first
/// remote's, origin before the others.
pub fn branch_named(runtime: &GitRuntime, path: &Path, name: &str, base: &ExecOptions) -> Result<Option<String>, GitError> {
    let mut references = vec![format!("refs/heads/{name}")];
    let mut remotes: Vec<String> = remote_urls(runtime, path, base)?.into_iter().map(|(remote, _)| remote).collect();
    remotes.sort_by_key(|remote| remote != "origin");
    references.extend(remotes.iter().map(|remote| format!("refs/remotes/{remote}/{name}")));
    for reference in references {
        if exists(runtime, path, &reference, base)? {
            return Ok(Some(reference));
        }
    }
    Ok(None)
}

fn exists(runtime: &GitRuntime, path: &Path, reference: &str, base: &ExecOptions) -> Result<bool, GitError> {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    Ok(runtime.git(&["show-ref", "--verify", "--quiet", reference], path, "refExists", &options)?.exit_code == 0)
}

/// The changes a branch would bring in, from its merge base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RangeChanges {
    pub base: String,
    pub head: String,
    pub files: Changeset,
}

/// A pull request's changes since it left its base, when both commits are
/// here; None when one isn't. `bases` are the base branch's refs and SHA,
/// the first that's here used.
pub fn pull_request_changes(
    runtime: &GitRuntime,
    path: &Path,
    head: &str,
    bases: &[String],
    options: &ExecOptions,
) -> Result<Option<RangeChanges>, GitError> {
    let mut quiet = options.clone();
    quiet.success_exit_codes = vec![0, 1, 128];
    let commit = |rev: &str| -> Result<Option<String>, GitError> {
        let spec = format!("{rev}^{{commit}}");
        let output = runtime.git(&["rev-parse", "--verify", "--quiet", "--end-of-options", &spec], path, "resolveCommit", &quiet)?;
        Ok((output.exit_code == 0).then(|| output.stdout_text().trim().to_string()).filter(|s| !s.is_empty()))
    };
    let Some(head) = commit(head)? else { return Ok(None) };
    for base in bases {
        let Some(base) = commit(base)? else { continue };
        let merged = runtime.git(&["merge-base", &base, &head], path, "getMergeBase", &quiet)?;
        if merged.exit_code != 0 {
            return Ok(None);
        }
        let base = merged.stdout_text().trim().to_string();
        let files = get_changed_files_between(runtime, path, &base, &head)?;
        return Ok(Some(RangeChanges { base, head, files }));
    }
    Ok(None)
}
