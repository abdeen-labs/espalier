// Which file events mean the repository's state changed
// (WatchEventClassifier): git's own bookkeeping, its lock files and its
// objects don't; HEAD, the index, the refs and an operation's files do, and
// so does any file of the working tree that git doesn't ignore.

use std::path::{Component, Path, PathBuf};

/// The directories a repository's events come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchedPaths {
    pub work_tree: PathBuf,
    pub git_dir: PathBuf,
    /// The main worktree's git directory; `git_dir` itself outside a linked
    /// worktree.
    pub common_dir: PathBuf,
}

/// What an event at a path means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Nothing,
    /// The repository's state changed.
    Repository,
    /// A file of the working tree changed, by its path from the root with
    /// forward slashes: a change unless git ignores it.
    File(String),
}

impl WatchedPaths {
    pub fn classify(&self, path: &Path) -> Change {
        if let Some(relative) = relative(path, &self.git_dir) {
            return if git_path_counts(&relative) { Change::Repository } else { Change::Nothing };
        }
        if let Some(relative) = relative(path, &self.common_dir) {
            // Its HEAD and index are the main worktree's; the refs and the
            // list of worktrees are shared.
            let first = relative.first().map(String::as_str);
            let counts = match first {
                Some("refs" | "reftable" | "packed-refs") => git_path_counts(&relative),
                Some("worktrees") => relative.len() <= 2 || relative[2] == "HEAD",
                _ => false,
            };
            return if counts { Change::Repository } else { Change::Nothing };
        }
        match relative(path, &self.work_tree) {
            // The root itself: its listing changed, and so did an entry.
            Some(relative) if relative.is_empty() => Change::Nothing,
            Some(relative) => match relative.iter().position(|part| part == ".git") {
                // A repository inside this one: its HEAD and index show as
                // the status of its folder.
                Some(at) if !git_path_counts(&relative[at + 1..]) => Change::Nothing,
                _ => Change::File(relative.join("/")),
            },
            None => Change::Nothing,
        }
    }
}

/// Whether a path in a git directory is one whose change shows.
fn git_path_counts(relative: &[String]) -> bool {
    let (Some(first), Some(last)) = (relative.first(), relative.last()) else { return false };
    // Git writes `<file>.lock`, then renames it over `<file>`; the rename is
    // the event that counts.
    if last.ends_with(".lock") {
        return false;
    }
    match first.as_str() {
        "HEAD" | "packed-refs" | "index" | "MERGE_HEAD" | "SQUASH_MSG" | "REBASE_HEAD" | "CHERRY_PICK_HEAD" | "REVERT_HEAD" => relative.len() == 1,
        "refs" | "reftable" | "rebase-merge" | "rebase-apply" | "sequencer" => true,
        "modules" => submodule_path_counts(relative),
        _ => false,
    }
}

/// A submodule's git directory is `modules/<name>`, and the name can hold
/// slashes.
fn submodule_path_counts(relative: &[String]) -> bool {
    (2..relative.len()).filter(|&i| relative[i - 1] != "logs").any(|i| match relative[i].as_str() {
        "HEAD" | "packed-refs" | "index" => i == relative.len() - 1,
        "refs" | "reftable" => true,
        _ => false,
    })
}

/// `path`'s components under `base`, compared as Windows does, without case.
fn relative(path: &Path, base: &Path) -> Option<Vec<String>> {
    let parts = |p: &Path| -> Vec<String> {
        p.components().filter(|c| !matches!(c, Component::CurDir)).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect()
    };
    let (path, base) = (parts(path), parts(base));
    let is_under = path.len() >= base.len() && path.iter().zip(&base).all(|(a, b)| a.to_lowercase() == b.to_lowercase());
    is_under.then(|| path[base.len()..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn main_worktree() -> WatchedPaths {
        WatchedPaths { work_tree: "C:/Work/app".into(), git_dir: "C:/Work/app/.git".into(), common_dir: "C:/Work/app/.git".into() }
    }

    fn linked_worktree() -> WatchedPaths {
        WatchedPaths { work_tree: "C:/Work/side".into(), git_dir: "C:/Work/app/.git/worktrees/side".into(), common_dir: "C:/Work/app/.git".into() }
    }

    #[test]
    fn git_files_that_show_count_and_its_bookkeeping_does_not() {
        let paths = main_worktree();
        for file in ["HEAD", "index", "packed-refs", "refs/heads/main", "refs/stash", "MERGE_HEAD", "rebase-merge/done", "modules/a/b/HEAD"] {
            assert_eq!(paths.classify(&Path::new("C:/Work/app/.git").join(file)), Change::Repository, "{file}");
        }
        for file in ["index.lock", "refs/heads/main.lock", "objects/ab/cd", "logs/HEAD", "COMMIT_EDITMSG", "FETCH_HEAD", "modules/a/logs/HEAD", "modules/a/objects/x"] {
            assert_eq!(paths.classify(&Path::new("C:/Work/app/.git").join(file)), Change::Nothing, "{file}");
        }
    }

    #[test]
    fn files_are_named_from_the_root_whatever_the_case_or_slashes() {
        let paths = main_worktree();
        assert_eq!(paths.classify(Path::new(r"c:\work\APP\src\Main.rs")), Change::File("src/Main.rs".into()));
        assert_eq!(paths.classify(Path::new(r"C:\Work\app")), Change::Nothing);
        assert_eq!(paths.classify(Path::new(r"C:\Work\app2\src")), Change::Nothing);
        // A repository inside this one.
        assert_eq!(paths.classify(Path::new("C:/Work/app/lib/.git/HEAD")), Change::File("lib/.git/HEAD".into()));
        assert_eq!(paths.classify(Path::new("C:/Work/app/lib/.git/objects/ab")), Change::Nothing);
    }

    #[test]
    fn a_linked_worktree_shares_refs_but_not_the_index() {
        let paths = linked_worktree();
        assert_eq!(paths.classify(Path::new("C:/Work/app/.git/worktrees/side/index")), Change::Repository);
        assert_eq!(paths.classify(Path::new("C:/Work/app/.git/refs/heads/main")), Change::Repository);
        assert_eq!(paths.classify(Path::new("C:/Work/app/.git/worktrees/other")), Change::Repository);
        assert_eq!(paths.classify(Path::new("C:/Work/app/.git/worktrees/other/HEAD")), Change::Repository);
        assert_eq!(paths.classify(Path::new("C:/Work/app/.git/index")), Change::Nothing);
        assert_eq!(paths.classify(Path::new("C:/Work/app/.git/worktrees/other/index")), Change::Nothing);
    }
}
