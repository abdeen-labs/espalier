// What Home reads of a worktree and does in one, whichever repository is
// open: a snapshot of its status, pushing its branch, and cleaning up a
// merged branch. Ported from EspalierCore's WorktreeStatusSnapshot,
// WorkOperations and WorkCleanUp.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::branching::checkout_target;
use crate::worktrees::same_folder;
use crate::{
    get_commits, get_remotes, get_status, git_dir, in_progress, is_conflicted, list_worktrees, push_all, PushRequest, Pushed, remove_worktree, split_upstream,
    AppFileStatusKind, CheckoutTarget, ExecOptions, GitError, GitRuntime, InProgress, Worktree,
};

/// How many changed files, and commits to push, a snapshot names.
const SAMPLE_LIMIT: usize = 3;

/// What a status tells of a worktree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeSnapshot {
    pub tip: Option<String>,
    /// None when HEAD is detached.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead_behind: Option<(u32, u32)>,
    pub changed_files: usize,
    pub conflicted_files: usize,
    /// "Merge", "Rebase", "Cherry-pick" or "Revert", when one stopped.
    pub operation: Option<&'static str>,
    /// The same for the same files in the same state; empty with none.
    pub fingerprint: String,
    /// The latest of the changed files' times and HEAD's last move.
    pub last_changed: Option<SystemTime>,
    /// A few of the changed files, those with conflicts first.
    pub sample: Vec<(String, AppFileStatusKind)>,
    /// The subjects of the newest commits to push.
    pub unpushed: Vec<String>,
}

/// Reads the worktree at `path`. None when there's no repository there.
pub fn snapshot_worktree(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<Option<WorktreeSnapshot>, GitError> {
    let Some(status) = get_status(runtime, path, true)? else { return Ok(None) };
    let git_dir = git_dir(runtime, path, base)?;
    let mut last_changed = modified(&git_dir.join("logs").join("HEAD"));
    let mut hash = Fingerprint::default();
    for file in &status.files {
        hash.add(format!("{:?}\0{}\0{}\0", file.status, file.old_path.as_deref().unwrap_or(""), file.path).as_bytes());
        // A deleted file has no attributes.
        let Ok(attributes) = path.join(&file.path).symlink_metadata() else {
            hash.add(&[0]);
            continue;
        };
        hash.add(&[1]);
        hash.add(&attributes.len().to_le_bytes());
        if let Ok(time) = attributes.modified() {
            let since = time.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            hash.add(&since.to_le_bytes());
            last_changed = last_changed.max(Some(time));
        }
    }
    let (conflicted, others): (Vec<_>, Vec<_>) = status.files.iter().partition(|f| is_conflicted(f));
    let sample = conflicted.iter().chain(&others).take(SAMPLE_LIMIT).map(|f| (f.path.clone(), f.status.kind())).collect();
    let ahead = status.ahead_behind.map_or(0, |(ahead, _)| ahead);
    // The names of the commits are a nicety: without them the count stays.
    let unpushed = match &status.current_upstream_branch {
        Some(upstream) if ahead > 0 => {
            let range = format!("refs/remotes/{upstream}..HEAD");
            get_commits(runtime, path, Some(&range), Some(SAMPLE_LIMIT), None, &[]).map_or_else(|_| Vec::new(), |c| c.into_iter().map(|c| c.summary).collect())
        }
        _ => Vec::new(),
    };
    Ok(Some(WorktreeSnapshot {
        fingerprint: if status.files.is_empty() { String::new() } else { hash.finish() },
        tip: status.current_tip,
        branch: status.current_branch,
        upstream: status.current_upstream_branch,
        ahead_behind: status.ahead_behind,
        changed_files: status.files.len(),
        conflicted_files: conflicted.len(),
        operation: in_progress(&git_dir).as_ref().map(InProgress::name),
        last_changed,
        sample,
        unpushed,
    }))
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.symlink_metadata().and_then(|m| m.modified()).ok()
}

/// FNV-1a at 128 bits. Saved between launches, so it can't be the standard
/// library's hasher, which may change.
struct Fingerprint(u128);

impl Default for Fingerprint {
    fn default() -> Self {
        Self(0x6c62272e07bb014262b821756295c58d)
    }
}

impl Fingerprint {
    fn add(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u128::from(*byte)).wrapping_mul(0x0000000001000000000000000000013b);
        }
    }
    fn finish(&self) -> String {
        format!("{:032x}", self.0)
    }
}

