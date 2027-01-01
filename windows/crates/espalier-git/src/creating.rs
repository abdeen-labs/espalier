//! Creating a repository: the .gitignore templates and licenses, what's at
//! its folder already, and the files it starts with
//! (CreateRepository.swift).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::working::{create_commit, FileToCommit};
use crate::{describe_error, get_status, repository_type, ExecOptions, GitError, GitRuntime, RepositoryType};

const README: &str = "README.md";
const GIT_IGNORE: &str = ".gitignore";
const LICENSE: &str = "LICENSE";

/// The templates the Mac app bundles: github/gitignore's, and
/// choosealicense.com's licenses. Each is on a line of its own.
const TEMPLATE_SOURCE: &str = include_str!("../../../../Packages/EspalierKit/Sources/EspalierCore/App/RepositoryTemplateData.swift");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct License {
    pub name: String,
    /// Listed first.
    pub is_featured: bool,
    pub body: String,
}

struct Templates {
    git_ignores: Vec<(String, String)>,
    licenses: Vec<License>,
}

fn templates() -> &'static Templates {
    static TEMPLATES: OnceLock<Templates> = OnceLock::new();
    TEMPLATES.get_or_init(|| {
        let mut read = Templates { git_ignores: Vec::new(), licenses: Vec::new() };
        for line in TEMPLATE_SOURCE.lines().map(str::trim_start) {
            if let Some(rest) = line.strip_prefix("(\"") {
                if let Some((name, rest)) = swift_string(rest) {
                    let text = rest.strip_prefix(", \"").and_then(swift_string);
                    read.git_ignores.extend(text.map(|(text, _)| (name, text)));
                }
            } else if let Some((name, rest)) = line.strip_prefix("RepositoryLicense(name: \"").and_then(swift_string) {
                let is_featured = rest.starts_with(", isFeatured: true");
                let body = rest.split_once("body: \"").and_then(|(_, body)| swift_string(body));
                read.licenses.extend(body.map(|(body, _)| License { name, is_featured, body }));
            }
        }
        read
    })
}

/// A Swift string literal's text, from after its opening quote, and what
/// follows its closing one.
fn swift_string(source: &str) -> Option<(String, &str)> {
    let mut text = String::new();
    let mut chars = source.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return Some((text, &source[at + 1..])),
            '\\' => match chars.next()?.1 {
                'n' => text.push('\n'),
                'r' => text.push('\r'),
                't' => text.push('\t'),
                '0' => text.push('\0'),
                'u' => {
                    let digits: String = chars.by_ref().map(|(_, c)| c).skip(1).take_while(|c| *c != '}').collect();
                    text.push(char::from_u32(u32::from_str_radix(&digits, 16).ok()?)?);
                }
                other => text.push(other),
            },
            c => text.push(c),
        }
    }
    None
}

/// The .gitignore templates' names, sorted.
pub fn git_ignore_names() -> impl Iterator<Item = &'static str> {
    templates().git_ignores.iter().map(|(name, _)| name.as_str())
}

fn git_ignore_text(name: &str) -> Option<&'static str> {
    templates().git_ignores.iter().find(|(n, _)| n == name).map(|(_, text)| text.as_str())
}

/// The licenses, by name.
pub fn licenses() -> &'static [License] {
    &templates().licenses
}

/// What a license's tokens are filled with.
struct LicenseFields<'a> {
    fullname: &'a str,
    email: &'a str,
    project: &'a str,
    year: &'a str,
}

/// The license with its tokens, written `[token]` or `{token}`, filled in.
fn license_text(license: &License, fields: &LicenseFields) -> String {
    let tokens = [("fullname", fields.fullname), ("email", fields.email), ("project", fields.project), ("description", ""), ("year", fields.year)];
    tokens.into_iter().fold(license.body.clone(), |body, (token, value)| {
        body.replace(&format!("[{token}]"), &format!("{{{token}}}")).replace(&format!("{{{token}}}"), value)
    })
}

/// What to create.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CreateRequest {
    /// The project's name in the README and the license.
    pub name: String,
    pub description: String,
    pub readme: bool,
    pub git_ignore: Option<String>,
    pub license: Option<String>,
}

/// The folder a repository named `name` goes in: a slash in the name makes
/// folders. None while either is empty.
pub fn new_repository_path(base: &str, name: &str) -> Option<PathBuf> {
    let (base, name) = (base.trim(), name.trim());
    if base.is_empty() || name.is_empty() {
        return None;
    }
    let mut path = PathBuf::from(base.trim_end_matches(['/', '\\']));
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => _ = path.pop(),
            // As text: pushing a drive would drop the base.
            part => {
                let mut text = path.into_os_string();
                text.push("\\");
                text.push(part);
                path = text.into();
            }
        }
    }
    Some(path)
}

