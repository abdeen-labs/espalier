// What the window shows of a repository, loaded with the bundled git.

use std::path::Path;

use espalier_git::{get_commits, get_status, Commit, ExecOptions, GitError, GitRuntime, StatusResult};

/// A local branch, as the sidebar lists it.
#[derive(Clone, Debug)]
pub struct Branch {
    pub name: String,
    pub is_current: bool,
    /// Commits ahead of the upstream, when there is one.
    pub ahead: Option<u32>,
}

/// One repository's state for the window.
#[derive(Clone, Debug)]
pub struct RepoSnapshot {
    pub name: String,
    pub status: StatusResult,
    pub commits: Vec<Commit>,
    pub branches: Vec<Branch>,
    pub tag_count: usize,
}

/// How many commits History loads at first.
const HISTORY_PAGE: usize = 200;

impl RepoSnapshot {
    pub fn load(runtime: &GitRuntime, path: &Path) -> Result<Self, GitError> {
        let status = get_status(runtime, path, true)?
            .ok_or_else(|| GitError::Parse(format!("{} isn't a git repository", path.display())))?;
        let commits = get_commits(runtime, path, None, Some(HISTORY_PAGE), None, &[])?;

        let refs = runtime.git(
            &[
                "for-each-ref",
                "--format=%(refname:short)%00%(HEAD)%00%(upstream:track,nobracket)",
                "refs/heads",
            ],
            path,
            "getBranches",
            &ExecOptions::default(),
        )?;
        let branches = refs
            .stdout_text()
            .lines()
            .filter_map(|line| {
                let mut parts = line.split('\0');
                let name = parts.next()?.to_string();
                let is_current = parts.next() == Some("*");
                let ahead = parts.next().and_then(|t| {
                    t.split(", ")
                        .find_map(|p| p.strip_prefix("ahead "))
                        .and_then(|n| n.parse().ok())
                });
                Some(Branch { name, is_current, ahead })
            })
            .collect();

        let tags = runtime.git(&["tag", "--list"], path, "getTags", &ExecOptions::default())?;
        let tag_count = tags.stdout_text().lines().filter(|l| !l.is_empty()).count();

        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        Ok(Self { name, status, commits, branches, tag_count })
    }
}
