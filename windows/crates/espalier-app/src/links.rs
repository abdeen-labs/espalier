// What another program asks Espalier to open (ParseAppURL.swift,
// ExternalEventsBridge.swift): a folder, or a link of Espalier's own or
// GitHub's "Open with GitHub Desktop",
// `espalier://openRepo/<url>?branch=&pr=&filepath=`. Any web page can open
// a link, so what one says is checked here, and nothing is cloned or
// checked out before the user agrees (external.rs).

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepositoryLink {
    pub url: String,
    pub branch: Option<String>,
    pub pull_request: Option<u64>,
    pub file: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Only brings the window forward.
    Show,
    Folder(PathBuf),
    Repository(RepositoryLink),
    Unknown(String),
}

pub const DESKTOP_SCHEMES: [&str; 2] = ["x-github-client", "github-mac"];
const SCHEME: &str = "espalier";

/// The scheme of a link to Espalier; None is a folder's path.
fn link_scheme(text: &str) -> Option<(String, &str)> {
    let (scheme, rest) = text.split_once("://")?;
    let scheme = scheme.to_lowercase();
    (scheme == SCHEME || DESKTOP_SCHEMES.contains(&scheme.as_str())).then_some((scheme, rest))
}

impl Request {
    pub fn parse(text: &str) -> Self {
        let text = text.trim();
        if text.is_empty() {
            return Self::Show;
        }
        match link_scheme(text) {
            Some((_, rest)) => repository_link(rest).map_or_else(|| Self::Unknown(text.into()), Self::Repository),
            None => Self::Folder(text.into()),
        }
    }
}

/// `argument` as another process can use it: a folder's full path.
pub fn absolute(argument: &str, current: &Path) -> String {
    if argument.is_empty() || link_scheme(argument).is_some() {
        return argument.into();
    }
    std::path::absolute(current.join(argument)).map_or_else(|_| argument.into(), |p| p.to_string_lossy().into_owned())
}

