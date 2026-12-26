//! Conflicted files read for a model to resolve, its resolutions written
//! back, and what each would change (ConflictContextGatherer.swift,
//! ConflictResolutionWriter, getResolutionDiff).

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::changes::literal_pathspec;
use crate::diffs::DiffSource;
use crate::log::{get_commits, Commit};
use crate::merging::{conflict_marker_count, conflicted_status_files, resolve_with_side, Side};
use crate::runner::{ExecOptions, GitOutput, GitRuntime};
use crate::status::{FileEntry, UnmergedEntrySummary, WorkingDirectoryFile};
use crate::GitError;

/// What reading a conflicted file gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictedText {
    Text(String),
    /// One side deleted it, so it has no markers.
    DeletedBy(Side),
    UnresolvablePath,
    OutsideRepository,
    TooLarge,
    /// Including text with conflicts that isn't UTF-8: writing it back
    /// would change bytes all over the file.
    Unreadable,
}

/// The side that deleted a file the other one kept.
pub fn deleted_side(file: &WorkingDirectoryFile) -> Option<Side> {
    match &file.status {
        FileEntry::Conflicted { action: UnmergedEntrySummary::DeletedByUs, .. } => Some(Side::Ours),
        FileEntry::Conflicted { action: UnmergedEntrySummary::DeletedByThem, .. } => Some(Side::Theirs),
        _ => None,
    }
}

/// The file's full path, or None when following its links leaves the
/// repository.
fn resolve_within(root: &Path, file_path: &str) -> std::io::Result<Option<PathBuf>> {
    let full = root.join(file_path);
    Ok(full.canonicalize()?.starts_with(root.canonicalize()?).then_some(full))
}

/// Reads a conflicted file of up to `limit` bytes.
pub fn read_conflicted(root: &Path, file: &WorkingDirectoryFile, limit: u64) -> ConflictedText {
    if let Some(side) = deleted_side(file) {
        return ConflictedText::DeletedBy(side);
    }
    let full = match resolve_within(root, &file.path) {
        Ok(Some(full)) => full,
        Ok(None) => return ConflictedText::OutsideRepository,
        Err(_) => return ConflictedText::UnresolvablePath,
    };
    match std::fs::metadata(&full) {
        Ok(info) if info.len() > limit => return ConflictedText::TooLarge,
        Ok(info) if info.is_file() => {}
        _ => return ConflictedText::Unreadable,
    }
    let Ok(bytes) = std::fs::read(&full) else { return ConflictedText::Unreadable };
    match String::from_utf8(bytes) {
        Ok(text) => ConflictedText::Text(text),
        Err(e) if e.as_bytes().split(|b| *b == b'\n').any(|l| l.starts_with(b"<<<<<<<")) => ConflictedText::Unreadable,
        Err(e) => ConflictedText::Text(String::from_utf8_lossy(e.as_bytes()).into_owned()),
    }
}

/// How a conflicted file is settled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileChange {
    /// This text, in place of the `expected` one its conflicts were in.
    Text { expected: String, resolved: String },
    /// One side's version, whole.
    Side(Side),
    /// Of a file one side deleted: the version kept, or the deletion.
    Keep,
    Delete,
}

/// Why a file was left as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotApplied {
    AlreadyResolved,
    ChangedSinceResolution,
    OutsideRepository,
}

/// Settles conflicted files and stages them. A file that was resolved or
/// edited meanwhile keeps what the user made of it, and is returned.
pub fn apply_resolutions(
    runtime: &GitRuntime,
    root: &Path,
    changes: &[(String, FileChange)],
    base: &ExecOptions,
) -> Result<Vec<(String, NotApplied)>, GitError> {
    let conflicted = conflicted_status_files(runtime, root)?;
    let mut left = Vec::new();
    let mut written = Vec::new();
    let mut failure = None;
    for (path, change) in changes {
        let Some(file) = conflicted.iter().find(|f| f.path == *path) else {
            left.push((path.clone(), NotApplied::AlreadyResolved));
            continue;
        };
        let side = match (change, deleted_side(file)) {
            (FileChange::Side(side), _) => *side,
            (FileChange::Delete, Some(deleted)) => deleted,
            (FileChange::Keep, Some(Side::Ours)) => Side::Theirs,
            (FileChange::Keep, Some(Side::Theirs)) => Side::Ours,
            (FileChange::Text { expected, resolved }, None) => {
                match write_resolution(root, path, expected, resolved) {
                    Ok(None) => written.push(literal_pathspec(path)),
                    Ok(Some(reason)) => left.push((path.clone(), reason)),
                    Err(error) => {
                        failure = Some(GitError::Parse(format!("Couldn't write {path}: {error}")));
                        break;
                    }
                }
                continue;
            }
            _ => {
                left.push((path.clone(), NotApplied::AlreadyResolved));
                continue;
            }
        };
        if let Err(error) = resolve_with_side(runtime, root, file, side, base) {
            failure = Some(error);
            break;
        }
    }
    if !written.is_empty() {
        let mut args = vec!["add", "--"];
        args.extend(written.iter().map(String::as_str));
        runtime.git(&args, root, "applyConflictResolutions", base)?;
    }
    failure.map_or(Ok(left), Err)
}

