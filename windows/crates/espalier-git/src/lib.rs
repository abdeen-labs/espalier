//! Espalier's git layer for Windows: runs the bundled git (dugite-native)
//! and parses its output. Ported from the Mac app's GitKit.

pub mod changes;
pub mod log;
pub mod runner;
pub mod status;

pub use changes::{get_changed_files, get_commit_diff, Changeset, CommittedFile, DiffLine, DiffLineKind, FileDiff};
pub use log::{get_commits, Commit, CommitIdentity};
pub use runner::{ExecOptions, GitOutput, GitRuntime};
pub use status::{get_status, AppFileStatusKind, FileEntry, StatusResult, WorkingDirectoryFile};

/// Why a git call failed.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("the bundled git wasn't found; run windows/scripts/fetch-git.ps1")]
    GitNotFound,
    #[error("couldn't run git for {name}: {source}")]
    Spawn { name: String, source: std::io::Error },
    #[error("git {name} failed with exit code {exit_code}: {stderr}")]
    Failed { name: String, exit_code: i32, stderr: String },
    #[error("{0}")]
    Parse(String),
}
