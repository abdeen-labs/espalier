// Finding, creating and cloning repositories. Ported from GitKit's GitInit,
// GitClone and GitRevParse, GitHubKit's RemoteParsing, and EspalierCore's
// CreateRepository and CloneDestination.

use std::path::{Path, PathBuf};

use crate::{ExecOptions, GitError, GitRuntime};

/// A remote URL's parts (GitRemoteURL).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteUrl {
    pub hostname: String,
    pub owner: String,
    pub name: String,
}

fn strip_name_suffix(name: &str) -> &str {
    let name = name.strip_suffix('/').unwrap_or(name);
    name.strip_suffix(".git").unwrap_or(name)
}

/// Parses a remote URL in the forms git and GitHub use (parseRemote):
/// `https://host/owner/name(.git)`, `git@host:owner/name(.git)`,
/// `git:host/owner/name`, and `ssh://git@host/owner/name`.
pub fn parse_remote(url: &str) -> Option<RemoteUrl> {
    let url = url.trim();
    let split_path = |host: &str, path: &str| -> Option<RemoteUrl> {
        let path = path.strip_suffix('/').unwrap_or(path);
        let path = path.strip_suffix(".git").unwrap_or(path);
        let (rest, name) = path.rsplit_once('/')?;
        let owner = rest.rsplit('/').next()?;
        let host = if rest.contains('/') { format!("{host}/{}", &rest[..rest.len() - owner.len() - 1]) } else { host.to_string() };
        (!host.is_empty() && !owner.is_empty() && !name.is_empty()).then(|| RemoteUrl { hostname: host, owner: owner.into(), name: name.into() })
    };
    if let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) {
        let (authority, path) = rest.split_once('/')?;
        // User info ends at the authority's last `@`.
        let host = authority.rsplit('@').next()?;
        return split_path(host, path);
    }
    if let Some(rest) = url.strip_prefix("ssh://") {
        let rest = rest.strip_prefix("git@")?;
        let (host, path) = rest.split_once('/')?;
        return split_path(host, path);
    }
    if let Some(rest) = url.strip_prefix("git:") {
        let (host, path) = rest.split_once('/')?;
        return split_path(host, path);
    }
    if let Some((user_host, path)) = url.split_once(':') {
        if let Some(host) = user_host.strip_prefix("git@").or_else(|| user_host.rsplit_once('@').filter(|(_, h)| h.ends_with(".ghe.com")).map(|(_, h)| h)) {
            return split_path(host, path);
        }
    }
    None
}

/// Whether two URLs name the same repository, over https or SSH
/// (urlMatchesRemote).
pub fn urls_match(a: &str, b: &str) -> bool {
    match (parse_remote(a), parse_remote(b)) {
        (Some(a), Some(b)) => {
            a.hostname.eq_ignore_ascii_case(&b.hostname) && a.owner.eq_ignore_ascii_case(&b.owner) && a.name.eq_ignore_ascii_case(&b.name)
        }
        _ => a == b,
    }
}

/// A repository named by a URL or GitHub's `owner/name` (RepositoryIdentifier).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepositoryIdentifier {
    pub hostname: Option<String>,
    pub owner: String,
    pub name: String,
}

pub fn parse_repository_identifier(input: &str) -> Option<RepositoryIdentifier> {
    if let Some(remote) = parse_remote(input) {
        return Some(RepositoryIdentifier { hostname: Some(remote.hostname), owner: remote.owner, name: remote.name });
    }
    let pieces: Vec<&str> = input.split('/').collect();
    if pieces.len() == 2 {
        let name = pieces[1].strip_suffix(".git").unwrap_or(pieces[1]);
        // "D:/tides" is a folder.
        let is_folder = pieces[0].contains([':', '\\']);
        if !pieces[0].is_empty() && !name.is_empty() && !is_folder {
            return Some(RepositoryIdentifier { hostname: None, owner: pieces[0].into(), name: name.into() });
        }
    }
    None
}

/// What git clones for what the user typed: a URL as it is, and GitHub's
/// `owner/name` as its github.com URL.
pub fn clone_url(input: &str) -> String {
    let input = input.trim();
    match parse_repository_identifier(input) {
        Some(RepositoryIdentifier { hostname: None, owner, name }) => format!("https://github.com/{owner}/{name}.git"),
        _ => input.to_string(),
    }
}

