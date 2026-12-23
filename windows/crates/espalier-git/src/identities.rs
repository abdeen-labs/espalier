//! The name and email a repository's commits get when they aren't git's
//! configured ones (CommitIdentityOverride.swift): they're given to the
//! commands that record or report an author as `GIT_AUTHOR_*` and
//! `GIT_COMMITTER_*`, so git's configuration is never written.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use crate::runner::ExecOptions;
use crate::GitError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdentitySource {
    Override { name: String, email: String },
    /// Why nothing can be committed.
    Unavailable(String),
}

/// The repositories that have an identity of their own, shared by every
/// copy of a runtime.
#[derive(Clone, Debug, Default)]
pub(crate) struct CommitIdentities(Arc<RwLock<Vec<Entry>>>);

#[derive(Debug)]
struct Entry {
    path: String,
    common_dir: Option<String>,
    identity: IdentitySource,
}

const VARIABLES: [&str; 4] = ["GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL"];

/// A path as Windows compares it.
fn key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// The git directory a repository's worktrees share, from its `.git`
/// folder or a linked worktree's `.git` file. A submodule has its own.
fn common_dir(path: &Path) -> Option<String> {
    let dot_git = path.join(".git");
    if dot_git.is_dir() {
        return Some(key(&dot_git));
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let own = path.join(text.strip_prefix("gitdir:")?.trim());
    let worktrees = own.parent().filter(|p| p.file_name().is_some_and(|n| n == "worktrees"));
    Some(key(worktrees.and_then(Path::parent).unwrap_or(&own)))
}

impl CommitIdentities {
    pub(crate) fn set(&self, identities: Vec<(PathBuf, IdentitySource)>) {
        let entries = identities.into_iter().map(|(path, identity)| Entry { path: key(&path), common_dir: common_dir(&path), identity }).collect();
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = entries;
    }

    fn of(&self, path: &Path) -> Option<IdentitySource> {
        let entries = self.0.read().unwrap_or_else(|e| e.into_inner());
        if entries.is_empty() {
            return None;
        }
        let wanted = key(path);
        let entry = entries.iter().find(|e| e.path == wanted).or_else(|| {
            let common = common_dir(path)?;
            entries.iter().find(|e| e.common_dir.as_ref() == Some(&common))
        });
        entry.map(|e| e.identity.clone())
    }

    /// The variables `args` run with in `cwd`. Fails when the command needs
    /// an identity and the repository's can't be used.
    pub(crate) fn environment(&self, args: &[&str], cwd: &Path, options: &ExecOptions) -> Result<Vec<(&'static str, String)>, GitError> {
        if VARIABLES.iter().all(|v| options.env.contains_key(*v)) || !uses_identity(args) {
            return Ok(Vec::new());
        }
        match self.of(cwd) {
            None => Ok(Vec::new()),
            Some(IdentitySource::Override { name, email }) => Ok(VARIABLES.into_iter().zip([name.clone(), email.clone(), name, email]).collect()),
            Some(IdentitySource::Unavailable(message)) => Err(GitError::Parse(message)),
        }
    }
}

const IDENTITY_FREE: [&str; 59] = [
    "add", "apply", "blame", "branch", "cat-file", "check-attr", "check-ignore", "checkout", "checkout-index", "clean", "clone", "commit-graph",
    "config", "count-objects", "credential", "describe", "diff", "diff-files", "diff-index", "diff-tree", "fetch", "fmt-merge-msg", "for-each-ref",
    "format-patch", "gc", "hash-object", "hook", "init", "interpret-trailers", "lfs", "log", "ls-files", "ls-remote", "ls-tree", "merge-base",
    "merge-tree", "mktree", "mv", "name-rev", "push", "read-tree", "reflog", "remote", "reset", "restore", "rev-list", "rev-parse", "rm", "shortlog",
    "show", "show-ref", "status", "stripspace", "submodule", "switch", "symbolic-ref", "update-index", "update-ref", "version",
];

/// Whether a command records or reports who made something. One that isn't
/// known does.
fn uses_identity(args: &[&str]) -> bool {
    let mut rest = args.iter().copied();
    let command = loop {
        match rest.next() {
            None => return false,
            Some("-c" | "-C" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env") => {
                rest.next();
            }
            Some(option) if option.starts_with('-') => {}
            Some(command) => break command,
        }
    };
    if IDENTITY_FREE.contains(&command) || matches!(command, "worktree" | "write-tree") {
        return false;
    }
    let mut parameters = rest;
    match command {
        // Leaving a stopped operation makes no commit.
        "merge" | "rebase" | "cherry-pick" | "revert" | "am" => !parameters.any(|p| p == "--abort" || p == "--quit"),
        // Only saving a stash makes commits.
        "stash" => !matches!(parameters.next(), Some("apply" | "branch" | "clear" | "drop" | "list" | "pop" | "show")),
        "tag" => !parameters.any(|p| matches!(p, "-d" | "--delete" | "-l" | "--list")),
        _ => true,
    }
}
