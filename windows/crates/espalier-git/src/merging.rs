// Merging, rebasing, and resolving the conflicts they stop on. Ported from
// GitKit's GitMerge, GitRebase and GitStage (stageManualConflictResolution)
// and EspalierCore's MergeOperation, RebaseOperation and ConflictState.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::changes::literal_pathspec;
use crate::status::{AppFileStatusKind, FileEntry, UnmergedEntrySummary, WorkingDirectoryFile};
use crate::{get_status, ExecOptions, GitError, GitRuntime};

/// What a merge or rebase came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationResult {
    /// Done: merged, rebased, or continued to the end.
    Completed,
    /// Nothing to do.
    AlreadyUpToDate,
    /// Stopped on conflicts for the user to resolve.
    Conflicts,
}

/// An operation git is in the middle of, from the files it keeps in the
/// git folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InProgress {
    Merge { theirs: Option<String> },
    Rebase { onto: Option<String>, branch: Option<String>, step: Option<(u32, u32)> },
    CherryPick,
    Revert,
}

impl InProgress {
    /// "Merge", "Rebase", "Cherry-pick", "Revert".
    pub fn name(&self) -> &'static str {
        match self {
            InProgress::Merge { .. } => "Merge",
            InProgress::Rebase { .. } => "Rebase",
            InProgress::CherryPick => "Cherry-pick",
            InProgress::Revert => "Revert",
        }
    }
}

