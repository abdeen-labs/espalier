// A repository's worktrees: listing, adding, deleting and renaming them.
// Ported from GitKit's GitWorktree and EspalierCore's WorktreeOperations.

use std::path::{Path, PathBuf};

use crate::{ExecOptions, GitError, GitRuntime};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub head: String,
    /// The full ref checked out, such as `refs/heads/main`; None when HEAD
    /// is detached.
    pub branch: Option<String>,
    pub is_main: bool,
    pub is_locked: bool,
}

impl Worktree {
    pub fn name(&self) -> String {
        self.path.file_name().map_or_else(|| self.path.display().to_string(), |n| n.to_string_lossy().into_owned())
    }

    pub fn branch_name(&self) -> Option<&str> {
        self.branch.as_deref().map(|b| b.strip_prefix("refs/heads/").unwrap_or(b))
    }

    /// The main worktree, and a locked one, stay as they are.
    pub fn can_change(&self) -> bool {
        !self.is_main && !self.is_locked
    }

    /// Whether its folder is gone. A locked one may only be on a drive that
    /// isn't connected.
    pub fn is_missing(&self) -> bool {
        self.can_change() && !exists(&self.path)
    }
}

/// Whether anything is at `path`, a broken link included.
fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Whether two paths name the same folder.
pub fn same_folder(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    plain(a) == plain(b) || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Parses `git worktree list --porcelain -z`: blocks end with an empty
/// field, and the first is the main worktree.
fn parse_worktrees(output: &str) -> Vec<Worktree> {
    let mut worktrees: Vec<Worktree> = Vec::new();
    for field in output.split('\0') {
        if let Some(path) = field.strip_prefix("worktree ") {
            let path = if cfg!(windows) { path.replace('/', "\\") } else { path.to_string() };
            let is_main = worktrees.is_empty();
            worktrees.push(Worktree { path: path.into(), head: String::new(), branch: None, is_main, is_locked: false });
        } else if let Some(worktree) = worktrees.last_mut() {
            if let Some(head) = field.strip_prefix("HEAD ") {
                worktree.head = head.into();
            } else if let Some(branch) = field.strip_prefix("branch ") {
                worktree.branch = Some(branch.into());
            } else if field == "locked" || field.starts_with("locked ") {
                worktree.is_locked = true;
            }
        }
    }
    worktrees
}

pub fn list_worktrees(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<Vec<Worktree>, GitError> {
    let output = runtime.git(&["worktree", "list", "--porcelain", "-z"], path, "listWorktrees", base)?;
    Ok(parse_worktrees(&output.stdout_text()))
}

/// The branch a new worktree has checked out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeBranch {
    Existing(String),
    /// A new local branch that tracks `remote_name`, such as `origin/topic`.
    Remote { remote_name: String, name: String },
    New(String),
}

impl WorktreeBranch {
    /// What a typed name means: a local branch, a remote's by its full or
    /// its short name, or a new one. `locals` are names with their upstream
    /// (`origin/main`); `remotes` are full names with the part after the
    /// remote. A short name two remotes have is a new branch's.
    pub fn resolve(name: &str, locals: &[(String, Option<String>)], remotes: &[(String, String)]) -> Self {
        if locals.iter().any(|(n, _)| n == name) {
            return Self::Existing(name.into());
        }
        // A remote branch that a local one tracks is that local one.
        let tracking: Vec<_> = locals.iter().filter(|(_, upstream)| upstream.as_deref() == Some(name)).collect();
        let same_name = tracking.iter().find(|(n, _)| remotes.iter().any(|(full, short)| full == name && short == n));
        if let Some((local, _)) = same_name.or(tracking.first()) {
            return Self::Existing(local.clone());
        }
        let remote = |(full, short): &(String, String)| Self::Remote { remote_name: full.clone(), name: short.clone() };
        if let Some(found) = remotes.iter().find(|(full, _)| full == name) {
            return remote(found);
        }
        let mut short = remotes.iter().filter(|(_, short)| short == name);
        match (short.next(), short.next()) {
            (Some(found), None) => remote(found),
            _ => Self::New(name.into()),
        }
    }

    /// The local branch the worktree ends up on.
    pub fn local_name(&self) -> &str {
        match self {
            Self::Existing(name) | Self::New(name) | Self::Remote { name, .. } => name,
        }
    }
}

/// Adds a worktree at `target`, a full path, and returns it as git lists it.
pub fn add_worktree(runtime: &GitRuntime, path: &Path, target: &Path, branch: &WorktreeBranch, base: &ExecOptions) -> Result<Worktree, GitError> {
    if !target.is_absolute() {
        return Err(GitError::Parse("Choose the folder for the worktree by its full path.".into()));
    }
    let folder = target.to_string_lossy();
    let start;
    let mut args = vec!["worktree", "add"];
    match branch {
        WorktreeBranch::Existing(name) => args.extend(["--", &folder, name.as_str()]),
        WorktreeBranch::New(name) => args.extend(["-b", name.as_str(), "--", &folder]),
        WorktreeBranch::Remote { remote_name, name } => {
            start = format!("refs/remotes/{remote_name}");
            args.extend(["-b", name.as_str(), "--", &folder, &start]);
        }
    }
    runtime.git(&args, path, "addWorktree", base)?;
    list_worktrees(runtime, path, base)?
        .into_iter()
        .find(|w| same_folder(&w.path, target))
        .ok_or_else(|| GitError::Parse("Failed to find the newly created worktree.".into()))
}

/// The worktree at `target` as it is now, unless it has to stay as it is,
/// and the main worktree's folder.
fn changeable(runtime: &GitRuntime, path: &Path, target: &Path, verb: &str, base: &ExecOptions) -> Result<(Worktree, PathBuf), GitError> {
    let worktrees = list_worktrees(runtime, path, base)?;
    let main = worktrees.iter().find(|w| w.is_main).map(|w| w.path.clone());
    let main = main.ok_or_else(|| GitError::Parse("Couldn't find the main worktree.".into()))?;
    let found = worktrees.into_iter().find(|w| same_folder(&w.path, target));
    let found = found.ok_or_else(|| GitError::Parse(format!("{} isn't a worktree of this repository.", target.display())))?;
    if found.is_main {
        return Err(GitError::Parse(format!("The main worktree can't be {verb}.")));
    }
    if found.is_locked {
        return Err(GitError::Parse(format!("The worktree {} is locked, so it can't be {verb}.", found.name())));
    }
    Ok((found, main))
}

/// Deletes a worktree and its folder. Git refuses one with changes unless
/// `force`. With `is_missing` it was confirmed as one whose folder is gone,
/// so a folder that came back is left in place. Returns the main worktree's
/// folder.
pub fn remove_worktree(runtime: &GitRuntime, path: &Path, target: &Path, force: bool, is_missing: bool, base: &ExecOptions) -> Result<PathBuf, GitError> {
    let (worktree, main) = changeable(runtime, path, target, "deleted", base)?;
    if is_missing && exists(&worktree.path) {
        return Err(GitError::Parse(format!("The worktree {} is available again, so it was left in place.", worktree.name())));
    }
    let folder = worktree.path.to_string_lossy();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&folder);
    // From the main worktree: Windows won't delete a folder a process is in.
    runtime.git(&args, &main, "removeWorktree", base)?;
    Ok(main)
}

