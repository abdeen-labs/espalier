//! Commits made with AI: the selected changes are frozen as units (a hunk,
//! or a whole file that can't be split), a plan groups the units into
//! commits, and each commit's tree is made and checked before any commit is
//! (AssistedCommitSnapshot.swift). Nothing here talks to a model.

mod execute;
mod private;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use crate::changes::{literal_pathspec, parse_unified_diff, DiffLine, DiffLineKind, FileDiff};
use crate::diffs::DiffContent;
use crate::discard::is_submodule;
use crate::runner::{ExecOptions, GitRuntime};
use crate::status::AppFileStatusKind;
use crate::working::{hunk_old_start, hunks, CommitOptions, FileToCommit, SelectionKind};
use crate::GitError;

pub use execute::AssistedTransaction;
use private::{IndexState, Private, TreeEntry};

/// A file larger than this, with its version in HEAD, stays whole.
const MAX_SPLITTABLE: usize = 4 * 1024 * 1024;
/// Diffs over these are left out: the model gets the file's name only.
const MAX_FILE_DIFF: usize = 64 * 1024;
const MAX_DIFF_LINE: usize = 2 * 1024;
const MAX_SELECTION_DIFF: usize = 256 * 1024;

/// Why an assisted commit stopped.
#[derive(Debug)]
pub enum AssistedError {
    Cancelled,
    /// The repository is as it was, or its changes aren't the run's.
    Failed(String),
    /// The plan's commits can't be made in their order: one commit can.
    UnsafePlan(String),
    /// Something else moved the branch or the index, so not everything
    /// could be undone. Undoing can be tried again.
    RecoveryNeeded(String, Box<AssistedTransaction>),
}

impl From<GitError> for AssistedError {
    fn from(error: GitError) -> Self {
        // What git or a hook said is the most use.
        match error {
            GitError::Failed { stderr, .. } if !stderr.trim().is_empty() => Self::Failed(stderr.trim().into()),
            error => Self::Failed(error.to_string()),
        }
    }
}

impl From<std::io::Error> for AssistedError {
    fn from(error: std::io::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

pub(crate) type Assisted<T> = Result<T, AssistedError>;

fn failed<T>(message: impl Into<String>) -> Assisted<T> {
    Err(AssistedError::Failed(message.into()))
}

/// Where a run is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssistedProgress {
    Capturing,
    Validating,
    Committing { index: usize, total: usize, title: String },
    RollingBack,
}

/// What a run reports to, and what stops it.
#[derive(Clone, Copy)]
pub struct AssistedRun<'a> {
    pub cancelled: &'a AtomicBool,
    pub progress: &'a dyn Fn(AssistedProgress),
}

impl AssistedRun<'_> {
    pub(crate) fn check(&self) -> Assisted<()> {
        if self.cancelled.load(Ordering::Relaxed) { Err(AssistedError::Cancelled) } else { Ok(()) }
    }
}

/// A part of the selection that goes into one commit whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssistedUnit {
    pub id: String,
    /// The whole file, rather than one of its hunks.
    pub is_atomic: bool,
    pub path: String,
    pub old_path: Option<String>,
    /// "added", "modified", "deleted", "renamed", or "copied".
    pub change: &'static str,
    /// None for a file that's binary or too large.
    pub diff: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedCommit {
    pub title: String,
    pub description: Option<String>,
    pub units: Vec<String>,
}

/// A plan whose every commit's tree was made.
pub struct ValidPlan {
    commits: Vec<PlannedCommit>,
    trees: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileState {
    Missing,
    Directory,
    File { bytes: Vec<u8>, modified: Option<SystemTime>, is_link: bool },
}

struct FrozenHunk {
    id: String,
    /// The lines of HEAD's file it replaces.
    start: usize,
    end: usize,
    replacement: Vec<u8>,
}

struct FrozenFile {
    path: String,
    /// The path a rename leaves.
    removed: Option<String>,
    /// What the commits leave at `path`: None deletes it.
    selected: Option<TreeEntry>,
    base_bytes: Vec<u8>,
    atomic: Option<String>,
    hunks: Vec<FrozenHunk>,
}

impl FrozenFile {
    fn updates(&self, entry: Option<TreeEntry>) -> Vec<(String, Option<TreeEntry>)> {
        let removed = self.removed.iter().map(|p| (p.clone(), None));
        removed.chain([(self.path.clone(), entry)]).collect()
    }
}

/// HEAD: the branch it's on, and its commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Head {
    pub branch: Option<String>,
    pub sha: Option<String>,
}