/// The folder a clone of `input` goes in by default (cloneFolderName).
pub fn clone_folder_name(input: &str) -> Option<String> {
    let identifier = parse_repository_identifier(input.trim())?;
    let last = identifier.name.rsplit(['/', '\\', ':']).find(|c| !c.is_empty())?;
    let last = strip_name_suffix(last);
    (last != "." && last != ".." && !last.is_empty()).then(|| last.to_string())
}

/// Why a folder can't take a clone (CloneDestinationProblem).
pub fn validate_clone_path(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("Choose the folder to clone into by its full path.".into());
    }
    match std::fs::read_dir(path) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                Err("This folder contains files. Git can only clone to empty folders.".into())
            } else {
                Ok(())
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) if path.is_file() => Err("There is already a file with this name. Git can only clone to a folder.".into()),
        Err(_) => Err("Couldn't read this location. Check the path and try again.".into()),
    }
}

/// The top of the working tree `path` is in, or None when it's in none.
pub fn repository_root(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<Option<PathBuf>, GitError> {
    if !path.is_dir() {
        return Ok(None);
    }
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 128];
    let output = runtime.git(&["rev-parse", "--show-toplevel"], path, "getTopLevelWorkingDirectory", &options)?;
    if output.exit_code != 0 {
        return Ok(None);
    }
    let top = output.stdout_text().trim().to_string();
    Ok((!top.is_empty()).then(|| PathBuf::from(top.replace('/', "\\"))))
}

/// A new repository's name with what git and file systems take kept
/// (sanitizedRepositoryName): other characters become dashes.
pub fn sanitized_repository_name(name: &str) -> String {
    let mut result = String::new();
    for c in name.chars() {
        let emoji = matches!(c as u32, 0x1F300..=0x1F3FF | 0x1F400..=0x1F64F | 0x1F680..=0x1F6FF);
        if emoji {
            result.push('-');
        } else if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
            result.push(c);
        } else {
            for _ in 0..c.len_utf16() {
                result.push('-');
            }
        }
    }
    result
}

/// Clone progress: what git is doing and how far, from 0 to 1 (git's
/// counting, compressing, receiving and resolving, weighted as desktop
/// weighs them).
#[derive(Clone, Debug, PartialEq)]
pub struct CloneProgress {
    pub fraction: f32,
    pub description: String,
}

/// Reads one progress line of `git clone --progress`.
pub fn parse_clone_progress(line: &str) -> Option<CloneProgress> {
    // desktop's CloneProgressParser: remote counting and compressing are a
    // tenth each, receiving half, resolving deltas and checkout the rest.
    const STEPS: [(&str, f32, f32); 5] = [
        ("remote: Counting objects", 0.0, 0.05),
        ("remote: Compressing objects", 0.05, 0.1),
        ("Receiving objects", 0.15, 0.6),
        ("Resolving deltas", 0.75, 0.15),
        ("Updating files", 0.9, 0.1),
    ];
    let (title, start, weight) = STEPS.iter().find(|(t, _, _)| line.starts_with(t))?;
    let percent = line
        .split(':')
        .nth(if title.starts_with("remote") { 2 } else { 1 })
        .and_then(|rest| rest.trim().split('%').next())
        .and_then(|p| p.trim().parse::<f32>().ok())
        .unwrap_or(0.0);
    Some(CloneProgress { fraction: start + weight * percent / 100.0, description: line.trim().to_string() })
}