/// Gives a worktree's folder another name, and returns its new path.
pub fn rename_worktree(runtime: &GitRuntime, path: &Path, target: &Path, name: &str, base: &ExecOptions) -> Result<PathBuf, GitError> {
    if name.trim().is_empty() {
        return Err(GitError::Parse("Enter a name for the worktree.".into()));
    }
    if name.contains(['/', '\\']) {
        return Err(GitError::Parse("Worktree names can't contain “/” or “\\”.".into()));
    }
    let (worktree, main) = changeable(runtime, path, target, "renamed or moved", base)?;
    let destination = worktree.path.with_file_name(name);
    if destination == worktree.path {
        return Ok(destination);
    }
    if exists(&destination) {
        return Err(GitError::Parse(format!("There's already a file or folder at {}.", destination.display())));
    }
    let (from, to) = (worktree.path.to_string_lossy(), destination.to_string_lossy());
    runtime.git(&["worktree", "move", &from, &to], &main, "moveWorktree", base).map_err(|error| match &error {
        GitError::Failed { stderr, .. } if stderr.contains("working trees containing submodules cannot be moved or removed") => {
            GitError::Parse("Git can't move or rename a worktree that contains submodules.".into())
        }
        _ => error,
    })?;
    Ok(destination)
}

/// The worktree other than the one at `path` that has the local branch
/// `name` checked out, which git won't check out twice.
pub fn worktree_holding<'a>(worktrees: &'a [Worktree], name: &str, path: &Path) -> Option<&'a Worktree> {
    worktrees.iter().find(|w| w.branch_name() == Some(name) && !same_folder(&w.path, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_each_kind_of_worktree() {
        let output = "worktree C:/repo\0HEAD aaa\0branch refs/heads/main\0\0\
                      worktree C:/a b\0HEAD bbb\0detached\0locked on a\nstick\0\0\
                      worktree C:/gone\0HEAD ccc\0branch refs/heads/fix/x\0prunable gitdir file points to non-existent location\0\0";
        let found = parse_worktrees(output);
        assert_eq!(found.iter().map(|w| (w.is_main, w.is_locked, w.branch_name())).collect::<Vec<_>>(), [
            (true, false, Some("main")),
            (false, true, None),
            (false, false, Some("fix/x")),
        ]);
        assert_eq!(found[1].name(), "a b");
    }

    #[test]
    fn a_typed_name_finds_the_branch_it_means() {
        let locals = [("main".to_string(), Some("origin/main".to_string())), ("mine".into(), Some("origin/theirs".into()))];
        let remotes = [("origin/main", "main"), ("origin/theirs", "theirs"), ("origin/topic", "topic"), ("origin/both", "both"), ("fork/both", "both")]
            .map(|(a, b)| (a.to_string(), b.to_string()));
        let resolve = |name: &str| WorktreeBranch::resolve(name, &locals, &remotes);
        let topic = WorktreeBranch::Remote { remote_name: "origin/topic".into(), name: "topic".into() };
        assert_eq!(resolve("main"), WorktreeBranch::Existing("main".into()));
        assert_eq!(resolve("origin/theirs"), WorktreeBranch::Existing("mine".into()));
        assert_eq!(resolve("topic"), topic);
        assert_eq!(resolve("origin/topic"), topic);
        // Two remotes have it, so neither is picked.
        assert_eq!(resolve("both"), WorktreeBranch::New("both".into()));
    }
}
