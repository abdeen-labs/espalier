//! What Repository Settings changes in a repository: its remotes, its root
//! .gitignore, and its own author (GitRemote.swift, GitGitignore.swift,
//! RepositoryGitConfig.swift).

use std::io::ErrorKind;
use std::path::Path;

use crate::runner::{ExecOptions, GitRuntime};
use crate::{is_valid_author_name, remote_urls, GitError};

// MARK: Remotes

pub fn add_remote(runtime: &GitRuntime, path: &Path, name: &str, url: &str, base: &ExecOptions) -> Result<(), GitError> {
    let (name, url) = (name.trim(), url.trim());
    if name.is_empty() || url.is_empty() {
        return Err(GitError::Parse("A remote needs a name and a URL.".into()));
    }
    // Git takes such a name, but commands given it would read an option.
    if name.starts_with('-') {
        return Err(GitError::Parse("A remote's name can't start with a hyphen.".into()));
    }
    if remote_urls(runtime, path, base)?.iter().any(|(n, _)| n == name) {
        return Err(GitError::Parse(format!("This repository already has a remote named {name}.")));
    }
    runtime.git(&["remote", "add", "--", name, url], path, "addRemote", base).map(|_| ())
}

pub fn set_remote_url(runtime: &GitRuntime, path: &Path, name: &str, url: &str, base: &ExecOptions) -> Result<(), GitError> {
    let url = url.trim();
    if url.is_empty() {
        return Err(GitError::Parse(format!("The remote {name} needs a URL.")));
    }
    if remote_urls(runtime, path, base)?.iter().any(|(n, u)| n == name && u == url) {
        return Ok(());
    }
    runtime.git(&["remote", "set-url", "--", name, url], path, "setRemoteURL", base).map(|_| ())
}

/// Removes a remote and its remote branches.
pub fn remove_remote(runtime: &GitRuntime, path: &Path, name: &str, base: &ExecOptions) -> Result<(), GitError> {
    if !remote_urls(runtime, path, base)?.iter().any(|(n, _)| n == name) {
        return Err(GitError::Parse(format!("The remote {name} is no longer in this repository.")));
    }
    runtime.git(&["remote", "remove", "--", name], path, "removeRemote", base).map(|_| ())
}

// MARK: The author

/// The author the repository's own configuration names, and the global one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepositoryAuthor {
    pub local_name: Option<String>,
    pub local_email: Option<String>,
    pub global_name: String,
    pub global_email: String,
}

impl RepositoryAuthor {
    pub fn is_local(&self) -> bool {
        self.local_name.is_some() || self.local_email.is_some()
    }

    /// What the local author's fields start with: its own values, or the
    /// global ones when it has none yet.
    pub fn local_values(&self) -> (String, String) {
        if self.is_local() {
            (self.local_name.clone().unwrap_or_default(), self.local_email.clone().unwrap_or_default())
        } else {
            (self.global_name.clone(), self.global_email.clone())
        }
    }
}

fn config_value(runtime: &GitRuntime, path: &Path, scope: Option<&str>, key: &str, base: &ExecOptions) -> Result<Option<String>, GitError> {
    let mut options = base.clone();
    // 1: the key isn't set.
    options.success_exit_codes = vec![0, 1];
    let mut args = vec!["config", "-z"];
    args.extend(scope);
    args.extend(["--get", key]);
    let output = runtime.git(&args, path, "getConfigValue", &options)?;
    Ok((output.exit_code == 0).then(|| output.stdout_text().split('\0').next().unwrap_or_default().to_string()))
}

pub fn repository_author(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<RepositoryAuthor, GitError> {
    let global = crate::global_settings(runtime, path, base)?;
    Ok(RepositoryAuthor {
        local_name: config_value(runtime, path, Some("--local"), "user.name", base)?,
        local_email: config_value(runtime, path, Some("--local"), "user.email", base)?,
        global_name: global.name.unwrap_or_default(),
        global_email: global.email.unwrap_or_default(),
    })
}

/// Gives the repository its own author, or with None takes its own away so
/// the global one applies. Only what differs from `loaded` is written.
pub fn set_repository_author(
    runtime: &GitRuntime,
    path: &Path,
    author: Option<(&str, &str)>,
    loaded: &RepositoryAuthor,
    base: &ExecOptions,
) -> Result<(), GitError> {
    let keys = [("user.name", &loaded.local_name), ("user.email", &loaded.local_email)];
    let Some((name, email)) = author else {
        for (key, _) in keys.into_iter().filter(|(_, value)| value.is_some()) {
            let mut options = base.clone();
            // 5: another program took it away already.
            options.success_exit_codes = vec![0, 5];
            runtime.git(&["config", "--local", "--unset-all", key], path, "removeConfigValue", &options)?;
        }
        return Ok(());
    };
    let refuse = |message: &str| Err(GitError::Parse(message.into()));
    if name.trim().is_empty() {
        return refuse("Enter a name for this repository's commits.");
    }
    if !is_valid_author_name(name) {
        return refuse(INVALID_AUTHOR_NAME);
    }
    if email.trim().is_empty() {
        return refuse("Enter an email for this repository's commits.");
    }
    for ((key, loaded), value) in keys.into_iter().zip([name, email]) {
        if loaded.as_deref() != Some(value) {
            runtime.git(&["config", "--local", "--replace-all", key, value], path, "setConfigValue", base)?;
        }
    }
    Ok(())
}

pub const INVALID_AUTHOR_NAME: &str = "The name can't be only spaces and punctuation.";

// MARK: .gitignore

fn io_error(error: std::io::Error) -> GitError {
    GitError::Parse(error.to_string())
}

/// Whether the root .gitignore exists. A symbolic link is refused: git
/// doesn't follow one, and writing would change a file elsewhere.
fn git_ignore_exists(file: &Path) -> Result<bool, GitError> {
    match std::fs::symlink_metadata(file) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(GitError::Parse("Cannot use a symbolic link as the root .gitignore file".into())),
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(error)),
    }
}