/// Clones `url` into `path` with its submodules, telling progress as it
/// goes. An empty repository starts on `default_branch`. A clone that fails
/// or is stopped leaves nothing behind that it made.
pub fn clone_repository(
    runtime: &GitRuntime,
    url: &str,
    path: &Path,
    default_branch: Option<&str>,
    base: &ExecOptions,
    on_progress: &mut dyn FnMut(CloneProgress),
) -> Result<(), GitError> {
    let parent = path.parent().ok_or_else(|| GitError::Parse("Choose a folder to clone into.".into()))?;
    std::fs::create_dir_all(parent).map_err(|e| GitError::Parse(format!("Couldn't create the folder: {e}")))?;
    let existed = path.exists();
    // Only an empty folder's new files can be the clone's.
    let was_empty = std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none());
    let target = path.to_string_lossy().into_owned();
    let branch = default_branch.map(|b| format!("init.defaultBranch={b}"));
    let mut args = branch.as_ref().map_or(Vec::new(), |b| vec!["-c", b.as_str()]);
    args.extend(["clone", "--recursive", "--progress", "--", url, &target]);
    let options = ExecOptions { signs_in_for: Some(path.into()), ..base.clone() };
    let result = runtime.git_with_progress(
        &args,
        parent,
        "clone",
        &options,
        &mut |line| {
            if let Some(progress) = parse_clone_progress(line) {
                on_progress(progress);
            }
        },
    );
    // Stopped as it finished.
    let result = if base.stop.as_ref().is_some_and(|s| s.is_stopped()) { Err(GitError::Stopped) } else { result };
    if result.is_err() && !existed {
        remove_all(path);
    } else if result.is_err() && was_empty {
        for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                remove_all(&entry.path());
            } else {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    result.map(|_| ())
}

/// Removes a folder, trying again while a stopped git's processes still
/// hold files in it.
fn remove_all(path: &Path) {
    for _ in 0..20 {
        if std::fs::remove_dir_all(path).is_ok() || !path.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    log::error!("Unable to remove what a clone left");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_remote_urls() {
        let r = |host: &str, owner: &str, name: &str| Some(RemoteUrl { hostname: host.into(), owner: owner.into(), name: name.into() });
        assert_eq!(parse_remote("https://github.com/octocat/Hello-World.git"), r("github.com", "octocat", "Hello-World"));
        assert_eq!(parse_remote("https://github.com/octocat/Hello-World.git/"), r("github.com", "octocat", "Hello-World"));
        assert_eq!(parse_remote("https://github.com/octocat/Hello-World"), r("github.com", "octocat", "Hello-World"));
        assert_eq!(parse_remote("https://user:pa@ss@github.com/octocat/x.git"), r("github.com", "octocat", "x"));
        assert_eq!(parse_remote("git@github.com:octocat/Hello-World.git"), r("github.com", "octocat", "Hello-World"));
        assert_eq!(parse_remote("git:github.com/octocat/Hello-World.git"), r("github.com", "octocat", "Hello-World"));
        assert_eq!(parse_remote("ssh://git@github.com/octocat/Hello-World.git"), r("github.com", "octocat", "Hello-World"));
        assert_eq!(parse_remote("org-123@acme.ghe.com:octocat/x.git"), r("acme.ghe.com", "octocat", "x"));
        assert_eq!(parse_remote("not a url"), None);
        assert_eq!(parse_remote("C:\\repos\\x"), None);
    }

    #[test]
    fn names_clone_folders() {
        assert_eq!(clone_folder_name("https://github.com/octocat/Hello-World.git").as_deref(), Some("Hello-World"));
        assert_eq!(clone_folder_name("octocat/spoon-knife").as_deref(), Some("spoon-knife"));
        assert_eq!(clone_folder_name("octocat/spoon-knife.git").as_deref(), Some("spoon-knife"));
        assert_eq!(clone_folder_name("nonsense"), None);
        // A folder is not an owner and name.
        assert_eq!(clone_folder_name("D:/tides"), None);
        assert_eq!(clone_folder_name("D:\\repos/tides"), None);
        assert_eq!(clone_url("octocat/spoon-knife"), "https://github.com/octocat/spoon-knife.git");
        assert_eq!(clone_url(" https://example.com/a/b.git "), "https://example.com/a/b.git");
    }

    #[test]
    fn sanitizes_repository_names() {
        assert_eq!(sanitized_repository_name("my repo"), "my-repo");
        assert_eq!(sanitized_repository_name("café_1.0"), "caf-_1.0");
        assert_eq!(sanitized_repository_name("🚀x"), "-x");
    }

    #[test]
    fn reads_clone_progress() {
        let p = parse_clone_progress("Receiving objects:  50% (5/10), 1.00 KiB | 1.00 MiB/s").unwrap();
        assert!((p.fraction - 0.45).abs() < 0.001);
        let p = parse_clone_progress("remote: Counting objects: 100% (3/3), done.").unwrap();
        assert!((p.fraction - 0.05).abs() < 0.001);
        assert!(parse_clone_progress("Cloning into 'x'...").is_none());
    }
}