/// The repository's git folder (a worktree's own).
pub fn git_dir(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<PathBuf, GitError> {
    let out = runtime.git(&["rev-parse", "--absolute-git-dir"], path, "getGitDir", base)?;
    Ok(PathBuf::from(out.stdout_text().trim()))
}

fn read_trimmed(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn short_ref(name: String) -> String {
    name.strip_prefix("refs/heads/").map(String::from).unwrap_or(name)
}

/// Whether a rebase's folder has what going on with it or aborting it needs.
/// `rebase-apply` is `git am`'s too; a rebase marks its own.
fn is_whole_rebase(dir: &Path) -> bool {
    let is_rebase = !dir.ends_with("rebase-apply") || dir.join("rebasing").exists();
    is_rebase && ["orig-head", "head-name", "onto"].iter().all(|name| read_trimmed(&dir.join(name)).is_some())
}

/// A rebase's state that git keeps but can neither continue nor abort,
/// because files of it are missing. Git won't start another over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeftoverRebase {
    /// It set changes aside, which clearing it keeps in the stash list.
    pub has_autostash: bool,
}

pub fn leftover_rebase(git_dir: &Path) -> Option<LeftoverRebase> {
    let folders: Vec<PathBuf> = ["rebase-merge", "rebase-apply"].map(|n| git_dir.join(n)).into_iter().filter(|d| d.is_dir()).collect();
    if folders.is_empty() || git_dir.join("rebase-apply").join("applying").exists() || folders.iter().any(|d| is_whole_rebase(d)) {
        return None;
    }
    Some(LeftoverRebase { has_autostash: folders.iter().any(|d| d.join("autostash").exists()) })
}

/// Clears a leftover rebase, leaving the branch and the changes as they are.
/// Refuses when the rebase can go on after all.
pub fn clear_leftover_rebase(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<(), GitError> {
    if leftover_rebase(&git_dir(runtime, path, base)?).is_none() {
        return Err(GitError::Parse("A rebase is already in progress. Finish or abort it first.".into()));
    }
    runtime.git(&["rebase", "--quit"], path, "quitRebase", base).map(|_| ())
}

/// The operation in progress, if any.
pub fn in_progress(git_dir: &Path) -> Option<InProgress> {
    for folder in ["rebase-merge", "rebase-apply"] {
        let dir = git_dir.join(folder);
        if dir.is_dir() && is_whole_rebase(&dir) {
            let onto_sha = read_trimmed(&dir.join("onto"));
            let onto = read_trimmed(&dir.join("onto_name")).or(onto_sha.map(|s| s.chars().take(7).collect()));
            let branch = read_trimmed(&dir.join("head-name")).map(short_ref);
            let number = |names: [&str; 2]| names.iter().find_map(|n| read_trimmed(&dir.join(n)).and_then(|v| v.parse::<u32>().ok()));
            let step = number(["msgnum", "next"]).zip(number(["end", "last"]));
            return Some(InProgress::Rebase { onto, branch, step });
        }
    }
    if git_dir.join("MERGE_HEAD").exists() {
        // MERGE_MSG's first line names what's merged: "Merge branch 'x'".
        let theirs = read_trimmed(&git_dir.join("MERGE_MSG")).and_then(|m| {
            let first = m.lines().next()?.to_string();
            let start = first.find('\'')? + 1;
            let end = first[start..].find('\'')? + start;
            Some(first[start..end].to_string())
        });
        return Some(InProgress::Merge { theirs });
    }
    if git_dir.join("CHERRY_PICK_HEAD").exists() {
        return Some(InProgress::CherryPick);
    }
    if git_dir.join("REVERT_HEAD").exists() {
        return Some(InProgress::Revert);
    }
    None
}

/// The message git prepared for the merge commit, comments taken out.
pub fn merge_message(git_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(git_dir.join("MERGE_MSG")).ok()?;
    let kept: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
    Some(kept.join("\n").trim().to_string()).filter(|m| !m.is_empty())
}

fn has_index_changes(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<bool, GitError> {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    Ok(runtime.git(&["diff-index", "--cached", "--quiet", "HEAD", "--"], path, "getIndexChanges", &options)?.exit_code == 1)
}

/// Merges `branch` into the current branch, or with `squash`, commits its
/// changes as one new commit. Stops on conflicts.
pub fn merge(runtime: &GitRuntime, path: &Path, branch: &str, squash: bool, base: &ExecOptions) -> Result<OperationResult, GitError> {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    let mut args = vec!["merge", "--no-edit"];
    if squash {
        args.push("--squash");
    }
    args.extend(["--", branch]);
    let out = runtime.git(&args, path, "merge", &options)?;
    let stdout = out.stdout_text();
    if out.exit_code != 0 {
        let stderr = out.stderr_text();
        if stdout.contains("CONFLICT") || stderr.contains("CONFLICT") || !conflicted_files(runtime, path, base)?.is_empty() {
            return Ok(OperationResult::Conflicts);
        }
        return Err(GitError::Failed { name: "merge".into(), exit_code: 1, stderr: format!("{stdout}{stderr}") });
    }
    if stdout.starts_with("Already up to date") {
        return Ok(OperationResult::AlreadyUpToDate);
    }
    if squash {
        if !has_index_changes(runtime, path, base)? {
            let _ = std::fs::remove_file(git_dir(runtime, path, base)?.join("SQUASH_MSG"));
            return Ok(OperationResult::AlreadyUpToDate);
        }
        runtime.git(&["commit", "--no-edit"], path, "createSquashMergeCommit", base)?;
    }
    Ok(OperationResult::Completed)
}

pub fn abort_merge(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<(), GitError> {
    runtime.git(&["merge", "--abort"], path, "abortMerge", base).map(|_| ())
}

/// The environment and settings a rebase runs with: git's editor does
/// nothing, so it keeps each message as it is.
fn rebase_options(base: &ExecOptions) -> ExecOptions {
    let mut options = base.clone();
    options.env.insert("GIT_EDITOR".into(), Some(":".into()));
    options.env.insert("GIT_ADVICE".into(), None);
    options.success_exit_codes = vec![0, 1];
    options
}

/// Whether git stopped for conflicts, not a failing hook or signature. With
/// `rerere.autoupdate` git may have resolved and staged them already.
pub(crate) fn stopped_on_conflicts(runtime: &GitRuntime, path: &Path, out: &crate::GitOutput, base: &ExecOptions) -> Result<bool, GitError> {
    let says_so = |text: String| text.lines().any(|l| l.starts_with("CONFLICT ("));
    Ok(says_so(out.stdout_text()) || says_so(out.stderr_text()) || !conflicted_files(runtime, path, base)?.is_empty())
}

fn rebase_result(runtime: &GitRuntime, path: &Path, out: crate::GitOutput, name: &str, base: &ExecOptions) -> Result<OperationResult, GitError> {
    let stdout = out.stdout_text();
    if out.exit_code == 0 {
        if stdout.lines().any(|l| l.starts_with("Current branch") && l.ends_with("is up to date.")) {
            return Ok(OperationResult::AlreadyUpToDate);
        }
        return Ok(OperationResult::Completed);
    }
    let dir = git_dir(runtime, path, base)?;
    if matches!(in_progress(&dir), Some(InProgress::Rebase { .. })) && stopped_on_conflicts(runtime, path, &out, base)? {
        return Ok(OperationResult::Conflicts);
    }
    Err(GitError::Failed { name: name.into(), exit_code: out.exit_code, stderr: format!("{stdout}{}", out.stderr_text()) })
}

/// Whether nothing is staged: the index matches HEAD.
fn index_matches_head(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> bool {
    runtime.git(&["diff", "--cached", "--quiet", "HEAD", "--"], path, "indexMatchesHead", base).is_ok()
}

/// Runs `start`, which begins a `command` ("rebase", "cherry-pick" or
/// "revert"). When it fails, what git left half done is put back, so the
/// branch and the files are as they were. Nothing starts while another
/// operation is in progress: aborting would end that one.
pub(crate) fn begin_operation(
    runtime: &GitRuntime,
    path: &Path,
    command: &str,
    base: &ExecOptions,
    start: impl FnOnce() -> Result<OperationResult, GitError>,
) -> Result<OperationResult, GitError> {
    let dir = git_dir(runtime, path, base)?;
    if let Some(operation) = in_progress(&dir) {
        return Err(GitError::Parse(format!("Finish or abort the {} first.", operation.name().to_lowercase())));
    }
    // One blocked before its first commit leaves only this folder. One
    // that was there before isn't this operation's.
    let sequencer = dir.join("sequencer");
    let had_sequencer = sequencer.exists();
    let nothing_staged = index_matches_head(runtime, path, base);
    let result = start();
    if result.is_err() {
        // What stopped the operation mustn't stop putting it back.
        let base = ExecOptions { stop: None, ..base.clone() };
        let restored = if in_progress(&dir).is_some() || (sequencer.exists() && !had_sequencer) {
            runtime.git(&[command, "--abort"], path, "abortFailedOperation", &base)
        } else if command == "revert" && nothing_staged && !index_matches_head(runtime, path, &base) {
            // A revert that couldn't be committed stays staged with no
            // REVERT_HEAD, so nothing could abort it, and the next commit
            // would carry it. Other local changes stay.
            runtime.git(&["reset", "--merge", "HEAD"], path, "rollBackUncommittedRevert", &base)
        } else {
            return result;
        };
        if restored.is_err() {
            log::error!("A failed {command} couldn't be put back");
        }
    }
    result
}

/// Rebases the current branch onto `onto` (a branch's full ref, so a tag
/// of the same name isn't taken). Stops on conflicts.
pub fn rebase(runtime: &GitRuntime, path: &Path, onto_ref: &str, base: &ExecOptions) -> Result<OperationResult, GitError> {
    let options = rebase_options(base);
    begin_operation(runtime, path, "rebase", base, || {
        let out = runtime.git(&["-c", "rebase.backend=merge", "rebase", "--", onto_ref], path, "rebase", &options)?;
        rebase_result(runtime, path, out, "rebase", base)
    })
}

pub fn abort_rebase(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<(), GitError> {
    runtime.git(&["rebase", "--abort"], path, "abortRebase", base).map(|_| ())
}

/// Stages every tracked change, then continues the rebase, or skips the
/// commit when nothing of it is left.
pub fn continue_rebase(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<OperationResult, GitError> {
    stage_tracked(runtime, path, base)?;
    let options = rebase_options(base);
    let args: &[&str] = if has_index_changes(runtime, path, base)? { &["rebase", "--continue"] } else { &["rebase", "--skip"] };
    let out = runtime.git(args, path, "continueRebase", &options)?;
    rebase_result(runtime, path, out, "continueRebase", base)
}

/// The conflicted files git can't put conflict markers in: binary ones,
/// links and submodules. The working copy has one side's version, and
/// nothing in it says that the other side is missing.
pub fn unmergeable_files(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<HashSet<String>, GitError> {
    // `<mode> <object> <stage>\t<path>`, for each side of each file.
    let listed = runtime.git(&["ls-files", "--unmerged", "--full-name", "-z", "--", ":/"], path, "getUnmergedVersions", base)?.stdout_text();
    let mut versions: BTreeMap<&str, [Option<(&str, &str)>; 2]> = BTreeMap::new();
    for entry in listed.split('\0') {
        let Some((about, name)) = entry.split_once('\t') else { continue };
        let mut about = about.split(' ');
        let (Some(mode), Some(object), Some(stage)) = (about.next(), about.next(), about.next()) else { continue };
        match stage {
            "2" => versions.entry(name).or_default()[0] = Some((mode, object)),
            "3" => versions.entry(name).or_default()[1] = Some((mode, object)),
            _ => {}
        }
    }
    let both: Vec<_> = versions.iter().filter_map(|(name, [ours, theirs])| Some((*name, (*ours)?, (*theirs)?))).collect();
    let mut found = HashSet::new();
    if both.is_empty() {
        return Ok(found);
    }
    // `merge=binary`, or `-merge`, has git take a side whole.
    let mut options = base.clone();
    options.stdin = Some(both.iter().flat_map(|(name, ..)| name.bytes().chain([0])).collect());
    let attributes = runtime.git(&["check-attr", "--stdin", "-z", "merge"], path, "getMergeDrivers", &options)?.stdout_text();
    let fields: Vec<&str> = attributes.split('\0').collect();
    found.extend(fields.chunks_exact(3).filter(|f| matches!(f[2], "unset" | "binary")).map(|f| f[0].to_string()));
    for (name, (our_mode, ours), (their_mode, theirs)) in both {
        let is_file = |mode: &str| mode.starts_with("100");
        if !is_file(our_mode) || !is_file(their_mode) {
            found.insert(name.to_string());
        } else if ours != theirs && !found.contains(name) {
            // Binary versions count as `-` lines.
            let counts = runtime.git(&["diff", "--no-ext-diff", "--no-textconv", "--numstat", ours, theirs], path, "getBinaryPaths", base)?;
            if counts.stdout_text().starts_with("-\t-") {
                found.insert(name.to_string());
            }
        }
    }
    Ok(found)
}

/// Stages the changes to tracked files (resolved conflicts included),
/// refusing while a file still has conflicts: markers in its text, a
/// deletion conflict, or a file without markers, with no side taken.
/// Staging such a file would tell git it's resolved.
pub(crate) fn stage_tracked(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<(), GitError> {
    let status = get_status(runtime, path, true)?.unwrap_or_default();
    let unmergeable = if status.files.iter().any(is_conflicted) { unmergeable_files(runtime, path, base)? } else { HashSet::new() };
    for file in status.files.iter().filter(|f| is_conflicted(f)) {
        let FileEntry::Conflicted { action, .. } = &file.status else { continue };
        let unresolved = is_deletion_conflict(*action)
            || unmergeable.contains(&file.path)
            || match std::fs::read(path.join(&file.path)) {
                Ok(bytes) => conflict_marker_count(&String::from_utf8_lossy(&bytes)) > 0,
                // Deleted to resolve it. One that can't be read may have
                // markers.
                Err(error) => error.kind() != std::io::ErrorKind::NotFound,
            };
        if unresolved {
            return Err(GitError::Parse(format!("Resolve the conflicts in {} first.", file.path)));
        }
    }
    runtime.git(&["add", "-u"], path, "stageFiles", base).map(|_| ())
}

/// Commits the merge with `message` once its conflicts are resolved.
pub fn commit_merge(runtime: &GitRuntime, path: &Path, message: &str, base: &ExecOptions) -> Result<(), GitError> {
    stage_tracked(runtime, path, base)?;
    let mut options = base.clone();
    options.stdin = Some(message.as_bytes().to_vec());
    runtime.git(&["commit", "-F", "-"], path, "createMergeCommit", &options).map(|_| ())
}

/// The files git still lists as unmerged.
pub fn conflicted_files(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<Vec<String>, GitError> {
    let out = runtime.git(&["diff", "--name-only", "--diff-filter=U", "-z"], path, "getConflictedFiles", base)?;
    Ok(out.stdout_text().split('\0').filter(|p| !p.is_empty()).map(String::from).collect())
}

/// How many conflicts the file's text still marks: its `<<<<<<<` lines.
pub fn conflict_marker_count(text: &str) -> usize {
    text.lines().filter(|l| l.starts_with("<<<<<<<") && (l.len() == 7 || l.as_bytes()[7] == b' ')).count()
}

/// One side of a conflicted file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Ours,
    Theirs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SideState {
    Added,
    Deleted,
    Updated,
}

/// What each side did to an unmerged file (desktop's UnmergedEntry).
fn sides(action: UnmergedEntrySummary) -> (SideState, SideState) {
    use SideState::*;
    match action {
        UnmergedEntrySummary::AddedByUs => (Added, Updated),
        UnmergedEntrySummary::DeletedByUs => (Deleted, Updated),
        UnmergedEntrySummary::AddedByThem => (Updated, Added),
        UnmergedEntrySummary::DeletedByThem => (Updated, Deleted),
        UnmergedEntrySummary::BothDeleted => (Deleted, Deleted),
        UnmergedEntrySummary::BothAdded => (Added, Added),
        UnmergedEntrySummary::BothModified => (Updated, Updated),
    }
}

/// Whether a side deleted the file: its conflict has no markers to edit.
pub fn is_deletion_conflict(action: UnmergedEntrySummary) -> bool {
    let (us, them) = sides(action);
    us == SideState::Deleted || them == SideState::Deleted
}

/// Resolves a conflicted file by taking one side's version whole: that
/// side's file, or its deletion, staged.
pub fn resolve_with_side(runtime: &GitRuntime, path: &Path, file: &WorkingDirectoryFile, side: Side, base: &ExecOptions) -> Result<(), GitError> {
    let FileEntry::Conflicted { action, .. } = &file.status else {
        return Err(GitError::Parse(format!("{} isn't conflicted.", file.path)));
    };
    let (us, them) = sides(*action);
    let chosen = if side == Side::Ours { us } else { them };
    let spec = literal_pathspec(&file.path);
    if chosen == SideState::Updated || (us == SideState::Added && them == SideState::Added) {
        let flag = if side == Side::Ours { "--ours" } else { "--theirs" };
        runtime.git(&["checkout", flag, "--", &spec], path, "checkoutConflictedFile", base)?;
    }
    match chosen {
        SideState::Deleted => runtime.git(&["rm", "-q", "--", &spec], path, "removeConflictedFile", base).map(|_| ()),
        _ => runtime.git(&["add", "--", &spec], path, "addConflictedFile", base).map(|_| ()),
    }
}

/// Takes back a side chosen for a whole file: git recreates the file's
/// conflict, markers and all, from the merge's three versions.
pub fn undo_resolution(runtime: &GitRuntime, path: &Path, file_path: &str, base: &ExecOptions) -> Result<(), GitError> {
    let spec = literal_pathspec(file_path);
    runtime.git(&["checkout", "-m", "--", &spec], path, "recreateConflict", base).map(|_| ())
}

/// Marks a conflicted file resolved as it is in the working copy.
pub fn mark_resolved(runtime: &GitRuntime, path: &Path, file_path: &str, base: &ExecOptions) -> Result<(), GitError> {
    let spec = literal_pathspec(file_path);
    if path.join(file_path).exists() {
        runtime.git(&["add", "--", &spec], path, "addConflictedFile", base).map(|_| ())
    } else {
        runtime.git(&["rm", "-q", "--", &spec], path, "removeConflictedFile", base).map(|_| ())
    }
}

/// A block of a conflicted file's text: lines both sides agree on, or a
/// conflict with each side's lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictBlock {
    Common(Vec<String>),
    Conflict { ours_label: String, ours: Vec<String>, base: Option<Vec<String>>, theirs: Vec<String>, theirs_label: String },
}

/// Splits a file's text, line endings kept on each line, into blocks at
/// its conflict markers (diff3's base section included). A marker without
/// its end stays as text.
pub fn parse_conflicts(text: &str) -> Vec<ConflictBlock> {
    spans(text).into_iter().map(|(_, block)| block).collect()
}

/// The blocks with the lines each covers.
fn spans(text: &str) -> Vec<(std::ops::Range<usize>, ConflictBlock)> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let bare = |l: &str| l.trim_end_matches(['\n', '\r']).to_string();
    let is_marker = |l: &str, m: &str| {
        let l = l.trim_end_matches(['\n', '\r']);
        l.starts_with(m) && (l.len() == 7 || l.as_bytes()[7] == b' ')
    };
    let mut blocks = Vec::new();
    let mut common_start = 0;
    let mut i = 0;
    let flush = |blocks: &mut Vec<(std::ops::Range<usize>, ConflictBlock)>, from: usize, to: usize| {
        if from < to {
            blocks.push((from..to, ConflictBlock::Common(lines[from..to].iter().map(|s| s.to_string()).collect())));
        }
    };
    while i < lines.len() {
        if is_marker(lines[i], "<<<<<<<") {
            let mut j = i + 1;
            let mut base_at = None;
            let mut mid = None;
            let mut end = None;
            while j < lines.len() {
                if mid.is_none() && base_at.is_none() && is_marker(lines[j], "|||||||") {
                    base_at = Some(j);
                } else if mid.is_none() && is_marker(lines[j], "=======") {
                    mid = Some(j);
                } else if mid.is_some() && is_marker(lines[j], ">>>>>>>") {
                    end = Some(j);
                    break;
                } else if is_marker(lines[j], "<<<<<<<") {
                    break;
                }
                j += 1;
            }
            if let (Some(mid), Some(end)) = (mid, end) {
                flush(&mut blocks, common_start, i);
                let ours_end = base_at.unwrap_or(mid);
                let label = |l: &str| bare(l).get(7..).unwrap_or("").trim().to_string();
                let collect = |r: std::ops::Range<usize>| lines[r].iter().map(|s| s.to_string()).collect::<Vec<_>>();
                blocks.push((
                    i..end + 1,
                    ConflictBlock::Conflict {
                        ours_label: label(lines[i]),
                        ours: collect(i + 1..ours_end),
                        base: base_at.map(|b| collect(b + 1..mid)),
                        theirs: collect(mid + 1..end),
                        theirs_label: label(lines[end]),
                    },
                ));
                i = end + 1;
                common_start = i;
                continue;
            }
        }
        i += 1;
    }
    flush(&mut blocks, common_start, lines.len());
    blocks
}

/// How one conflict is settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockChoice {
    Ours,
    Theirs,
    /// Ours, then theirs.
    Both,
}

/// The file's text with its `index`th conflict (counting conflicts only)
/// replaced by the chosen side's lines, everything else as it was; None
/// when there's no such conflict.
pub fn resolve_block(text: &str, index: usize, choice: BlockChoice) -> Option<String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let (range, block) = spans(text).into_iter().filter(|(_, b)| matches!(b, ConflictBlock::Conflict { .. })).nth(index)?;
    let ConflictBlock::Conflict { ours, theirs, .. } = block else { return None };
    let mut out: String = lines[..range.start].concat();
    match choice {
        BlockChoice::Ours => out.extend(ours),
        BlockChoice::Theirs => out.extend(theirs),
        BlockChoice::Both => {
            let ours_text: String = ours.concat();
            out.push_str(&ours_text);
            // Ours' last line may lack a newline before theirs.
            if !ours_text.is_empty() && !ours_text.ends_with('\n') && !theirs.is_empty() {
                out.push_str(line_ending(text));
            }
            out.extend(theirs);
        }
    }
    out.push_str(&lines[range.end..].concat());
    Some(out)
}

fn line_ending(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

/// Writes `resolve_block`'s result to the file, refusing when the file
/// changed from `expected`.
pub fn resolve_block_in_file(root: &Path, file_path: &str, expected: &str, index: usize, choice: BlockChoice) -> Result<(), GitError> {
    let full = root.join(file_path);
    let bytes = std::fs::read(&full).map_err(|e| GitError::Parse(format!("Couldn't read {file_path}: {e}")))?;
    let now = String::from_utf8(bytes).map_err(|_| GitError::Parse(format!("{file_path} isn't UTF-8 text.")))?;
    if now != expected {
        return Err(GitError::Parse("The file changed since its conflicts were shown. Review them and try again.".into()));
    }
    let resolved = resolve_block(&now, index, choice).ok_or_else(|| GitError::Parse("That conflict is no longer in the file.".into()))?;
    std::fs::write(&full, resolved).map_err(|e| GitError::Parse(format!("Couldn't write {file_path}: {e}")))
}

/// Whether a working-copy file is one of git's unmerged entries.
pub fn is_conflicted(file: &WorkingDirectoryFile) -> bool {
    file.status.kind() == AppFileStatusKind::Conflicted
}

/// The working copy's conflicted files, as status lists them.
pub fn conflicted_status_files(runtime: &GitRuntime, path: &Path) -> Result<Vec<WorkingDirectoryFile>, GitError> {
    Ok(get_status(runtime, path, true)?.map(|s| s.files.into_iter().filter(is_conflicted).collect()).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "top\n<<<<<<< HEAD\nours 1\nours 2\n=======\ntheirs\n>>>>>>> feature\nmiddle\n<<<<<<< HEAD\na\n||||||| base\nb\n=======\nc\n>>>>>>> feature\nend\n";

    #[test]
    fn parses_conflict_blocks() {
        let blocks = parse_conflicts(TEXT);
        assert_eq!(blocks.len(), 5);
        assert_eq!(
            blocks[1],
            ConflictBlock::Conflict {
                ours_label: "HEAD".into(),
                ours: vec!["ours 1\n".into(), "ours 2\n".into()],
                base: None,
                theirs: vec!["theirs\n".into()],
                theirs_label: "feature".into(),
            }
        );
        assert!(matches!(&blocks[3], ConflictBlock::Conflict { base: Some(b), .. } if b == &vec!["b\n".to_string()]));
        assert_eq!(conflict_marker_count(TEXT), 2);
    }

    #[test]
    fn resolves_one_block_and_keeps_the_other() {
        let once = resolve_block(TEXT, 0, BlockChoice::Theirs).unwrap();
        assert_eq!(conflict_marker_count(&once), 1);
        assert!(once.starts_with("top\ntheirs\nmiddle\n<<<<<<< HEAD\na\n||||||| base\nb\n=======\nc\n>>>>>>> feature\nend\n"));
        let twice = resolve_block(&once, 0, BlockChoice::Both).unwrap();
        assert_eq!(twice, "top\ntheirs\nmiddle\na\nc\nend\n");
        assert!(resolve_block(&twice, 0, BlockChoice::Ours).is_none());
    }

    #[test]
    fn keeps_carriage_returns() {
        let text = "x\r\n<<<<<<< HEAD\r\nmine\r\n=======\r\nyours\r\n>>>>>>> b\r\ny\r\n";
        assert_eq!(resolve_block(text, 0, BlockChoice::Ours).unwrap(), "x\r\nmine\r\ny\r\n");
        assert_eq!(resolve_block(text, 0, BlockChoice::Both).unwrap(), "x\r\nmine\r\nyours\r\ny\r\n");
    }

    #[test]
    fn an_unfinished_marker_is_text() {
        let text = "<<<<<<< HEAD\nonly\n";
        assert_eq!(parse_conflicts(text), vec![ConflictBlock::Common(vec!["<<<<<<< HEAD\n".into(), "only\n".into()])]);
        assert!(resolve_block(text, 0, BlockChoice::Ours).is_none());
    }

    #[test]
    fn reads_the_operation_in_progress() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(in_progress(dir.path()), None);
        std::fs::write(dir.path().join("MERGE_HEAD"), "abc\n").unwrap();
        std::fs::write(dir.path().join("MERGE_MSG"), "Merge branch 'feature/x'\n\n# Conflicts:\n").unwrap();
        assert_eq!(in_progress(dir.path()), Some(InProgress::Merge { theirs: Some("feature/x".into()) }));
        std::fs::create_dir(dir.path().join("rebase-merge")).unwrap();
        std::fs::write(dir.path().join("rebase-merge").join("head-name"), "refs/heads/topic\n").unwrap();
        std::fs::write(dir.path().join("rebase-merge").join("orig-head"), "abc\n").unwrap();
        std::fs::write(dir.path().join("rebase-merge").join("onto"), "def\n").unwrap();
        std::fs::write(dir.path().join("rebase-merge").join("onto_name"), "main\n").unwrap();
        std::fs::write(dir.path().join("rebase-merge").join("msgnum"), "2\n").unwrap();
        std::fs::write(dir.path().join("rebase-merge").join("end"), "3\n").unwrap();
        assert_eq!(
            in_progress(dir.path()),
            Some(InProgress::Rebase { onto: Some("main".into()), branch: Some("topic".into()), step: Some((2, 3)) })
        );
        assert_eq!(merge_message(dir.path()).as_deref(), Some("Merge branch 'feature/x'"));
    }
}
