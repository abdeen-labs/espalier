//! The global configuration's author and default branch
//! (GlobalGitSettings.swift): read as git reads them, and written one value
//! at a time.

use std::path::{Path, PathBuf};

use crate::runner::{ExecOptions, GitRuntime};
use crate::GitError;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GlobalSettings {
    pub name: Option<String>,
    pub email: Option<String>,
    pub default_branch: String,
}

fn global_value(runtime: &GitRuntime, cwd: &Path, key: &str, base: &ExecOptions) -> Result<Option<String>, GitError> {
    let mut options = base.clone();
    // 1: the key isn't set.
    options.success_exit_codes = vec![0, 1];
    let output = runtime.git(&["config", "--global", "--includes", "-z", "--get", key], cwd, "getGlobalConfigValue", &options)?;
    Ok((output.exit_code == 0).then(|| output.stdout_text().split('\0').next().unwrap_or_default().to_string()))
}

pub fn global_settings(runtime: &GitRuntime, cwd: &Path, base: &ExecOptions) -> Result<GlobalSettings, GitError> {
    Ok(GlobalSettings {
        name: global_value(runtime, cwd, "user.name", base)?,
        email: global_value(runtime, cwd, "user.email", base)?,
        default_branch: global_value(runtime, cwd, "init.defaultBranch", base)?.filter(|b| !b.is_empty()).unwrap_or_else(|| "main".into()),
    })
}

/// Sets `key` in the global configuration, in place of every value it has.
pub fn set_global_value(runtime: &GitRuntime, cwd: &Path, key: &str, value: &str, base: &ExecOptions) -> Result<(), GitError> {
    runtime.git(&["config", "--global", "--replace-all", key, value], cwd, "setGlobalConfigValue", base).map(|_| ())
}

/// Whether git signs commits here.
pub fn signs_commits(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> bool {
    runtime.git(&["config", "--type=bool", "--get", "commit.gpgsign"], path, "getConfigValue", base).is_ok_and(|o| o.stdout_text().trim() == "true")
}

/// The file git edits for `--global`: the one that exists, or would be made.
pub fn global_config_path(runtime: &GitRuntime, cwd: &Path, base: &ExecOptions) -> Result<PathBuf, GitError> {
    let mut options = base.clone();
    // The editor git opens the file in: one that prints its path.
    options.env.insert("GIT_EDITOR".into(), Some("printf %s".into()));
    let output = runtime.git(&["config", "--global", "--edit"], cwd, "getGlobalConfigPath", &options)?;
    Ok(PathBuf::from(output.stdout_text().trim().replace('/', "\\")))
}

/// Git refuses a name of nothing but the characters it strips from one.
pub fn is_valid_author_name(name: &str) -> bool {
    name.is_empty() || name.chars().any(|c| c > ' ' && !matches!(c, '.' | ',' | ':' | ';' | '<' | '>' | '"' | '\\' | '\''))
}

/// The lock file in the way, when that's why writing failed.
pub fn config_lock_file(error: &GitError) -> Option<PathBuf> {
    let GitError::Failed { stderr, .. } = error else { return None };
    let line = stderr.lines().find(|l| l.contains("could not lock config file") && l.ends_with("File exists"))?;
    let path = line.split_once("could not lock config file ")?.1.strip_suffix(": File exists")?;
    Some(PathBuf::from(format!("{path}.lock")))
}
