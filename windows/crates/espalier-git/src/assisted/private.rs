//! The private repository an assisted commit works in: a git directory of
//! its own over the repository's objects, so trees and commits are made
//! without touching its index or branches. And the checks that the
//! repository is still as it was (AssistedCommitRepository.swift).

use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::{failed, valid_path, Assisted, AssistedError, FileState, Head, Origin};
use crate::runner::{ExecOptions, GitOutput, GitRuntime};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TreeEntry {
    pub mode: String,
    pub sha: String,
}

/// Forward slashes, which git's configuration and environment take.
fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn first_line(out: &GitOutput) -> String {
    out.stdout_text().trim_end_matches(['\r', '\n']).to_string()
}

fn read_optional(path: &Path) -> Assisted<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Assisted<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::File::create_new(path)?.write_all(bytes)?;
    Ok(())
}

// MARK: - The index

/// The index file's bytes, None while there's none.
#[derive(Clone, Debug, Default)]
pub(crate) struct IndexState {
    pub bytes: Option<Vec<u8>>,
    pub modified: Option<SystemTime>,
}

impl IndexState {
    pub fn read(path: &Path) -> Assisted<Self> {
        let bytes = read_optional(path)?;
        let modified = fs::metadata(path).and_then(|m| m.modified()).ok();
        Ok(Self { bytes, modified })
    }

    /// Whether both hold the same entries. A refresh rewrites the index
    /// with only the files' times changed.
    pub fn matches(&self, other: &Self, id_size: usize) -> bool {
        match (&self.bytes, &other.bytes) {
            (None, None) => true,
            (Some(a), Some(b)) => a == b || entries(a, id_size).is_some_and(|a| Some(a) == entries(b, id_size)),
            _ => false,
        }
    }
}

/// Path, mode, object, and the flags that aren't about its size on disk.
type IndexEntry = (Vec<u8>, u32, Vec<u8>, u16, u16);

/// An index's entries (versions 2 to 4). None for one that can't be read
/// here, as a split index, whose entries are in another file.
fn entries(data: &[u8], id_size: usize) -> Option<Vec<IndexEntry>> {
    let word = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let half = |at: usize| Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?));
    let end = data.len().checked_sub(id_size)?;
    let version = word(4)?;
    if !data.starts_with(b"DIRC") || !(2..=4).contains(&version) {
        return None;
    }
    let mut found: Vec<IndexEntry> = Vec::new();
    let mut offset = 12;
    let mut previous: Vec<u8> = Vec::new();
    for _ in 0..word(8)? {
        let mode = word(offset + 24)?;
        let id = data.get(offset + 40..offset + 40 + id_size)?.to_vec();
        let flags = half(offset + 40 + id_size)?;
        let mut cursor = offset + 42 + id_size;
        let mut extended = 0;
        if flags & 0x4000 != 0 {
            extended = half(cursor)?;
            cursor += 2;
        }
        let mut path = Vec::new();
        if version == 4 {
            // How many bytes of the previous path to drop, as git writes it.
            let mut byte = *data.get(cursor)?;
            cursor += 1;
            let mut strip = usize::from(byte & 0x7F);
            while byte & 0x80 != 0 {
                byte = *data.get(cursor)?;
                cursor += 1;
                strip = strip.checked_add(1)?.checked_mul(128)? + usize::from(byte & 0x7F);
            }
            path = previous[..previous.len().checked_sub(strip)?].to_vec();
        }
        let length = data.get(cursor..end)?.iter().position(|b| *b == 0)?;
        path.extend(&data[cursor..cursor + length]);
        let terminator = cursor + length;
        // One to eight NULs pad an entry to a multiple of eight bytes.
        offset = if version == 4 { terminator + 1 } else { offset + ((terminator - offset + 8) & !7) };
        previous.clone_from(&path);
        found.push((path, mode, id, flags & 0xB000, extended & 0x6000));
    }
    while offset + 8 <= end {
        if &data[offset..offset + 4] == b"link" {
            return None;
        }
        offset += 8 + word(offset + 4)? as usize;
    }
    (offset == end).then_some(found)
}

// MARK: - The repository