/// What pushing a worktree's branch would push.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushTarget {
    pub branch: String,
    pub remote: String,
    pub remote_branch: String,
    /// None when the upstream isn't known here.
    pub ahead_behind: Option<(u32, u32)>,
}

/// Why a worktree's branch can't be pushed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PushRefusal {
    NotAWorktree(PathBuf),
    FolderMissing(String),
    Detached(String),
    Unborn(String),
    NoUpstream(String),
    RemoteGone { branch: String, remote: String },
}

impl PushRefusal {
    pub fn message(&self) -> String {
        match self {
            PushRefusal::NotAWorktree(path) => format!("{} isn't a worktree of this repository.", path.display()),
            PushRefusal::FolderMissing(name) => format!("The folder for the worktree {name} no longer exists."),
            PushRefusal::Detached(name) => format!("The worktree {name} is on a detached HEAD, not a branch."),
            PushRefusal::Unborn(branch) => format!("{branch} has no commits yet."),
            PushRefusal::NoUpstream(branch) => format!("{branch} isn't published yet, so there's nowhere to push it. Publish it first."),
            PushRefusal::RemoteGone { branch, remote } => format!("The remote {remote} that {branch} tracks is no longer in this repository."),
        }
    }

    pub fn branch(&self) -> Option<&str> {
        match self {
            PushRefusal::Unborn(branch) | PushRefusal::NoUpstream(branch) | PushRefusal::RemoteGone { branch, .. } => Some(branch),
            _ => None,
        }
    }
}

/// What the branch of the worktree at `path` pushes, and where.
pub fn push_target(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<Result<PushTarget, PushRefusal>, GitError> {
    if !path.exists() {
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        return Ok(Err(PushRefusal::FolderMissing(name)));
    }
    let worktrees = list_worktrees(runtime, path, base)?;
    let Some(worktree) = worktrees.iter().find(|w| same_folder(&w.path, path)) else {
        return Ok(Err(PushRefusal::NotAWorktree(path.into())));
    };
    let Some(reference) = worktree.branch.as_deref() else {
        return Ok(Err(PushRefusal::Detached(worktree.name())));
    };
    let branch = worktree.branch_name().unwrap_or(reference).to_string();
    if resolve(runtime, path, reference, base)?.is_none() {
        return Ok(Err(PushRefusal::Unborn(branch)));
    }
    // The configured remote and branch, which a slash in either can't blur.
    let format = "--format=%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream)";
    let fields = runtime.git(&["for-each-ref", format, reference], path, "getUpstream", base)?.stdout_text();
    let fields: Vec<&str> = fields.trim_end_matches(['\r', '\n']).split('\0').collect();
    let (remote, remote_ref, tracking) = match fields[..] {
        [remote, remote_ref, tracking] => (remote, remote_ref, tracking),
        _ => ("", "", ""),
    };
    let Some(remote_branch) = remote_ref.strip_prefix("refs/heads/").filter(|b| !b.is_empty() && !remote.is_empty()) else {
        return Ok(Err(match configured_remote(runtime, path, &branch, base)? {
            Some(remote) => PushRefusal::RemoteGone { branch, remote },
            None => PushRefusal::NoUpstream(branch),
        }));
    };
    if !get_remotes(runtime, path, base)?.iter().any(|r| r == remote) {
        return Ok(Err(PushRefusal::RemoteGone { branch, remote: remote.into() }));
    }
    let ahead_behind = match resolve(runtime, path, tracking, base)? {
        Some(_) => Some(crate::ahead_behind(runtime, path, reference, tracking, base)?),
        None => None,
    };
    // ahead_behind answers (theirs, ours): what the upstream has, then the
    // branch.
    let ahead_behind = ahead_behind.map(|(behind, ahead)| (ahead, behind));
    Ok(Ok(PushTarget { branch, remote: remote.into(), remote_branch: remote_branch.into(), ahead_behind }))
}

/// Pushes what `push_target` says, reading it again first, with the
/// repository's `tags` waiting to be pushed.
pub fn push_worktree(runtime: &GitRuntime, path: &Path, tags: &[String], base: &ExecOptions) -> Result<(PushTarget, Pushed), GitError> {
    let target = push_target(runtime, path, base)?.map_err(|refusal| GitError::Parse(refusal.message()))?;
    let request = PushRequest {
        remote: target.remote.clone(),
        branch: target.branch.clone(),
        remote_branch: Some(target.remote_branch.clone()),
        tags: tags.to_vec(),
        ..Default::default()
    };
    let pushed = push_all(runtime, path, &request, base)?;
    Ok((target, pushed))
}

/// The remote `branch` is set to follow, whether or not it's still there.
fn configured_remote(runtime: &GitRuntime, path: &Path, branch: &str, base: &ExecOptions) -> Result<Option<String>, GitError> {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    let output = runtime.git(&["config", "--get", &format!("branch.{branch}.remote")], path, "getConfigValue", &options)?;
    Ok(Some(output.stdout_text().trim().to_string()).filter(|r| !r.is_empty()))
}

/// The commit a full ref names, or None without one.
fn resolve(runtime: &GitRuntime, path: &Path, reference: &str, base: &ExecOptions) -> Result<Option<String>, GitError> {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    let output = runtime.git(&["rev-parse", "--verify", "--quiet", &format!("{reference}^{{commit}}")], path, "resolveRef", &options)?;
    Ok(Some(output.stdout_text().trim().to_string()).filter(|sha| output.exit_code == 0 && !sha.is_empty()))
}

/// A merged branch to clean up: the worktree it's checked out in, and the
/// commit its pull request merged at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanUpRequest {
    pub worktree: PathBuf,
    pub branch: String,
    pub merged_commit: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanUpKind {
    /// A linked worktree goes, with its folder.
    Linked,
    /// A linked worktree whose folder is already gone.
    MissingLinked,
    /// The main worktree checks out the default branch.
    Main,
}

/// What cleaning up does, once every check has passed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanUpPlan {
    pub kind: CleanUpKind,
    pub worktree: Worktree,
    pub main: PathBuf,
    pub branch: String,
    pub default_branch: CheckoutTarget,
}