/// What's at the folder a repository would be created in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Destination {
    pub is_repository: bool,
    pub is_inside_repository: bool,
    pub has_readme: bool,
    pub has_git_ignore: bool,
    pub has_license: bool,
}

pub fn check_destination(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Destination {
    let kind = repository_type(runtime, path, base).unwrap_or(RepositoryType::Missing);
    let is_top = match &kind {
        RepositoryType::Regular(top) => is_same_folder(top, path),
        RepositoryType::Bare => true,
        // Git won't say, so a .git is taken for one.
        RepositoryType::Unsafe(_) => path.join(".git").is_dir(),
        RepositoryType::Missing => false,
    };
    Destination {
        is_repository: is_top,
        is_inside_repository: matches!(kind, RepositoryType::Regular(_)) && !is_top,
        has_readme: path.join(README).exists(),
        has_git_ignore: path.join(GIT_IGNORE).exists(),
        has_license: path.join(LICENSE).exists(),
    }
}

fn is_same_folder(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// The files in a folder that git would list once it's a repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExistingFiles {
    pub count: usize,
    /// The ones creating can write, among them.
    pub readme: bool,
    pub git_ignore: bool,
    pub license: bool,
}

impl ExistingFiles {
    /// How many are left in Changes: all but those creating overwrites.
    pub fn uncommitted(&self, request: &CreateRequest) -> usize {
        let overwritten = [self.readme && request.readme, self.git_ignore && request.git_ignore.is_some(), self.license && request.license.is_some()];
        self.count.saturating_sub(overwritten.into_iter().filter(|o| *o).count())
    }
}

/// Lists the folder's files that would wait in Changes, with a template in
/// place of its top .gitignore. None for a folder that can't be listed.
pub fn existing_files(runtime: &GitRuntime, folder: &Path, git_ignore: Option<&str>, base: &ExecOptions) -> ExistingFiles {
    if !folder.is_dir() {
        return ExistingFiles::default();
    }
    list_existing(runtime, folder, git_ignore, base).unwrap_or_else(|error| {
        log::error!("Unable to list the existing files: {error}");
        ExistingFiles::default()
    })
}

fn list_existing(runtime: &GitRuntime, folder: &Path, git_ignore: Option<&str>, base: &ExecOptions) -> Result<ExistingFiles, GitError> {
    // The folder is listed as the work tree of an empty repository.
    let scratch = tempfile::Builder::new().prefix("espalier-create-").tempdir().map_err(io)?;
    let repository = scratch.path().join("repository");
    runtime.git(&["init", "--quiet", &repository.to_string_lossy()], scratch.path(), "initScratchRepository", base)?;
    let git_dir = format!("--git-dir={}", repository.join(".git").display());
    let work_tree = format!("--work-tree={}", folder.display());
    let mut args = vec![git_dir, work_tree, "ls-files".into(), "--others".into(), "--exclude-standard".into(), "-z".into()];
    if let Some(template) = git_ignore.and_then(git_ignore_text) {
        let excludes_path = scratch.path().join("gitignore");
        let mut excludes = template.as_bytes().to_vec();
        if excludes.last().is_some_and(|b| *b != b'\n') {
            excludes.push(b'\n');
        }
        if is_regular_file(&folder.join(GIT_IGNORE)) {
            args.push("--no-exclude-per-directory".into());
            let nested = nested_git_ignores(runtime, folder, &args, &excludes, &excludes_path, base)?;
            excludes.extend(patterns_by_depth(&nested));
        }
        std::fs::write(&excludes_path, excludes).map_err(io)?;
        args.push(format!("--exclude-from={}", excludes_path.display()));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let listed = runtime.git(&args, folder, "listExistingFiles", base)?.stdout;
    let paths: Vec<&[u8]> = listed.split(|b| *b == 0).filter(|p| !p.is_empty()).collect();
    let has = |name: &str| paths.iter().any(|p| p.eq_ignore_ascii_case(name.as_bytes()));
    Ok(ExistingFiles { count: paths.len(), readme: has(README), git_ignore: has(GIT_IGNORE), license: has(LICENSE) })
}

/// The .gitignore files below the top that git would read, with their
/// patterns made relative to the top. A negation can include a folder with
/// another in it, so they're listed until none is found.
fn nested_git_ignores(
    runtime: &GitRuntime,
    folder: &Path,
    args: &[String],
    template: &[u8],
    excludes_path: &Path,
    base: &ExecOptions,
) -> Result<BTreeMap<String, Vec<u8>>, GitError> {
    let mut nested = BTreeMap::new();
    let from = format!("--exclude-from={}", excludes_path.display());
    let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
    args.extend([from.as_str(), "--", ":(glob)**/.gitignore"]);
    loop {
        let mut excludes = template.to_vec();
        excludes.extend(patterns_by_depth(&nested));
        // Git reads a .gitignore that is ignored itself.
        excludes.extend(b"!.gitignore\n");
        std::fs::write(excludes_path, excludes).map_err(io)?;
        let listed = runtime.git(&args, folder, "listNestedGitIgnores", base)?;
        let mut includes_again = false;
        for path in listed.stdout_text().split('\0') {
            let Some((directory, _)) = path.rsplit_once('/') else { continue };
            if nested.contains_key(path) {
                continue;
            }
            let file = folder.join(path);
            // A pattern can't hold a line break.
            let is_read = !path.contains('\n') && is_regular_file(&file);
            let contents = if is_read { std::fs::read(&file).unwrap_or_default() } else { Vec::new() };
            let patterns = patterns_in(&contents, directory);
            includes_again |= patterns.split(|b| *b == b'\n').any(|p| p.first() == Some(&b'!'));
            nested.insert(path.to_string(), patterns);
        }
        if !includes_again {
            return Ok(nested);
        }
    }
}

/// Deeper files' patterns come last, so they win.
fn patterns_by_depth(nested: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut files: Vec<_> = nested.iter().collect();
    files.sort_by_key(|(path, _)| path.matches('/').count());
    files.into_iter().flat_map(|(_, patterns)| patterns.iter().copied()).collect()
}

/// A .gitignore's patterns, rewritten to apply from the top of the work
/// tree. One without a slash matches at any depth below its folder.
fn patterns_in(contents: &[u8], directory: &str) -> Vec<u8> {
    let mut prefix = Vec::new();
    for byte in directory.bytes() {
        if b"\\*?[]!#".contains(&byte) {
            prefix.push(b'\\');
        }
        prefix.push(byte);
    }
    let contents = contents.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(contents);
    let mut patterns = Vec::new();
    for line in contents.split(|b| *b == b'\n').filter(|l| l.first() != Some(&b'#')) {
        let line = without_trailing_spaces(line.strip_suffix(b"\r").unwrap_or(line));
        let (is_negated, pattern) = line.strip_prefix(b"!").map_or((false, line), |rest| (true, rest));
        let name = pattern.strip_suffix(b"/").unwrap_or(pattern);
        if name.is_empty() {
            continue;
        }
        if is_negated {
            patterns.push(b'!');
        }
        patterns.extend(&prefix);
        if name.contains(&b'/') {
            patterns.push(b'/');
            patterns.extend(pattern.strip_prefix(b"/").unwrap_or(pattern));
        } else {
            patterns.extend(b"/**/");
            patterns.extend(pattern);
        }
        patterns.push(b'\n');
    }
    patterns
}

/// Without the trailing spaces that aren't escaped, as git reads a pattern.
fn without_trailing_spaces(line: &[u8]) -> &[u8] {
    let mut spaces = None;
    let mut at = 0;
    while at < line.len() {
        match line[at] {
            b' ' => _ = spaces.get_or_insert(at),
            b'\\' => {
                at += 1;
                spaces = None;
            }
            _ => spaces = None,
        }
        at += 1;
    }
    &line[..spaces.unwrap_or(line.len())]
}

fn is_regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

fn io(error: std::io::Error) -> GitError {
    GitError::Parse(error.to_string())
}

/// Makes the folder, and a repository in it on the default branch for new
/// ones. Refuses a folder that is one already.
pub fn init_repository(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<(), GitError> {
    if !path.is_absolute() {
        return Err(GitError::Parse("Choose the folder for the repository by its full path.".into()));
    }
    if check_destination(runtime, path, base).is_repository {
        return Err(GitError::Parse(format!("{} is already a Git repository.", path.display())));
    }
    std::fs::create_dir_all(path).map_err(|error| {
        GitError::Parse(match error.kind() {
            std::io::ErrorKind::PermissionDenied => {
                "Couldn't create a folder at this path. You may not have permission to create folders here.".into()
            }
            _ => format!("Couldn't create the folder: {error}"),
        })
    })?;
    let options = ExecOptions { success_exit_codes: vec![0, 1], ..base.clone() };
    let configured = runtime.git(&["config", "--global", "init.defaultBranch"], path, "getDefaultBranch", &options)?;
    let configured = configured.stdout_text().trim().to_string();
    let branch = if configured.is_empty() { "main" } else { &configured };
    runtime.git(&["-c", &format!("init.defaultBranch={branch}"), "init"], path, "initGitRepository", base)?;
    Ok(())
}

/// Writes a new repository's files, each over the folder's own, and commits
/// just those as "Initial commit". A step that fails is among those
/// returned, and the rest go on.
pub fn fill_repository(runtime: &GitRuntime, path: &Path, request: &CreateRequest, year: i32, base: &ExecOptions) -> Result<Vec<String>, GitError> {
    let mut failures = Vec::new();
    let mut written = Vec::new();
    let mut write = |name: &'static str, text: Result<String, String>| {
        match text.and_then(|text| std::fs::write(path.join(name), text).map_err(|e| format!("Couldn't write {name}: {e}"))) {
            Ok(()) => written.push(name),
            Err(message) => failures.push(message),
        }
    };
    if request.readme {
        let description = if request.description.is_empty() { String::new() } else { format!("{}\n", request.description) };
        write(README, Ok(format!("# {}\n{description}", request.name)));
    }
    if let Some(name) = &request.git_ignore {
        write(GIT_IGNORE, git_ignore_text(name).map(String::from).ok_or_else(|| format!("Unknown gitignore: {name}.")));
    }
    if let Some(name) = &request.license {
        let license = licenses().iter().find(|l| l.name == *name).ok_or_else(|| format!("Unknown license: {name}."));
        write(LICENSE, license.map(|license| {
            let author = runtime.git(&["var", "GIT_AUTHOR_IDENT"], path, "getAuthorIdentity", base).ok();
            let author = author.and_then(|o| crate::working::parse_author(&o.stdout_text())).unwrap_or_default();
            license_text(license, &LicenseFields { fullname: &author.0, email: &author.1, project: &request.name, year: &year.to_string() })
        }));
    }
    if !request.description.is_empty() {
        if let Err(error) = std::fs::write(path.join(".git").join("description"), format!("{}\n", request.description)) {
            failures.push(format!("Couldn't write the description: {error}"));
        }
    }
    if written.is_empty() {
        return Ok(failures);
    }
    let status = get_status(runtime, path, true)?.ok_or_else(|| GitError::Parse("Unable to read the status of the new repository.".into()))?;
    // A file written over one named in another case keeps that name.
    let files: Vec<FileToCommit> = written
        .into_iter()
        .filter_map(|name| status.files.iter().find(|f| f.path == name).or_else(|| status.files.iter().find(|f| f.path.eq_ignore_ascii_case(name))))
        .map(|file| FileToCommit { file: file.clone(), lines: None })
        .collect();
    if !files.is_empty() {
        if let Err(error) = create_commit(runtime, path, "Initial commit", &files, base) {
            failures.push(describe_error(&error));
        }
    }
    Ok(failures)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_templates_read_whole() {
        assert!(git_ignore_text("Node").unwrap().contains("\nnode_modules/\n"));
        // One with quotes in its name, and one ending without a line break.
        assert!(licenses().iter().any(|l| l.name == "BSD 2-Clause \"Simplified\" License" && l.body.ends_with('\n')));
        assert!(git_ignore_text("AL").unwrap().ends_with("TestResults.xml"));
        let entries = TEMPLATE_SOURCE.lines().filter(|l| l.starts_with("        (\"") || l.starts_with("        RepositoryLicense(")).count();
        assert_eq!(git_ignore_names().count() + licenses().len(), entries);
    }

    #[test]
    fn a_license_is_filled_in_as_it_is() {
        let license = License { name: String::new(), is_featured: false, body: "(c) [year] [fullname] <{email}>\n{project}: [description]\n[year]\n".into() };
        let fields = LicenseFields { fullname: "Jo $& Bloggs", email: "jo@example.com", project: "app", year: "2026" };
        assert_eq!(license_text(&license, &fields), "(c) 2026 Jo $& Bloggs <jo@example.com>\napp: \n2026\n");
    }

    #[test]
    fn a_name_stays_in_its_folder() {
        let path = |name| new_repository_path("C:\\work\\", name).map(|p| p.display().to_string());
        assert_eq!(path("tides").as_deref(), Some("C:\\work\\tides"));
        assert_eq!(path("octo-org/website").as_deref(), Some("C:\\work\\octo-org\\website"));
        assert_eq!(path("/tides/").as_deref(), Some("C:\\work\\tides"));
        assert_eq!(path("D:\\tides").as_deref(), Some("C:\\work\\D:\\tides"));
        assert_eq!(path("  "), None);
        assert_eq!(new_repository_path(" ", "tides"), None);
    }

    #[test]
    fn patterns_apply_from_the_top() {
        let patterns = |text: &str| String::from_utf8(patterns_in(text.as_bytes(), "a [1]")).unwrap();
        assert_eq!(patterns("# note\n\n*.o\r\n!keep.o\n/top\nx/y\nout/\n"), "a \\[1\\]/**/*.o\n!a \\[1\\]/**/keep.o\na \\[1\\]/top\na \\[1\\]/x/y\na \\[1\\]/**/out/\n");
        assert_eq!(patterns("one  \ntwo\\ \nthree\\  \n"), "a \\[1\\]/**/one\na \\[1\\]/**/two\\ \na \\[1\\]/**/three\\ \n");
    }
}