/// Writes over the file's bytes, so it stays the same file.
fn write_resolution(root: &Path, path: &str, expected: &str, resolved: &str) -> std::io::Result<Option<NotApplied>> {
    let full = match resolve_within(root, path) {
        Ok(Some(full)) => full,
        Ok(None) => return Ok(Some(NotApplied::OutsideRepository)),
        Err(_) => return Ok(Some(NotApplied::ChangedSinceResolution)),
    };
    let Ok(now) = std::fs::read(&full) else { return Ok(Some(NotApplied::ChangedSinceResolution)) };
    if now != expected.as_bytes() {
        let is_resolved = conflict_marker_count(&String::from_utf8_lossy(&now)) == 0;
        return Ok(Some(if is_resolved { NotApplied::AlreadyResolved } else { NotApplied::ChangedSinceResolution }));
    }
    std::fs::OpenOptions::new().write(true).truncate(true).open(&full)?.write_all(resolved.as_bytes())?;
    Ok(None)
}

/// What `change` (a text, or one side's version) would make of a
/// conflicted file, as a diff of the file on disk.
pub fn resolution_source(runtime: &GitRuntime, root: &Path, path: &str, change: Result<&str, Side>, base: &ExecOptions) -> Result<DiffSource, GitError> {
    let failed = |e: std::io::Error| GitError::Parse(format!("Couldn't read {path}: {e}"));
    let full = resolve_within(root, path);
    let old = match full {
        Ok(Some(full)) => String::from_utf8_lossy(&std::fs::read(full).map_err(failed)?).into_owned(),
        Ok(None) => return Err(GitError::Parse(format!("{path} isn't in the repository."))),
        Err(e) => return Err(failed(e)),
    };
    let new = match change {
        Ok(text) => text.to_string(),
        Err(side) => {
            // As a checkout would write it, line endings and all. A side
            // that deleted the file has nothing.
            let spec = format!(":{}:{path}", if side == Side::Ours { 2 } else { 3 });
            runtime.git(&["cat-file", "--filters", &spec], root, "getBlobContents", base).map(|o| o.stdout_text()).unwrap_or_default()
        }
    };
    Ok(DiffSource::Resolution { path: path.into(), old, new })
}

/// Git's diff of two texts, with `extra` options.
pub(crate) fn text_diff_output(runtime: &GitRuntime, root: &Path, old: &str, new: &str, base: &ExecOptions, extra: &[&str]) -> Result<GitOutput, GitError> {
    let failed = |e: std::io::Error| GitError::Parse(format!("Couldn't compare the resolution: {e}"));
    let folder = tempfile::tempdir().map_err(failed)?;
    let (before, after) = (folder.path().join("before"), folder.path().join("after"));
    std::fs::write(&before, old).map_err(failed)?;
    std::fs::write(&after, new).map_err(failed)?;
    let (before, after) = (before.to_string_lossy(), after.to_string_lossy());
    let mut args = vec!["diff", "--no-ext-diff", "--no-textconv", "--no-color"];
    args.extend(extra);
    args.extend(["--no-index", "--", &before, &after]);
    let options = ExecOptions { success_exit_codes: vec![0, 1], ..base.clone() };
    runtime.git(&args, root, "getResolutionDiff", &options)
}

/// The newest commits each side has since they parted, up to `limit` each.
/// None when they share no history or either can't be read.
pub fn commits_of_sides(runtime: &GitRuntime, root: &Path, ours: &str, theirs: &str, limit: usize, base: &ExecOptions) -> Option<(Vec<Commit>, Vec<Commit>)> {
    let output = runtime.git(&["merge-base", "--end-of-options", ours, theirs], root, "getMergeBase", base).ok()?;
    let parted = output.stdout_text().trim().to_string();
    let since = |side: &str| get_commits(runtime, root, Some(&format!("{parted}..{side}")), Some(limit), None, &["--first-parent"]).ok();
    Some((since(ours)?, since(theirs)?))
}

/// The one branch at the commit being merged.
pub fn merge_head_branch(runtime: &GitRuntime, root: &Path, base: &ExecOptions) -> Option<String> {
    let output = runtime.git(&["branch", "--points-at=MERGE_HEAD", "--format=%(refname:short)"], root, "getBranchesPointedAt", base).ok()?.stdout_text();
    let mut names = output.lines();
    names.next().filter(|_| names.next().is_none()).map(String::from)
}