/// Checks that the branch can be cleaned up, and says how. A refusal is an
/// error with its sentence; nothing is changed.
pub fn plan_clean_up(runtime: &GitRuntime, path: &Path, request: &CleanUpRequest, base: &ExecOptions) -> Result<CleanUpPlan, GitError> {
    let refuse = |message: String| Err(GitError::Parse(message));
    let branch = request.branch.as_str();
    let worktrees = list_worktrees(runtime, path, base)?;
    let Some(entry) = worktrees.iter().find(|w| same_folder(&w.path, &request.worktree)) else {
        return refuse(format!("{} isn't a worktree of this repository.", request.worktree.display()));
    };
    let Some(main) = worktrees.iter().find(|w| w.is_main) else {
        return refuse("Couldn't find the main worktree.".into());
    };
    if !main.path.exists() {
        return refuse("The main worktree's folder no longer exists, so nothing was removed.".into());
    }
    let name = entry.name();
    if entry.is_locked {
        return refuse(format!("The worktree {name} is locked, so it can't be removed."));
    }
    let reference = format!("refs/heads/{branch}");
    if entry.branch.as_deref() != Some(&reference) {
        return refuse(format!("The worktree {name} is no longer on {branch}, so nothing was removed."));
    }
    let Some(tip) = resolve(runtime, &main.path, &reference, base)? else {
        return refuse(format!("The branch {branch} no longer exists."));
    };
    if !tip.eq_ignore_ascii_case(&request.merged_commit) {
        return refuse(format!("{branch} changed since its pull request was merged, so nothing was removed."));
    }
    let holds = |w: &&Worktree, reference: &str| w.branch.as_deref() == Some(reference);
    if let Some(other) = worktrees.iter().find(|w| holds(w, &reference) && !same_folder(&w.path, &entry.path)) {
        return refuse(format!("{branch} is also checked out in the worktree {}, so nothing was removed.", other.name()));
    }
    let is_missing = entry.is_missing();
    if !is_missing {
        if let Some(operation) = in_progress(&git_dir(runtime, &entry.path, base)?) {
            return refuse(format!("Finish or abort the {} first.", operation.name().to_lowercase()));
        }
        let Some(status) = get_status(runtime, &entry.path, true)? else {
            return refuse(format!("{} isn't a worktree of this repository.", entry.path.display()));
        };
        if !status.files.is_empty() {
            return refuse(format!("The worktree {name} has changes, so nothing was removed. Commit or discard them first."));
        }
    }
    let Some(default_branch) = default_branch(runtime, &main.path, base)? else {
        return refuse("Espalier couldn't find the repository's default branch, so nothing was removed.".into());
    };
    let default_name = default_branch.local_name();
    if default_name == branch {
        return refuse(format!("{branch} is the repository's default branch, so it can't be cleaned up."));
    }
    let kind = if entry.is_main {
        // Git won't check out a branch another worktree has.
        if let Some(holder) = worktrees.iter().find(|w| holds(w, &format!("refs/heads/{default_name}"))) {
            return refuse(format!("{default_name} is checked out in the worktree {}, so the main worktree can't switch to it.", holder.name()));
        }
        CleanUpKind::Main
    } else if is_missing {
        CleanUpKind::MissingLinked
    } else {
        CleanUpKind::Linked
    };
    Ok(CleanUpPlan { kind, worktree: entry.clone(), main: main.path.clone(), branch: branch.into(), default_branch })
}