impl Origin {
    pub fn read(rt: &GitRuntime, path: &Path, base: &ExecOptions) -> Assisted<Self> {
        let ask = |args: &[&str]| -> Assisted<String> { Ok(first_line(&rt.git(args, path, "assistedCommitRoot", base)?)) };
        let root = PathBuf::from(ask(&["rev-parse", "--show-toplevel"])?);
        if root.canonicalize()? != path.canonicalize()? {
            return failed("Assisted commits need the repository's top folder.");
        }
        if ask(&["rev-parse", "--show-ref-format"])? != "files" {
            return failed("Assisted commits need a repository that stores refs as files.");
        }
        let git_dir = PathBuf::from(ask(&["rev-parse", "--absolute-git-dir"])?);
        let zero = "0".repeat(if ask(&["rev-parse", "--show-object-format"])? == "sha256" { 64 } else { 40 });
        let mut origin = Self {
            rt: rt.clone(),
            root,
            options: base.clone(),
            head_bytes: fs::read(git_dir.join("HEAD"))?,
            git_dir,
            index_path: PathBuf::new(),
            index: IndexState::default(),
            head: Head { branch: None, sha: None },
            zero,
            files: Vec::new(),
        };
        origin.index_path = origin.git_path("index")?;
        origin.index = IndexState::read(&origin.index_path)?;
        origin.head = origin.read_head()?;
        Ok(origin)
    }

    pub fn git(&self, args: &[&str], codes: &[i32]) -> Assisted<GitOutput> {
        let options = ExecOptions { success_exit_codes: codes.to_vec(), ..self.options.clone() };
        Ok(self.rt.git(args, &self.root, "assistedCommit", &options)?)
    }

    pub fn git_path(&self, name: &str) -> Assisted<PathBuf> {
        Ok(PathBuf::from(first_line(&self.git(&["rev-parse", "--path-format=absolute", "--git-path", name], &[0])?)))
    }

    /// The ref the commits move: the branch, or a detached HEAD.
    pub fn moved_ref(&self) -> &str {
        self.head.branch.as_deref().unwrap_or("HEAD")
    }

    pub fn commit_at(&self, reference: &str) -> Assisted<Option<String>> {
        let out = self.git(&["rev-parse", "--verify", "--quiet", "--end-of-options", &format!("{reference}^{{commit}}")], &[0, 1])?;
        Ok((out.exit_code == 0).then(|| first_line(&out)))
    }

    pub fn read_head(&self) -> Assisted<Head> {
        let symbolic = |name: &str| self.git(&["symbolic-ref", "--quiet", "--no-recurse", name], &[0, 1, 128]);
        let out = symbolic("HEAD")?;
        let branch = (out.exit_code == 0).then(|| first_line(&out));
        if let Some(branch) = &branch {
            if !branch.starts_with("refs/heads/") {
                return failed("Assisted commits need a branch or a detached HEAD.");
            }
            if symbolic(branch)?.exit_code == 0 {
                return failed("Assisted commits don't support a branch that points at another branch.");
            }
        }
        let sha = self.commit_at("HEAD")?;
        if branch.is_none() && sha.is_none() {
            return failed("There's no commit to build on.");
        }
        Ok(Head { branch, sha })
    }

    /// Fails unless HEAD is still on its branch, which is at `tip`.
    pub fn verify_head(&self, tip: Option<&str>) -> Assisted<()> {
        let head = self.read_head()?;
        let is_same_file = head.branch.is_none() || fs::read(self.git_dir.join("HEAD"))? == self.head_bytes;
        if head.branch != self.head.branch || head.sha.as_deref() != tip || !is_same_file {
            return failed("The branch or the repository changed during the assisted commit.");
        }
        Ok(())
    }

    pub fn index_is(&self, expected: &IndexState) -> Assisted<bool> {
        Ok(IndexState::read(&self.index_path)?.matches(expected, self.zero.len() / 2))
    }

    pub fn verify_index(&self, expected: &IndexState) -> Assisted<()> {
        if self.index_is(expected)? { Ok(()) } else { failed("The repository's index changed during the assisted commit.") }
    }