/// The repository as it was captured, which each step checks it still is.
pub(crate) struct Origin {
    pub rt: GitRuntime,
    pub root: PathBuf,
    pub options: ExecOptions,
    pub git_dir: PathBuf,
    pub index_path: PathBuf,
    pub index: IndexState,
    pub head_bytes: Vec<u8>,
    pub head: Head,
    pub zero: String,
    /// The selected files as they were on disk.
    pub files: Vec<(String, FileState)>,
}

/// The selected changes, frozen.
pub struct AssistedSnapshot {
    pub id: String,
    pub units: Vec<AssistedUnit>,
    origin: Origin,
    private: Private,
    how: CommitOptions,
    files: Vec<FrozenFile>,
    base_tree: String,
    selected_tree: String,
}

/// A random name: the hasher's keys are the system's.
fn random_hex(length: usize) -> String {
    use std::hash::{BuildHasher, RandomState};
    let mut text = String::new();
    while text.len() < length {
        text += &format!("{:016x}", RandomState::new().hash_one(text.len()));
    }
    text.truncate(length);
    text
}

fn split_lines(bytes: &[u8]) -> Vec<&[u8]> {
    bytes.split_inclusive(|b| *b == b'\n').collect()
}

fn is_text(bytes: &[u8]) -> bool {
    !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok()
}

fn line_bytes(line: &DiffLine) -> Vec<u8> {
    let mut bytes = line.text.clone().into_bytes();
    if !line.no_trailing_newline {
        bytes.push(b'\n');
    }
    bytes
}

/// A hunk's first line in the old file, from 0, and how many of its lines
/// the hunk covers.
fn old_range(header: &DiffLine, lines: &[DiffLine]) -> (usize, usize) {
    let count = lines.iter().filter(|l| l.kind != DiffLineKind::Add).count();
    let start = usize::try_from(hunk_old_start(&header.text)).unwrap_or(0);
    (if count == 0 { start } else { start.saturating_sub(1) }, count)
}

fn valid_path(path: &str) -> Assisted<()> {
    let is_bad = |part: &str| part.is_empty() || part == "." || part == ".." || part.eq_ignore_ascii_case(".git");
    if path.contains(['\0', '\\']) || path.split('/').any(is_bad) {
        return failed(format!("“{path}” can't be committed this way."));
    }
    Ok(())
}

fn check_selection(files: &[FileToCommit]) -> Assisted<()> {
    let paths: HashSet<&str> = files.iter().map(|f| f.file.path.as_str()).collect();
    if paths.len() != files.len() {
        return failed("A file is selected twice.");
    }
    let mut renamed = HashSet::new();
    for FileToCommit { file, .. } in files {
        valid_path(&file.path)?;
        if let Some(old) = &file.old_path {
            valid_path(old)?;
        }
        if file.status.kind() == AppFileStatusKind::Conflicted {
            return failed(format!("Resolve the conflicts in “{}” first.", file.path));
        }
        if is_submodule(file) {
            return failed(format!("Assisted commits don't include submodules. Commit “{}” on its own.", file.path));
        }
        if let (AppFileStatusKind::Renamed, Some(old)) = (file.status.kind(), &file.old_path) {
            if paths.contains(old.as_str()) || !renamed.insert(old) {
                return failed("Renames that overlap can't be committed separately.");
            }
        }
    }
    Ok(())
}

