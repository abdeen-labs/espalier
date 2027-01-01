//! The accounts' commit identities for other git apps
//! (ExternalCommitIdentities.swift, GlobalConfigInclude.swift). Files of
//! Espalier's own hold each account's name and email, and a routing file
//! includes the right one for each repository; one `[include]` of it goes
//! at the end of the user's global configuration.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use crate::runner::{ExecOptions, GitRuntime};
use crate::GitError;

pub const ROUTING_FILE: &str = "repositories.gitconfig";
const HEADER: &str = "# Espalier writes this file for Settings \u{25B8} Git \u{25B8} Use in other Git apps.\n";

/// An account's name and email. `id` names its file: letters and digits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedIdentity {
    pub id: String,
    pub name: String,
    pub email: String,
}

fn failed(message: impl Into<String>) -> GitError {
    GitError::Parse(message.into())
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn quoted_subsection(name: &str) -> Result<String, GitError> {
    if name.contains(['\n', '\r', '\0']) {
        return Err(failed(format!("Git configuration can't hold a line break here: {name:?}")));
    }
    Ok(format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\"")))
}

fn quoted_value(value: &str) -> Result<String, GitError> {
    Ok(quoted_subsection(value)?.replace('\t', "\\t"))
}

/// A pattern that matches only `path`.
fn literal_pattern(path: &str) -> String {
    let mut pattern = String::new();
    for c in path.chars() {
        if "\\*?[]".contains(c) {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern
}

/// The git directory a repository's worktrees share, when `path` is a
/// repository's root.
pub fn common_git_directory(rt: &GitRuntime, path: &Path, base: &ExecOptions) -> Option<String> {
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir", "--show-cdup"];
    let output = rt.git(&args, path, "findCommonGitDirectory", base).ok()?.stdout_text();
    match output.split('\n').collect::<Vec<_>>()[..] {
        [common, "", ""] if !common.is_empty() => Some(common.to_string()),
        _ => None,
    }
}

fn is_own_file(name: &str) -> bool {
    let id = name.strip_prefix("account-").and_then(|n| n.strip_suffix(".gitconfig"));
    name == ROUTING_FILE || id.is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn io_failed(what: &str) -> impl Fn(std::io::Error) -> GitError + '_ {
    move |error| failed(format!("Couldn't update the identities other Git apps use. {what}: {error}"))
}

/// Writes the identities' files, and the routes from each repository's
/// common git directory to one of them.
pub fn write_shared_identities(folder: &Path, identities: &[SharedIdentity], routes: &[(String, String)]) -> Result<(), GitError> {
    let failure = io_failed("The files can't be written");
    let mut files = Vec::new();
    for identity in identities {
        let text = format!("{HEADER}[user]\n\tname = {}\n\temail = {}\n", quoted_value(&identity.name)?, quoted_value(&identity.email)?);
        files.push((format!("account-{}.gitconfig", identity.id), text));
    }
    let mut routing = HEADER.to_string();
    for (common, id) in routes {
        let file = format!("account-{id}.gitconfig");
        if !files.iter().any(|(name, _)| *name == file) {
            continue;
        }
        let pattern = literal_pattern(common);
        // Its linked worktrees too, and not its submodules or what's nested.
        for pattern in [pattern.clone(), format!("{pattern}/worktrees/*")] {
            // Windows tells no difference between cases.
            routing += &format!("[includeIf {}]\n\tpath = {}\n", quoted_subsection(&format!("gitdir/i:{pattern}"))?, quoted_value(&file)?);
        }
    }
    files.push((ROUTING_FILE.into(), routing));
    fs::create_dir_all(folder).map_err(&failure)?;
    for (name, text) in &files {
        if fs::read(folder.join(name)).is_ok_and(|old| old == text.as_bytes()) {
            continue;
        }
        let mut file = tempfile::NamedTempFile::new_in(folder).map_err(&failure)?;
        file.write_all(text.as_bytes()).map_err(&failure)?;
        file.persist(folder.join(name)).map_err(|e| failure(e.error))?;
    }
    remove_files(folder, |name| !files.iter().any(|(kept, _)| kept == name))
}

fn remove_files(folder: &Path, removes: impl Fn(&str) -> bool) -> Result<(), GitError> {
    let failure = io_failed("The files can't be removed");
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        entries => entries.map_err(&failure)?,
    };
    for entry in entries {
        let entry = entry.map_err(&failure)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_own_file(&name) && removes(&name) {
            fs::remove_file(entry.path()).map_err(&failure)?;
        }
    }
    Ok(())
}

/// Removes the files. Something else put in the folder stays, and so does
/// the folder then.
pub fn remove_shared_identities(folder: &Path) -> Result<(), GitError> {
    remove_files(folder, |_| true)?;
    let _ = fs::remove_dir(folder);
    Ok(())
}

// MARK: The global configuration

/// The configuration's entries as git reads them.
fn entries(rt: &GitRuntime, contents: &[u8], base: &ExecOptions) -> Result<Vec<Vec<u8>>, GitError> {
    let options = ExecOptions { stdin: Some(contents.to_vec()), ..base.clone() };
    let output = rt.git(&["config", "--file", "-", "--no-includes", "--null", "--list"], rt.git_dir(), "configEntries", &options)?;
    let mut entries: Vec<Vec<u8>> = output.stdout.split(|b| *b == 0).map(<[u8]>::to_vec).collect();
    entries.pop_if(|last| last.is_empty());
    Ok(entries)
}

/// `contents` with the include added at the end or removed, or None when
/// that's how it is.
fn changed(rt: &GitRuntime, contents: &[u8], path: &str, adds: bool, base: &ExecOptions) -> Result<Option<Vec<u8>>, GitError> {
    let before = entries(rt, contents, base)?;
    let include = format!("include.path\n{path}").into_bytes();
    let count = before.iter().filter(|e| **e == include).count();
    if if adds { count == 1 && before.last() == Some(&include) } else { count == 0 } {
        return Ok(None);
    }
    let mut next = contents.to_vec();
    if count > 0 {
        let failure = io_failed("A copy of your global Git config can't be made");
        let folder = tempfile::tempdir().map_err(&failure)?;
        let copy = folder.path().join("config");
        fs::write(&copy, contents).map_err(&failure)?;
        let file = slashed(&copy);
        rt.git(&["config", "--file", &file, "--no-includes", "--fixed-value", "--unset-all", "include.path", path], folder.path(), "removeInclude", base)?;
        next = fs::read(&copy).map_err(&failure)?;
    }
    let mut expected: Vec<Vec<u8>> = before.into_iter().filter(|e| *e != include).collect();
    if adds {
        // In the file's own line endings, on a line of its own.
        let newline = if contents.windows(2).any(|w| w == b"\r\n") { "\r\n" } else { "\n" };
        if next.last().is_some_and(|b| *b != b'\n') {
            next.extend(newline.bytes());
        }
        next.extend(format!("[include]{newline}\tpath = {}{newline}", quoted_value(path)?).bytes());
        expected.push(include);
    }
    if entries(rt, &next, base)? != expected {
        return Err(failed("Couldn't change the include in your global Git config without changing other settings in it."));
    }
    Ok(Some(next))
}

/// The file a link leads to.
fn followed(path: &Path) -> PathBuf {
    let mut path = path.to_path_buf();
    for _ in 0..5 {
        let Ok(link) = fs::read_link(&path) else { break };
        path = path.parent().map_or(link.clone(), |p| p.join(&link));
    }
    path
}

/// Git's lock on a configuration file, let go when dropped.
struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Adds the include of `folder`'s routing file at the end of the global
/// configuration, or removes it. Everything else in it stays as it is.
pub fn update_shared_include(rt: &GitRuntime, folder: &Path, config: &Path, adds: bool, base: &ExecOptions) -> Result<(), GitError> {
    let failure = io_failed("Your global Git config can't be changed");
    let include = slashed(&folder.join(ROUTING_FILE));
    let target = followed(config);
    let read = || match fs::read(&target) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        contents => contents.map(Some).map_err(&failure),
    };
    // First without the lock, so a file that needn't change isn't locked.
    if changed(rt, &read()?.unwrap_or_default(), &include, adds, base)?.is_none() {
        return Ok(());
    }
    let mut lock_path = target.clone().into_os_string();
    lock_path.push(".lock");
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&lock_path).map_err(|error| {
        if error.kind() == ErrorKind::AlreadyExists {
            let path = Path::new(&lock_path).display();
            return failed(format!(
                "Couldn't change your global Git config because {path} exists. Another app may be changing it, or a Git process quit without removing it."
            ));
        }
        failure(error)
    })?;
    let lock = Lock(lock_path.into());
    let original = read()?;
    let Some(next) = changed(rt, original.as_deref().unwrap_or_default(), &include, adds, base)? else { return Ok(()) };
    file.write_all(&next).and_then(|()| file.sync_all()).map_err(&failure)?;
    drop(file);
    // A writer that doesn't take git's lock may have changed it meanwhile.
    if read()? != original || followed(config) != target {
        return Err(failed(format!("Your global Git config at {} changed while Espalier was changing it. Try again.", target.display())));
    }
    fs::rename(&lock.0, &target).map_err(&failure)
}