    /// The file as it is. One reached through a link isn't the
    /// repository's.
    pub fn read_file(&self, path: &str) -> Assisted<FileState> {
        valid_path(path)?;
        let changed = || AssistedError::Failed(format!("“{path}” changed during the assisted commit."));
        let mut full = self.root.clone();
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            full.push(part);
            let info = match fs::symlink_metadata(&full) {
                Ok(info) => info,
                Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => return Ok(FileState::Missing),
                Err(error) => return Err(error.into()),
            };
            if parts.peek().is_some() {
                if !info.is_dir() {
                    return Err(changed());
                }
                continue;
            }
            if info.is_dir() {
                return Ok(FileState::Directory);
            }
            let is_link = info.is_symlink();
            let bytes = if is_link { fs::read_link(&full).map(|to| to.to_string_lossy().into_owned().into_bytes()) } else { fs::read(&full) };
            let bytes = bytes.map_err(|_| changed())?;
            let after = fs::symlink_metadata(&full).map_err(|_| changed())?;
            if (after.modified().ok(), after.len()) != (info.modified().ok(), info.len()) {
                return Err(changed());
            }
            return Ok(FileState::File { bytes, modified: info.modified().ok(), is_link });
        }
        Ok(FileState::Missing)
    }

    /// Fails when a selected file isn't as it was captured.
    pub fn verify_files(&self) -> Assisted<()> {
        for (path, state) in &self.files {
            if &self.read_file(path)? != state {
                return failed(format!("“{path}” changed during the assisted commit."));
            }
        }
        Ok(())
    }

    /// Fails while git is in the middle of something.
    pub fn ensure_idle(&self) -> Assisted<()> {
        let replacements = self.git(&["for-each-ref", "--count=1", "--format=%(refname)", "refs/replace/"], &[0])?;
        if !replacements.stdout.is_empty() || self.git_path("info/grafts")?.exists() {
            return failed("Assisted commits don't support replacement refs or grafted history.");
        }
        let states = ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply", "sequencer", "BISECT_LOG"];
        if states.iter().any(|name| self.git_dir.join(name).exists()) {
            return failed("Finish or abort what Git is in the middle of first.");
        }
        if !self.git(&["ls-files", "--unmerged", "-z"], &[0])?.stdout.is_empty() {
            return failed("Resolve the repository's conflicts first.");
        }
        Ok(())
    }
}

// MARK: - The private repository

pub(super) struct Private {
    pub folder: tempfile::TempDir,
    rt: GitRuntime,
    root: PathBuf,
    options: ExecOptions,
    no_hooks: String,
}