/// HEAD's file with the selected lines of `diff` changed. The selection is
/// of `seen`, the diff the user saw, whose changed lines must be `diff`'s.
fn selected_text(base: &[u8], diff: &FileDiff, seen: &FileDiff, is_selected: impl Fn(usize) -> bool, path: &str) -> Assisted<Vec<u8>> {
    let mismatch = || AssistedError::Failed(format!("The selected lines of “{path}” don't match the file. Refresh the changes and select them again."));
    let changed = |diff: &FileDiff| -> Vec<(usize, DiffLineKind, String)> {
        // A diff against nothing shows line endings git converts.
        diff.lines.iter().enumerate().filter(|(_, l)| l.is_change()).map(|(i, l)| (i, l.kind, l.text.trim_end_matches('\r').to_string())).collect()
    };
    let (ours, theirs) = (changed(diff), changed(seen));
    if ours.len() != theirs.len() || ours.iter().zip(&theirs).any(|(a, b)| (a.1, &a.2) != (b.1, &b.2)) {
        return Err(mismatch());
    }
    let selected: HashSet<usize> = ours.iter().zip(&theirs).filter(|(_, seen)| is_selected(seen.0)).map(|(line, _)| line.0).collect();

    let base = split_lines(base);
    let mut result: Vec<u8> = Vec::new();
    let append = |result: &mut Vec<u8>, bytes: &[u8]| {
        // A line without its newline would join the next one.
        if !bytes.is_empty() && result.last().is_some_and(|b| *b != b'\n') {
            return failed(format!("Select all of the change to the last line of “{path}”, or none of it."));
        }
        result.extend_from_slice(bytes);
        Ok(())
    };
    let mut cursor = 0;
    for (at, lines) in hunks(diff) {
        let (start, _) = old_range(&diff.lines[at], lines);
        if start < cursor || start > base.len() {
            return Err(mismatch());
        }
        for line in &base[cursor..start] {
            append(&mut result, line)?;
        }
        cursor = start;
        for (offset, line) in lines.iter().enumerate() {
            let bytes = line_bytes(line);
            if line.kind != DiffLineKind::Add {
                if base.get(cursor) != Some(&bytes.as_slice()) {
                    return Err(mismatch());
                }
                cursor += 1;
            }
            let is_selected = selected.contains(&(at + 1 + offset));
            if line.kind == DiffLineKind::Context || is_selected == (line.kind == DiffLineKind::Add) {
                append(&mut result, &bytes)?;
            }
        }
    }
    for line in &base[cursor..] {
        append(&mut result, line)?;
    }
    Ok(result)
}

impl AssistedSnapshot {
    /// Freezes `files` as they are now. Only a temporary folder and the
    /// object database are written.
    pub fn capture(rt: &GitRuntime, path: &Path, files: &[FileToCommit], how: &CommitOptions, base: &ExecOptions, run: AssistedRun) -> Assisted<Self> {
        run.check()?;
        check_selection(files)?;
        if files.is_empty() && !how.allow_empty {
            return failed("Select the changes to commit.");
        }
        (run.progress)(AssistedProgress::Capturing);
        let mut origin = Origin::read(rt, path, base)?;
        origin.ensure_idle()?;
        let private = Private::make(&origin)?;

        let base_tree = private.tree_of(origin.head.sha.as_deref())?;
        let mut lookup: Vec<&str> = files.iter().map(|f| f.file.path.as_str()).collect();
        lookup.extend(files.iter().filter_map(|f| f.file.old_path.as_deref()));
        let base_entries = private.tree_entries(&base_tree, &lookup)?;
        for f in files {
            let state = origin.read_file(&f.file.path)?;
            if f.file.status.kind() != AppFileStatusKind::Deleted && !matches!(state, FileState::File { .. }) {
                return failed(format!("“{}” is missing or is a folder. Refresh the changes and try again.", f.file.path));
            }
            origin.files.push((f.file.path.clone(), state));
        }
        let present: Vec<&str> = files.iter().filter(|f| f.file.status.kind() != AppFileStatusKind::Deleted).map(|f| f.file.path.as_str()).collect();
        let cleaned = private.cleaned_entries(&present, &base_tree)?;

        let mut frozen = Vec::new();
        let mut units = Vec::new();
        for file in files {
            run.check()?;
            let deletions = files.iter().filter(|d| d.file.status.kind() == AppFileStatusKind::Deleted);
            let blocking = deletions.filter(|d| file.file.path.starts_with(&format!("{}/", d.file.path))).map(|d| (d.file.path.clone(), None)).collect();
            let (file, new) = freeze(&private, &base_tree, &base_entries, &cleaned, file, blocking)?;
            frozen.push(file);
            units.extend(new);
        }
        if units.is_empty() && !how.allow_empty {
            return failed("The selected files have no changes to commit.");
        }
        let updates: Vec<_> = frozen.iter().flat_map(|f| f.updates(f.selected.clone())).collect();
        let selected_tree = private.write_tree(&base_tree, &updates)?;
        leave_out_large_diffs(&mut frozen, &mut units);

        origin.verify_head(origin.head.sha.as_deref())?;
        origin.verify_index(&origin.index)?;
        origin.verify_files()?;
        origin.ensure_idle()?;
        run.check()?;
        Ok(Self { id: random_hex(32), units, origin, private, how: how.clone(), files: frozen, base_tree, selected_tree })
    }

