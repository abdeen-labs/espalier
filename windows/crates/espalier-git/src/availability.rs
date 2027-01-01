// What a folder is to git (getRepositoryType), and trusting one that
// another user owns (addSafeDirectory).

use std::path::{Path, PathBuf};

use crate::{ExecOptions, GitError, GitRuntime};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepositoryType {
    /// A repository, and the top of its working tree.
    Regular(PathBuf),
    Bare,
    /// No folder, or one that isn't in a repository.
    Missing,
    /// Another user's, which git won't read: the path to trust, as git
    /// writes it.
    Unsafe(String),
}

pub fn repository_type(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<RepositoryType, GitError> {
    if !path.is_dir() {
        return Ok(RepositoryType::Missing);
    }
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 128];
    let output = runtime.git(&["rev-parse", "--is-bare-repository", "--show-cdup"], path, "getRepositoryType", &options)?;
    if output.exit_code != 0 {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Ok(unsafe_path(&stderr).map_or(RepositoryType::Missing, RepositoryType::Unsafe));
    }
    if output.stdout_text().lines().next() == Some("true") {
        return Ok(RepositoryType::Bare);
    }
    Ok(crate::repository_root(runtime, path, base)?.map_or(RepositoryType::Missing, RepositoryType::Regular))
}

/// The path in "fatal: detected dubious ownership in repository at '…'".
fn unsafe_path(stderr: &str) -> Option<String> {
    let line = stderr.lines().find(|l| l.contains("dubious ownership in repository at '"))?;
    let (_, rest) = line.split_once("repository at '")?;
    rest.trim_end().strip_suffix('\'').map(str::to_string)
}

/// Adds a folder to those git trusts whoever owns them, once.
pub fn add_safe_directory(runtime: &GitRuntime, cwd: &Path, path: &str, base: &ExecOptions) -> Result<(), GitError> {
    // "folder/*" would trust everything in it, and "*" everything.
    if path.ends_with('*') || !Path::new(path).has_root() {
        return Err(GitError::Parse("A directory exception must refer to a single directory.".into()));
    }
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    let trusted = runtime.git(&["config", "--global", "--includes", "-z", "--get-all", "safe.directory"], cwd, "getGlobalConfigValue", &options)?;
    if trusted.exit_code == 0 && trusted.stdout_text().split('\0').any(|p| p == path) {
        return Ok(());
    }
    runtime.git(&["config", "--global", "--add", "safe.directory", path], cwd, "addGlobalConfigValue", base).map(|_| ())
}