impl Private {
    pub fn make(origin: &Origin) -> Assisted<Self> {
        let folder = tempfile::Builder::new().prefix("espalier-assisted-commit-").tempdir()?;
        let dir = folder.path();
        let config = origin.git(&["config", "--null", "--list", "--includes"], &[0])?;
        let mut text = String::new();
        let mut has_lfs_storage = false;
        for item in config.stdout_text().split_terminator('\0') {
            let (key, value) = item.split_once('\n').map_or((item, None), |(k, v)| (k, Some(v)));
            has_lfs_storage |= key.eq_ignore_ascii_case("lfs.storage");
            text += &config_entry(key, value)?;
        }
        let hooks = slashed(&origin.git_path("hooks")?);
        // The private refs must never let git prune objects the
        // repository's own refs use.
        text += &format!(
            "[core]\n\tbare = false\n\tsplitIndex = false\n\tfsmonitor = false\n\tuntrackedCache = false\n\thooksPath = \"{}\"\n\
             [extensions]\n\tworktreeConfig = false\n[gc]\n\tauto = 0\n\tautoDetach = false\n[maintenance]\n\tauto = false\n",
            quoted(&hooks)
        );
        if !has_lfs_storage {
            let common = first_line(&origin.git(&["rev-parse", "--path-format=absolute", "--git-common-dir"], &[0])?);
            text += &format!("[lfs]\n\tstorage = \"{}/lfs\"\n", quoted(&common.replace('\\', "/")));
        }
        write_new(&dir.join("config"), text.as_bytes())?;
        write_new(&dir.join("HEAD"), &origin.head_bytes)?;
        write_new(&dir.join("empty-config"), b"")?;
        fs::create_dir_all(dir.join("refs"))?;
        fs::create_dir_all(dir.join("info"))?;

        let refs = origin.git(&["for-each-ref", "--format=%(objectname)%00%(refname)%00%(symref)"], &[0])?.stdout_text();
        let mut packed = String::new();
        for row in refs.lines() {
            let fields: Vec<&str> = row.split('\0').collect();
            let [sha, name, target] = fields[..] else { return failed("Espalier couldn't copy the repository's refs.") };
            if !name.starts_with("refs/") || name.contains("..") {
                return failed("Espalier couldn't copy the repository's refs.");
            }
            let is_per_worktree = ["refs/bisect/", "refs/worktree/", "refs/rewritten/"].iter().any(|p| name.starts_with(p));
            if target.is_empty() && !is_per_worktree {
                packed += &format!("{sha} {name}\n");
            } else {
                let value = if target.is_empty() { format!("{sha}\n") } else { format!("ref: {target}\n") };
                write_new(&dir.join(name), value.as_bytes())?;
            }
        }
        write_new(&dir.join("packed-refs"), packed.as_bytes())?;
        for name in ["info/attributes", "info/exclude", "shallow"] {
            if let Some(bytes) = read_optional(&origin.git_path(name)?)? {
                write_new(&dir.join(name), &bytes)?;
            }
        }

        let mut options = origin.options.clone();
        let empty = slashed(&dir.join("empty-config"));
        for (key, value) in [
            ("GIT_DIR", slashed(dir)),
            ("GIT_COMMON_DIR", slashed(dir)),
            ("GIT_WORK_TREE", slashed(&origin.root)),
            ("GIT_INDEX_FILE", slashed(&dir.join("index"))),
            ("GIT_OBJECT_DIRECTORY", slashed(&origin.git_path("objects")?)),
            ("GIT_CONFIG_GLOBAL", empty.clone()),
            ("GIT_CONFIG_SYSTEM", empty),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            ("GIT_CONFIG_COUNT", "0".into()),
            ("GIT_CONFIG_PARAMETERS", String::new()),
            ("GIT_SHALLOW_FILE", slashed(&dir.join("shallow"))),
            ("GIT_NO_REPLACE_OBJECTS", "1".into()),
            ("GIT_GRAFT_FILE", slashed(&dir.join("info/grafts"))),
        ] {
            options.env.insert(key.into(), Some(value));
        }
        for key in ["GIT_CONFIG", "GIT_NAMESPACE"] {
            options.env.insert(key.into(), None);
        }
        let no_hooks = format!("core.hooksPath={}", slashed(&dir.join("no-hooks")));
        Ok(Self { rt: origin.rt.clone(), root: origin.root.clone(), options, no_hooks, folder })
    }

    /// Runs git with the repository's hooks.
    pub fn git(&self, args: &[&str], stdin: Option<Vec<u8>>) -> Assisted<GitOutput> {
        Ok(self.rt.git(args, &self.root, "assistedCommitPrivate", &ExecOptions { stdin, ..self.options.clone() })?)
    }

    /// Runs git on another index, with no hooks.
    pub fn git_on(&self, index: &Path, args: &[&str], stdin: Option<Vec<u8>>) -> Assisted<GitOutput> {
        let mut options = ExecOptions { stdin, ..self.options.clone() };
        options.env.insert("GIT_INDEX_FILE".into(), Some(slashed(index)));
        let args: Vec<&str> = ["-c", &self.no_hooks].into_iter().chain(args.iter().copied()).collect();
        Ok(self.rt.git(&args, &self.root, "assistedCommitIndex", &options)?)
    }

    /// The index the commits are made from.
    pub fn index(&self) -> PathBuf {
        self.folder.path().join("index")
    }

    fn scratch(&self) -> PathBuf {
        self.folder.path().join("scratch-index")
    }

    /// `base` with each path set to its entry, or removed.
    pub fn write_tree(&self, base: &str, updates: &[(String, Option<TreeEntry>)]) -> Assisted<String> {
        let index = self.scratch();
        self.git_on(&index, &["read-tree", base], None)?;
        if !updates.is_empty() {
            let zero = "0".repeat(base.len());
            let mut info: String = updates.iter().map(|(path, _)| format!("0 {zero}\t{path}\0")).collect();
            for (path, entry) in updates {
                if let Some(entry) = entry {
                    info += &format!("{} {}\t{path}\0", entry.mode, entry.sha);
                }
            }
            self.git_on(&index, &["update-index", "-z", "--index-info"], Some(info.into_bytes()))?;
        }
        self.tree_of_index(&index)
    }

    pub fn tree_of_index(&self, index: &Path) -> Assisted<String> {
        Ok(first_line(&self.git_on(index, &["write-tree"], None)?))
    }