/// How a clean-up ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CleanUpOutcome {
    /// The worktree is gone; the main one is at this folder.
    RemovedWorktree(PathBuf),
    CheckedOut(String),
    /// What was agreed to isn't what would happen now: ask again.
    AskAgain(Box<CleanUpPlan>),
}

/// Cleans up what the user agreed to as `confirmed`, checking everything
/// again first. The branch on the remote stays.
pub fn clean_up(runtime: &GitRuntime, path: &Path, request: &CleanUpRequest, confirmed: CleanUpKind, base: &ExecOptions) -> Result<CleanUpOutcome, GitError> {
    let plan = plan_clean_up(runtime, path, request, base)?;
    // Agreeing to delete a worktree covers one whose folder went meanwhile,
    // but not the reverse.
    let is_confirmed = plan.kind == confirmed || (plan.kind == CleanUpKind::MissingLinked && confirmed == CleanUpKind::Linked);
    if !is_confirmed {
        return Ok(CleanUpOutcome::AskAgain(Box::new(plan)));
    }
    let outcome = if plan.kind == CleanUpKind::Main {
        checkout_target(runtime, &plan.main, &plan.default_branch, base)?;
        CleanUpOutcome::CheckedOut(plan.default_branch.local_name().into())
    } else {
        remove_worktree(runtime, &plan.main, &plan.worktree.path, false, plan.kind == CleanUpKind::MissingLinked, base)?;
        CleanUpOutcome::RemovedWorktree(plan.main.clone())
    };
    runtime.git(&["branch", "-D", "--", &plan.branch], &plan.main, "deleteLocalBranch", base)?;
    Ok(outcome)
}

/// The default branch: the first remote's HEAD, else `init.defaultBranch`,
/// else `main`; the local branch of that name, else the remote's.
fn default_branch(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<Option<CheckoutTarget>, GitError> {
    let remotes = get_remotes(runtime, path, base)?;
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1, 128];
    let remote_head = match remotes.first() {
        Some(remote) => {
            let output = runtime.git(&["symbolic-ref", "--quiet", &format!("refs/remotes/{remote}/HEAD")], path, "getRemoteHEAD", &options)?;
            output.stdout_text().trim().strip_prefix("refs/remotes/").map(|full| split_upstream(full, &remotes))
        }
        None => None,
    };
    let name = match &remote_head {
        Some((_, name)) => name.clone(),
        None => {
            let set = runtime.git(&["config", "--get", "init.defaultBranch"], path, "getDefaultBranch", &options)?.stdout_text();
            Some(set.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "main".into())
        }
    };
    if resolve(runtime, path, &format!("refs/heads/{name}"), base)?.is_some() {
        return Ok(Some(CheckoutTarget::Local(name)));
    }
    let Some((remote, name)) = remote_head else { return Ok(None) };
    let remote_name = format!("{remote}/{name}");
    let exists = resolve(runtime, path, &format!("refs/remotes/{remote_name}"), base)?.is_some();
    Ok(exists.then_some(CheckoutTarget::Remote { remote_name, name }))
}