fn repository_link(rest: &str) -> Option<RepositoryLink> {
    let rest = rest.split('#').next()?;
    let (location, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (action, url) = location.split_once('/')?;
    if !action.eq_ignore_ascii_case("openrepo") || !is_remote(url) {
        return None;
    }
    let value = |key: &str| query.split('&').filter_map(|pair| pair.split_once('=')).find(|(k, _)| *k == key).map(|(_, v)| decoded(v)).filter(|v| !v.is_empty());
    let branch = value("branch");
    let is_number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let pull_request = match value("pr") {
        // A fork's branch is named after its pull request.
        Some(pr) => match &branch {
            _ if !is_number(&pr) => return None,
            Some(branch) if !branch.strip_prefix("pr/").is_some_and(is_number) => return None,
            _ => Some(pr.parse().ok()?),
        },
        None => None,
    };
    if branch.as_deref().is_some_and(|b| !is_ref_name(b)) {
        return None;
    }
    Some(RepositoryLink { url: url.into(), branch, pull_request, file: value("filepath") })
}

/// A repository on a server: never one of git's options or helpers.
fn is_remote(url: &str) -> bool {
    let clean = !url.chars().any(|c| c.is_control() || c.is_whitespace()) && !url.starts_with('-');
    let lower = url.to_lowercase();
    let is_url = ["https://", "http://", "ssh://", "git://"].iter().any(|s| lower.strip_prefix(s).is_some_and(|rest| !rest.is_empty() && !rest.starts_with('-')));
    // git@host:owner/name.
    let is_scp = !url.contains("::") && url.split_once(':').is_some_and(|(host, path)| host.contains('@') && !host.contains('/') && !path.is_empty() && !path.starts_with('/'));
    clean && (is_url || is_scp)
}

/// Whether git takes `name` for a branch.
fn is_ref_name(name: &str) -> bool {
    let is_bad = |c: char| c.is_control() || " ~^:?*[\\|\"<>".contains(c);
    !name.chars().any(is_bad)
        && !["..", "@{", "//"].iter().any(|s| name.contains(s))
        && !name.starts_with(['-', '.', '/'])
        && !name.ends_with(['.', '/'])
        && !name.ends_with(".lock")
}

/// A query's value: percent escapes, and `+` for a space.
fn decoded(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut ix = 0;
    while ix < bytes.len() {
        let escape = (bytes[ix] == b'%').then(|| bytes.get(ix + 1..ix + 3)).flatten().filter(|hex| hex.iter().all(u8::is_ascii_hexdigit));
        match escape.and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                ix += 3;
            }
            None => {
                out.push(if bytes[ix] == b'+' { b' ' } else { bytes[ix] });
                ix += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A file a link names inside `root`, links in the file system followed;
/// None for one outside it or that isn't there.
pub fn file_within(root: &Path, file: &str) -> Option<PathBuf> {
    let file = Path::new(file);
    if file.is_absolute() || file.has_root() || file.components().any(|c| matches!(c, std::path::Component::Prefix(_))) {
        return None;
    }
    let path = root.join(file);
    let (real, root) = (path.canonicalize().ok()?, root.canonicalize().ok()?);
    real.starts_with(root).then(|| std::path::absolute(&path).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(url: &str, branch: Option<&str>, pull_request: Option<u64>, file: Option<&str>) -> Request {
        Request::Repository(RepositoryLink { url: url.into(), branch: branch.map(Into::into), pull_request, file: file.map(Into::into) })
    }

    #[test]
    fn links_name_a_repository_and_what_to_open_in_it() {
        const REPO: &str = "https://github.com/desktop/desktop";
        for (text, expected) in [
            ("espalier://openRepo/https://github.com/desktop/desktop", link(REPO, None, None, None)),
            ("x-github-client://openrepo/https://github.com/desktop/desktop?branch=fix%2Fa+b", Request::Unknown("x-github-client://openrepo/https://github.com/desktop/desktop?branch=fix%2Fa+b".into())),
            ("GITHUB-MAC://openRepo/https://github.com/desktop/desktop?branch=fix%2Fa", link(REPO, Some("fix/a"), None, None)),
            ("espalier://openRepo/https://github.com/desktop/desktop?branch=pr%2F9&pr=9", link(REPO, Some("pr/9"), Some(9), None)),
            ("espalier://openRepo/https://github.com/desktop/desktop?filepath=docs%2Fa+b.md", link(REPO, None, None, Some("docs/a b.md"))),
            ("espalier://openRepo/git@github.com:desktop/desktop.git", link("git@github.com:desktop/desktop.git", None, None, None)),
            ("", Request::Show),
            ("C:\\code\\tides", Request::Folder("C:\\code\\tides".into())),
        ] {
            assert_eq!(Request::parse(text), expected, "{text}");
        }
    }

    #[test]
    fn a_link_that_could_do_harm_is_unknown() {
        for text in [
            "espalier://openRepo",
            "espalier://openRepo/",
            "espalier://run/https://github.com/a/b",
            "espalier://openRepo/--upload-pack=calc",
            "espalier://openRepo/ext::sh -c calc",
            "espalier://openRepo/ext::a@b:calc",
            "espalier://openRepo/file:///C:/secrets",
            "espalier://openRepo/C:\\secrets",
            "espalier://openRepo/ssh://-oProxyCommand=calc/x",
            "espalier://openRepo/https://github.com/a/b?branch=--force",
            "espalier://openRepo/https://github.com/a/b?branch=a..b",
            "espalier://openRepo/https://github.com/a/b?pr=9x",
            "espalier://openRepo/https://github.com/a/b?pr=9&branch=main",
        ] {
            assert_eq!(Request::parse(text), Request::Unknown(text.into()));
        }
    }

    #[test]
    fn a_links_file_stays_in_its_repository() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/a.md"), "").unwrap();
        std::fs::write(dir.path().join("outside"), "").unwrap();
        assert!(file_within(&root, "docs/a.md").is_some());
        for file in ["../outside", "docs/../../outside", "missing", "C:\\Windows\\win.ini", "/Windows/win.ini", "\\\\server\\share"] {
            assert_eq!(file_within(&root, file), None, "{file}");
        }
    }
}