    pub fn hash_blob(&self, bytes: Vec<u8>) -> Assisted<String> {
        Ok(first_line(&self.git(&["hash-object", "-w", "--stdin", "--no-filters"], Some(bytes))?))
    }

    pub fn blob(&self, entry: Option<&TreeEntry>) -> Assisted<Vec<u8>> {
        entry.map_or(Ok(Vec::new()), |e| Ok(self.git(&["cat-file", "blob", &e.sha], None)?.stdout))
    }

    pub fn tree_of(&self, commit: Option<&str>) -> Assisted<String> {
        Ok(first_line(&match commit {
            Some(sha) => self.git(&["rev-parse", "--verify", "--end-of-options", &format!("{sha}^{{tree}}")], None)?,
            None => self.git(&["mktree"], Some(Vec::new()))?,
        }))
    }

    pub fn tip(&self) -> Assisted<Option<String>> {
        let options = ExecOptions { success_exit_codes: vec![0, 1], ..self.options.clone() };
        let out = self.rt.git(&["rev-parse", "--verify", "--quiet", "--end-of-options", "HEAD^{commit}"], &self.root, "assistedCommitPrivateTip", &options)?;
        Ok((out.exit_code == 0).then(|| first_line(&out)))
    }

    /// The files of `tree` at `paths`.
    pub fn tree_entries(&self, tree: &str, paths: &[&str]) -> Assisted<HashMap<String, TreeEntry>> {
        if paths.is_empty() {
            return Ok(HashMap::new());
        }
        // The whole tree: many paths don't fit in a command line.
        let args = ["ls-tree", "-r", "-z", "--full-tree", tree];
        let mut found = HashMap::new();
        for record in self.git(&args, None)?.stdout_text().split_terminator('\0') {
            let Some((about, path)) = record.split_once('\t').filter(|(_, path)| paths.contains(path)) else { continue };
            let fields: Vec<&str> = about.split(' ').collect();
            let [mode, "blob", sha] = fields[..] else {
                return failed(format!("“{path}” is a submodule, which assisted commits don't support."));
            };
            found.insert(path.to_string(), TreeEntry { mode: mode.into(), sha: sha.into() });
        }
        Ok(found)
    }

    /// `paths` as an ordinary commit stages them: with their filters, line
    /// endings, and modes.
    pub fn cleaned_entries(&self, paths: &[&str], base: &str) -> Assisted<HashMap<String, TreeEntry>> {
        if paths.is_empty() {
            return Ok(HashMap::new());
        }
        let index = self.scratch();
        self.git_on(&index, &["read-tree", base], None)?;
        let list = paths.iter().flat_map(|p| p.bytes().chain([0])).collect();
        self.git_on(&index, &["update-index", "--add", "--remove", "--replace", "-z", "--stdin"], Some(list))?;
        let mut found = HashMap::new();
        for record in self.git_on(&index, &["ls-files", "--stage", "-z"], None)?.stdout_text().split_terminator('\0') {
            let Some((about, path)) = record.split_once('\t').filter(|(_, path)| paths.contains(path)) else { continue };
            let mut fields = about.split(' ');
            if let (Some(mode), Some(sha)) = (fields.next(), fields.next()) {
                found.insert(path.to_string(), TreeEntry { mode: mode.into(), sha: sha.into() });
            }
        }
        Ok(found)
    }
}

/// A `git config --list` entry as a section of a configuration file.
fn config_entry(key: &str, value: Option<&str>) -> Assisted<String> {
    let is_name = |name: &str| name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let parts = key.split_once('.').zip(key.rsplit_once('.'));
    let Some(((section, _), (front, name))) = parts.filter(|((section, _), (_, name))| is_name(section) && is_name(name)) else {
        return failed(format!("Espalier can't copy the Git configuration key “{key}”."));
    };
    if section.eq_ignore_ascii_case("include") || section.eq_ignore_ascii_case("includeif") {
        return Ok(String::new());
    }
    let subsection = front.get(section.len() + 1..).map(|s| format!(" \"{}\"", quoted(s))).unwrap_or_default();
    let value = value.map(|v| format!(" = \"{}\"", quoted(v))).unwrap_or_default();
    Ok(format!("[{section}{subsection}]\n\t{name}{value}\n"))
}

fn quoted(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\t', "\\t")
}