    /// Everything as one commit.
    pub fn single_commit(&self, title: String, description: Option<String>) -> Vec<PlannedCommit> {
        vec![PlannedCommit { title, description, units: self.units.iter().map(|u| u.id.clone()).collect() }]
    }

    /// Makes every commit's tree, and checks they add up to the selection.
    pub fn validate(&self, commits: Vec<PlannedCommit>, run: AssistedRun) -> Assisted<ValidPlan> {
        run.check()?;
        self.check_shape(&commits)?;
        (run.progress)(AssistedProgress::Validating);
        self.origin.verify_head(self.origin.head.sha.as_deref())?;
        self.origin.verify_index(&self.origin.index)?;
        self.origin.verify_files()?;

        let mut trees: Vec<String> = Vec::new();
        let mut included = HashSet::new();
        for commit in &commits {
            run.check()?;
            included.extend(commit.units.iter().map(String::as_str));
            let tree = self.tree_with(&included)?;
            if &tree == trees.last().unwrap_or(&self.base_tree) && !self.units.is_empty() {
                return Err(AssistedError::UnsafePlan("A planned commit doesn't change anything.".into()));
            }
            trees.push(tree);
        }
        if trees.last() != Some(&self.selected_tree) {
            return Err(AssistedError::UnsafePlan("The planned commits don't add up to the selected changes.".into()));
        }
        Ok(ValidPlan { commits, trees })
    }

    /// Every unit is in one commit, and every commit has a title.
    fn check_shape(&self, commits: &[PlannedCommit]) -> Assisted<()> {
        let mut left: HashSet<&str> = self.units.iter().map(|u| u.id.as_str()).collect();
        for commit in commits {
            if commit.title.trim().is_empty() || commit.title.contains(['\r', '\n', '\0']) {
                return failed("Every commit needs a title of one line.");
            }
            if commit.description.as_ref().is_some_and(|d| d.contains('\0')) {
                return failed("A commit description can't contain NUL.");
            }
            if commit.units.is_empty() && !(self.units.is_empty() && commits.len() == 1) {
                return failed("A commit in the plan has no changes.");
            }
            if !commit.units.iter().all(|id| left.remove(id.as_str())) {
                return failed("The plan names a change that isn't selected, or names one twice.");
            }
        }
        if commits.is_empty() || !left.is_empty() {
            return failed("The plan leaves out some of the selected changes.");
        }
        Ok(())
    }

    fn tree_with(&self, included: &HashSet<&str>) -> Assisted<String> {
        let has = |file: &FrozenFile| match &file.atomic {
            Some(id) => included.contains(id.as_str()),
            None => file.hunks.iter().any(|h| included.contains(h.id.as_str())),
        };
        let mut updates = Vec::new();
        for file in self.files.iter().filter(|f| has(f)) {
            // A file can't be added inside a file that's still there.
            let blocker = self.files.iter().find(|b| b.selected.is_none() && file.selected.is_some() && file.path.starts_with(&format!("{}/", b.path)) && !has(b));
            if let Some(blocker) = blocker {
                return Err(AssistedError::UnsafePlan(format!("“{}” can't be committed before “{}” is deleted.", file.path, blocker.path)));
            }
            if file.atomic.is_some() {
                updates.extend(file.updates(file.selected.clone()));
                continue;
            }
            let Some(selected) = &file.selected else { return failed(format!("Espalier lost track of “{}”.", file.path)) };
            let lines = split_lines(&file.base_bytes);
            let mut bytes = Vec::new();
            let mut cursor = 0;
            for hunk in file.hunks.iter().filter(|h| included.contains(h.id.as_str())) {
                if hunk.start < cursor || hunk.end > lines.len() {
                    return Err(AssistedError::UnsafePlan(format!("The hunks of “{}” can't be combined.", file.path)));
                }
                bytes.extend(lines[cursor..hunk.start].concat());
                bytes.extend(&hunk.replacement);
                cursor = hunk.end;
            }
            bytes.extend(lines[cursor..].concat());
            updates.push((file.path.clone(), Some(TreeEntry { mode: selected.mode.clone(), sha: self.private.hash_blob(bytes)? })));
        }
        self.private.write_tree(&self.base_tree, &updates)
    }
}

