// Setting Git LFS up (GitKit's GitLFS and EspalierCore's LFSOperations):
// its global filters, and its hooks in a repository. A repository's own
// hooks where Git LFS puts its own are replaced only when the user chooses
// to, and go to the Recycle Bin first.

use std::path::{Path, PathBuf};

use crate::discard::Trash;
use crate::{describe_error, ExecOptions, GitError, GitRuntime};

const HOOKS: [&str; 4] = ["pre-push", "post-checkout", "post-commit", "post-merge"];

/// A hook longer than this isn't one of Git LFS's.
const LONGEST_HOOK: u64 = 4096;

/// A repository's own hooks that are where Git LFS installs its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LfsHooks {
    pub repository: PathBuf,
    pub hooks: Vec<PathBuf>,
}

/// The answer to whether to replace the hooks that were named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LfsAnswer {
    pub asked: Vec<LfsHooks>,
    pub replaces: bool,
}

impl LfsAnswer {
    fn hooks(&self, repository: &Path) -> &[PathBuf] {
        self.asked.iter().find(|a| a.repository == repository).map(|a| a.hooks.as_slice()).unwrap_or_default()
    }

    fn covers(&self, found: &[LfsHooks]) -> bool {
        found.iter().all(|f| f.hooks.iter().all(|h| self.hooks(&f.repository).contains(h)))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LfsOutcome {
    /// Set up, but for what these messages tell of.
    Done(Vec<String>),
    /// Nothing was set up: these hooks have to be asked about.
    AskAboutHooks(Vec<LfsHooks>),
}

/// Writes Git LFS's filters to the global configuration. Filters there with
/// other values are replaced only when `force`d.
pub fn install_lfs_filters(runtime: &GitRuntime, force: bool, base: &ExecOptions) -> Result<(), GitError> {
    let mut args = vec!["lfs", "install", "--skip-repo"];
    if force {
        args.push("--force");
    }
    let name = "installGlobalLFSFilter";
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1, 2];
    let output = runtime.git(&args, &std::env::temp_dir(), name, &options)?;
    if output.exit_code != 0 {
        // Git LFS tells of filters with other values on standard output.
        let stderr = format!("{}{}", output.stdout_text(), output.stderr_text());
        return Err(GitError::Failed { name: name.into(), exit_code: output.exit_code, stderr });
    }
    Ok(())
}

/// Whether the global filters have values Git LFS doesn't expect.
pub fn is_lfs_filter_mismatch(error: &GitError) -> bool {
    let GitError::Failed { stderr, .. } = error else { return false };
    stderr.lines().any(|line| {
        let Some((_, rest)) = line.split_once("he ") else { return false };
        rest.split_once(" attribute should be ").is_some_and(|(_, values)| values.contains(" but is "))
    })
}

/// Whether the repository tracks files with Git LFS.
pub fn is_using_lfs(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> bool {
    let mut options = base.clone();
    options.env.insert("GIT_LFS_TRACK_NO_INSTALL_HOOKS".into(), Some("1".into()));
    let Ok(output) = runtime.git(&["lfs", "track", "--json"], path, "isUsingLFS", &options) else { return false };
    has_tracked_pattern(&output.stdout)
}

fn has_tracked_pattern(json: &[u8]) -> bool {
    let Ok(output) = serde_json::from_slice::<serde_json::Value>(json) else { return false };
    let Some(patterns) = output["patterns"].as_array() else { return false };
    patterns.iter().take_while(|p| !p.is_null()).any(|p| p["tracked"].as_bool() == Some(true))
}

/// Sets Git LFS up in `repositories`: its global filters, then its hooks in
/// each. Hooks in the way that `answer` doesn't name are returned to be
/// asked about, with nothing in a repository changed.
pub fn initialize_lfs(
    runtime: &GitRuntime,
    repositories: &[PathBuf],
    answer: Option<&LfsAnswer>,
    trash: &dyn Trash,
    base: &ExecOptions,
) -> Result<LfsOutcome, GitError> {
    install_lfs_filters(runtime, false, base)?;
    let in_the_way: Vec<LfsHooks> = repositories
        .iter()
        .filter_map(|path| hooks_in_the_way(runtime, path, base).ok())
        .filter(|found| !found.hooks.is_empty())
        .collect();
    if !in_the_way.is_empty() && !answer.is_some_and(|a| a.covers(&in_the_way)) {
        return Ok(LfsOutcome::AskAboutHooks(in_the_way));
    }
    let mut failures = Vec::new();
    for path in repositories {
        let approved = if in_the_way.iter().any(|f| &f.repository == path) {
            match answer {
                Some(answer) if answer.replaces => answer.hooks(path),
                // The user kept this repository's hooks.
                _ => continue,
            }
        } else {
            &[]
        };
        if let Err(message) = install_hooks(runtime, path, approved, trash, base) {
            failures.push(message);
        }
    }
    Ok(LfsOutcome::Done(failures))
}

/// Installs Git LFS's hooks in one repository; of its own only those
/// `approved` are replaced.
fn install_hooks(runtime: &GitRuntime, path: &Path, approved: &[PathBuf], trash: &dyn Trash, base: &ExecOptions) -> Result<(), String> {
    let told = |error: GitError| describe_error(&error);
    // Looked at again: the question may have been open for a while.
    let in_the_way = hooks_in_the_way(runtime, path, base).map_err(told)?.hooks;
    if !in_the_way.iter().all(|hook| approved.contains(hook)) {
        return Err(format!("Git LFS wasn't initialized in {}: its hooks changed.", path.display()));
    }
    for hook in &in_the_way {
        let name = hook.file_name().unwrap_or_default().to_string_lossy();
        trash.move_to_trash(hook).map_err(|_| format!("Git LFS wasn't initialized: the {name} hook couldn't be moved to the Recycle Bin."))?;
    }
    // What's left there is Git LFS's own or empty, so forcing replaces
    // nothing of the user's.
    let args: &[&str] = if in_the_way.is_empty() { &["lfs", "install"] } else { &["lfs", "install", "--force"] };
    runtime.git(args, path, "installLFSHooks", base).map(|_| ()).map_err(told)
}

fn hooks_in_the_way(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<LfsHooks, GitError> {
    let found = runtime.git(&["rev-parse", "--git-path", "hooks"], path, "getHooksPath", base)?.stdout_text();
    let folder = path.join(found.trim_end_matches(['\r', '\n']).replace('/', "\\"));
    let hooks = HOOKS.iter().map(|name| (folder.join(name), *name)).filter(|(file, name)| is_in_the_way(file, name)).map(|(file, _)| file).collect();
    Ok(LfsHooks { repository: path.to_path_buf(), hooks })
}

/// Whether something other than an empty file or a hook of Git LFS's own
/// is at `path`.
fn is_in_the_way(path: &Path, name: &str) -> bool {
    if path.symlink_metadata().is_err() {
        return false;
    }
    let read = std::fs::metadata(path).ok().filter(|m| m.is_file() && m.len() <= LONGEST_HOOK).and_then(|_| std::fs::read_to_string(path).ok());
    let Some(contents) = read else { return true };
    let normalized = normalized_hook(&contents);
    !normalized.is_empty() && !own_hooks(name).contains(&normalized)
}

/// The script Git LFS installed as the hook at `path`, when that's all the
/// hook is.
pub(crate) fn installed_hook(path: &Path, name: &str) -> Option<String> {
    std::fs::metadata(path).ok().filter(|m| m.is_file() && m.len() <= LONGEST_HOOK)?;
    let contents = normalized_hook(&std::fs::read_to_string(path).ok()?);
    (HOOKS.contains(&name) && own_hooks(name).contains(&contents)).then(|| format!("{contents}\n"))
}

/// The script without the spaces its lines start with, as Git LFS compares
/// it.
fn normalized_hook(contents: &str) -> String {
    let lines: Vec<&str> = contents.split('\n').map(|line| line.trim_start_matches([' ', '\t']).trim_end_matches('\r')).collect();
    lines.join("\n").trim().to_string()
}

/// The scripts Git LFS has installed as `hook` over its versions.
fn own_hooks(hook: &str) -> Vec<String> {
    let run = format!(r#"git lfs {hook} "$@""#);
    let checked = |echo: String, code: u8| format!("#!/bin/sh\ncommand -v git-lfs >/dev/null 2>&1 || {{ {echo}; exit {code}; }}\n{run}");
    let mut versions = Vec::new();
    if hook == "pre-push" {
        versions.extend([r"git lfs push --stdin $*", r#"git lfs push --stdin "$@""#, r#"git lfs pre-push "$@""#].map(|line| format!("#!/bin/sh\n{line}")));
        let old = r#"echo >&2 "\nThis repository has been set up with Git LFS but Git LFS is not installed.\n""#;
        versions.extend([checked(old.into(), 0), checked(old.into(), 2)]);
    }
    let missing = "This repository is configured for Git LFS but 'git-lfs' was not found on your path. If you no longer wish to use Git LFS, remove this hook by deleting";
    let folder = format!("the '{hook}' file in the hooks directory (set by 'core.hookspath'; usually '.git/hooks').");
    versions.extend([
        checked(format!(r#"echo >&2 "\n{missing} .git/hooks/{hook}.\n""#), 2),
        checked(format!(r#"echo >&2 "\n{missing} '.git/hooks/{hook}'.\n""#), 2),
        checked(format!(r#"echo >&2 "\n{missing} {folder}\n""#), 2),
        checked(format!(r#"printf >&2 "\n%s\n\n" "{missing} {folder}""#), 2),
    ]);
    versions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_which_patterns_are_tracked() {
        assert!(has_tracked_pattern(br#"{"patterns":[{"pattern":"a","tracked":false},{"pattern":"*.bin","tracked":true}]}"#));
        assert!(!has_tracked_pattern(br#"{"patterns":[{"pattern":"a","tracked":false}]}"#));
        assert!(!has_tracked_pattern(br#"{"patterns":[null,{"tracked":true}]}"#));
        assert!(!has_tracked_pattern(br#"{"patterns":null}"#));
        assert!(!has_tracked_pattern(b"Listing tracked patterns"));
    }

    #[test]
    fn tells_a_mismatch_from_other_failures() {
        let failed = |stderr: &str| GitError::Failed { name: "x".into(), exit_code: 2, stderr: stderr.into() };
        assert!(is_lfs_filter_mismatch(&failed("warning: x\nThe \"filter.lfs.smudge\" attribute should be \"a\" but is \"b\"\n")));
        assert!(!is_lfs_filter_mismatch(&failed("error: could not lock config file")));
    }
}