/// The root .gitignore's text; None when there isn't one. One that isn't
/// UTF-8 is refused, since saving it again would change its bytes.
pub fn read_git_ignore(path: &Path) -> Result<Option<String>, GitError> {
    let file = path.join(".gitignore");
    if !git_ignore_exists(&file)? {
        return Ok(None);
    }
    let bytes = std::fs::read(&file).map_err(io_error)?;
    String::from_utf8(bytes).map(Some).map_err(|_| GitError::Parse("It isn't UTF-8 text.".into()))
}

/// Writes the root .gitignore, or deletes it when `text` is empty. The
/// last line gets the line ending git's configuration asks for.
pub fn save_git_ignore(runtime: &GitRuntime, path: &Path, text: &str, base: &ExecOptions) -> Result<(), GitError> {
    let file = path.join(".gitignore");
    let exists = git_ignore_exists(&file)?;
    if text.is_empty() {
        return if exists { std::fs::remove_file(&file).map_err(io_error) } else { Ok(()) };
    }
    let contents = with_line_endings(runtime, path, text, base)?;
    std::fs::write(&file, contents).map_err(io_error)
}

fn to_crlf(text: &str) -> String {
    let mut result = String::with_capacity(text.len() + 16);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' | '\n' => {
                if chars.peek().is_some_and(|&n| n != c && matches!(n, '\r' | '\n')) {
                    chars.next();
                }
                result.push_str("\r\n");
            }
            _ => result.push(c),
        }
    }
    result
}

fn with_line_endings(runtime: &GitRuntime, path: &Path, text: &str, base: &ExecOptions) -> Result<String, GitError> {
    let auto = config_value(runtime, path, None, "core.autocrlf", base)?;
    let safe = config_value(runtime, path, None, "core.safecrlf", base)?;
    let is_true = |value: &Option<String>| value.as_deref() == Some("true");
    // git would refuse to add the file with mixed line endings.
    let mut text = if is_true(&auto) && is_true(&safe) { to_crlf(text) } else { text.to_string() };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push_str(if is_true(&auto) { "\r\n" } else { "\n" });
    }
    Ok(text)
}

/// Escapes what a .gitignore pattern would read as more than a name.
pub fn escape_ignore_pattern(name: &str) -> String {
    let kept = name.trim_end_matches(' ').len();
    let mut result = String::with_capacity(name.len() + 4);
    for (index, c) in name.char_indices() {
        if matches!(c, '[' | ']' | '!' | '*' | '#' | '?' | '\\') || index >= kept {
            result.push('\\');
        }
        result.push(c);
    }
    result
}

/// What to add to .gitignore: files or folders by their paths, or patterns
/// as they are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ignore {
    Files(Vec<String>),
    Patterns(Vec<String>),
}

/// Adds rules at the end of the root .gitignore. Returns which of `tracked`
/// the rules now match: git goes on following those.
pub fn ignore(runtime: &GitRuntime, path: &Path, what: &Ignore, tracked: &[String], base: &ExecOptions) -> Result<Vec<String>, GitError> {
    let rules = match what {
        Ignore::Files(files) => {
            if files.iter().any(|f| f.contains(['\n', '\r'])) {
                return Err(GitError::Parse("A file whose name has a line break can't be added to .gitignore.".into()));
            }
            files.iter().map(|f| escape_ignore_pattern(f)).collect::<Vec<_>>()
        }
        Ignore::Patterns(patterns) => patterns.clone(),
    };
    if rules.is_empty() {
        return Ok(Vec::new());
    }
    let mut text = with_line_endings(runtime, path, &read_git_ignore(path)?.unwrap_or_default(), base)?;
    text.push_str(&rules.join("\n"));
    save_git_ignore(runtime, path, &text, base)?;
    if tracked.is_empty() {
        return Ok(Vec::new());
    }
    let mut options = base.clone();
    options.stdin = Some(tracked.iter().flat_map(|t| t.bytes().chain([0])).collect());
    // 1 says none is ignored.
    options.success_exit_codes = vec![0, 1];
    // The rule is written; not knowing about these only skips a note.
    let Ok(output) = runtime.git(&["check-ignore", "--no-index", "-z", "--stdin"], path, "getIgnoredPaths", &options) else { return Ok(Vec::new()) };
    let text = output.stdout_text();
    let ignored: std::collections::HashSet<&str> = text.split('\0').collect();
    Ok(tracked.iter().filter(|t| ignored.contains(t.as_str())).cloned().collect())
}

/// The repository's description, which `git init` fills with a placeholder.
pub fn repository_description(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> String {
    let Ok(output) = runtime.git(&["rev-parse", "--git-common-dir"], path, "getGitDescription", base) else { return String::new() };
    let file = path.join(output.stdout_text().trim_end_matches(['\r', '\n'])).join("description");
    let text = std::fs::read_to_string(file).unwrap_or_default();
    if text.starts_with("Unnamed repository; edit this file") { String::new() } else { text.trim().to_string() }
}