/// One file's part of the selection, and its units.
fn freeze(
    private: &Private,
    base_tree: &str,
    base_entries: &HashMap<String, TreeEntry>,
    cleaned: &HashMap<String, TreeEntry>,
    to_commit: &FileToCommit,
    blocking: Vec<(String, Option<TreeEntry>)>,
) -> Assisted<(FrozenFile, Vec<AssistedUnit>)> {
    let file = &to_commit.file;
    let path = &file.path;
    let kind = file.status.kind();
    let (is_renamed, is_copied, is_deleted) = (kind == AppFileStatusKind::Renamed, kind == AppFileStatusKind::Copied, kind == AppFileStatusKind::Deleted);
    let old_path = file.old_path.as_ref().filter(|_| is_renamed || is_copied);
    let old_entry = old_path.and_then(|old| base_entries.get(old));
    let partial = to_commit.lines.as_ref().filter(|(diff, selection)| selection.kind(diff) != SelectionKind::All);
    if (is_renamed && base_entries.contains_key(path)) || ((is_renamed || is_copied) && old_entry.is_none()) {
        return failed(format!("The rename or copy at “{path}” doesn't match HEAD. Refresh the changes and try again."));
    }
    let base = if is_renamed { old_entry } else { base_entries.get(path) }.cloned();
    let is_new = matches!(kind, AppFileStatusKind::New | AppFileStatusKind::Untracked);
    if partial.is_some() && is_new && base.is_some() {
        return failed(format!("“{path}” is in HEAD now. Refresh the changes and select its lines again."));
    }
    let is_link = |entry: &Option<TreeEntry>| entry.as_ref().is_some_and(|e| e.mode == "120000");
    let full = if is_deleted { None } else { cleaned.get(path).filter(|e| e.mode != "160000").cloned() };
    if full.is_none() && !is_deleted {
        return failed(format!("Espalier couldn't read “{path}”."));
    }

    let mut frozen = FrozenFile {
        path: path.clone(),
        removed: old_path.filter(|_| is_renamed).cloned(),
        selected: full.clone(),
        base_bytes: Vec::new(),
        atomic: None,
        hunks: Vec::new(),
    };
    let tree_of = |entry: Option<TreeEntry>| private.write_tree(base_tree, &blocking.iter().cloned().chain(frozen.updates(entry)).collect::<Vec<_>>());
    let full_tree = tree_of(full.clone())?;
    let base_bytes = private.blob(base.as_ref())?;
    let full_bytes = private.blob(full.as_ref())?;
    let paths: Vec<&str> = [path].into_iter().chain(old_path).map(String::as_str).collect();
    let has_link = is_link(&base) || is_link(&full);
    let is_large = base_bytes.len() + full_bytes.len() > MAX_SPLITTABLE;
    let is_mode_change = matches!((&base, &full), (Some(a), Some(b)) if a.mode != b.mode);
    let mut diff = if is_large { (String::new(), None) } else { private.diff(base_tree, &full_tree, &paths)? };
    let is_binary = !is_text(&base_bytes) || !is_text(&full_bytes) || diff.1.as_ref().is_some_and(|d| d.content == DiffContent::Binary);
    let is_whole = is_renamed || is_copied || has_link || is_binary || is_mode_change || diff.1.is_none();

    let mut selected_tree = full_tree;
    if let Some((seen, selection)) = partial {
        let Some(parsed) = diff.1.as_ref().filter(|_| !is_whole) else {
            return failed(format!("Select all of “{path}”: part of a rename, a link, a mode change, or a binary or very large file can't be committed."));
        };
        let bytes = selected_text(&base_bytes, parsed, seen, |line| selection.is_selected(line), path)?;
        let mode = base.as_ref().or(full.as_ref()).map_or("100644".into(), |e| e.mode.clone());
        let entry = Some(TreeEntry { mode, sha: private.hash_blob(bytes)? });
        selected_tree = tree_of(entry.clone())?;
        diff = private.diff(base_tree, &selected_tree, &paths)?;
        frozen.selected = entry;
    }
    frozen.base_bytes = base_bytes;
    if selected_tree == base_tree {
        // Cleaned, the file is HEAD's: there's nothing of it to commit.
        return Ok((frozen, Vec::new()));
    }

    let change = match kind {
        _ if is_new => "added",
        AppFileStatusKind::Deleted if partial.is_none() => "deleted",
        AppFileStatusKind::Renamed => "renamed",
        AppFileStatusKind::Copied => "copied",
        _ => "modified",
    };
    let unit = |id: &str, is_atomic: bool, diff: Option<String>| AssistedUnit {
        id: id.into(),
        is_atomic,
        path: path.clone(),
        old_path: old_path.cloned(),
        change,
        diff,
    };
    let parsed = diff.1.filter(|d| !is_whole && !(is_deleted && partial.is_none()) && !hunks(d).is_empty());
    let Some(parsed) = parsed else {
        let id = random_hex(12);
        let unit = unit(&id, true, (!is_large && !is_binary).then_some(diff.0));
        frozen.atomic = Some(id);
        return Ok((frozen, vec![unit]));
    };
    let header = diff.0.split("\n@@ ").next().unwrap_or_default();
    let mut units = Vec::new();
    for (at, lines) in hunks(&parsed) {
        let id = random_hex(12);
        let (start, count) = old_range(&parsed.lines[at], lines);
        let kept = lines.iter().filter(|l| l.kind != DiffLineKind::Delete);
        frozen.hunks.push(FrozenHunk { id: id.clone(), start, end: start + count, replacement: kept.flat_map(line_bytes).collect() });
        let mut text = format!("{header}\n{}\n", parsed.lines[at].text);
        for line in lines {
            let sign = match line.kind {
                DiffLineKind::Add => '+',
                DiffLineKind::Delete => '-',
                _ => ' ',
            };
            text += &format!("{sign}{}\n", line.text);
            if line.no_trailing_newline {
                text += "\\ No newline at end of file\n";
            }
        }
        units.push(unit(&id, false, Some(text)));
    }
    Ok((frozen, units))
}

/// Replaces a file's units with one that has no diff where the diffs are
/// too much to send: a file's alone, or the largest while they all are.
fn leave_out_large_diffs(files: &mut [FrozenFile], units: &mut Vec<AssistedUnit>) {
    let is_of = |file: &FrozenFile, unit: &AssistedUnit| file.atomic.as_ref() == Some(&unit.id) || file.hunks.iter().any(|h| h.id == unit.id);
    let mut left_out = HashSet::new();
    let mut kept = Vec::new();
    for (n, file) in files.iter().enumerate() {
        let diffs: Vec<&str> = units.iter().filter(|u| is_of(file, u)).filter_map(|u| u.diff.as_deref()).collect();
        let size: usize = diffs.iter().map(|d| d.len()).sum();
        if size > MAX_FILE_DIFF || diffs.iter().any(|d| d.split('\n').any(|l| l.len() > MAX_DIFF_LINE)) {
            left_out.insert(n);
        } else {
            kept.push((size, n));
        }
    }
    let mut total: usize = kept.iter().map(|(size, _)| size).sum();
    kept.sort_by_key(|(size, n)| (std::cmp::Reverse(*size), *n));
    for (size, n) in kept {
        if total <= MAX_SELECTION_DIFF {
            break;
        }
        left_out.insert(n);
        total -= size;
    }
    for n in left_out {
        let file = &mut files[n];
        let Some(first) = units.iter().position(|u| is_of(file, u)) else { continue };
        let id = file.atomic.clone().unwrap_or_else(|| random_hex(12));
        let whole = AssistedUnit { id: id.clone(), is_atomic: true, diff: None, ..units[first].clone() };
        units.retain(|u| !is_of(file, u));
        units.insert(first, whole);
        file.atomic = Some(id);
        file.hunks.clear();
    }
}

impl Private {
    /// The diff between two trees, and its lines where it's one file's text.
    fn diff(&self, from: &str, to: &str, paths: &[&str]) -> Assisted<(String, Option<FileDiff>)> {
        let specs: Vec<String> = paths.iter().map(|p| literal_pathspec(p)).collect();
        let mut args = vec!["-c", "diff.suppressBlankEmpty=false", "-c", "diff.noprefix=false", "-c", "diff.mnemonicPrefix=false", "diff"];
        args.extend(["--no-ext-diff", "--no-textconv", "--no-renames", "--no-color", "--patch", "--src-prefix=a/", "--dst-prefix=b/", from, to, "--"]);
        args.extend(specs.iter().map(String::as_str));
        let out = self.git(&args, None)?;
        Ok(match String::from_utf8(out.stdout) {
            Ok(text) if paths.len() == 1 => {
                let diff = parse_unified_diff(&text);
                (text, Some(diff))
            }
            Ok(text) => (text, None),
            Err(error) => (String::from_utf8_lossy(error.as_bytes()).into_owned(), None),
        })
    }
}
