// Throwing changes away and taking commits back. Ported from EspalierCore's
// DiscardOperations and UndoAndReset and GitKit's GitApply, GitReset and
// GitCheckoutIndex.

use std::collections::HashSet;
use std::path::Path;

use crate::changes::{literal_pathspec, DiffLineKind, FileDiff};
use crate::status::{AppFileStatusKind, FileEntry, UnmergedEntrySummary, WorkingDirectoryFile};
use crate::working::{format_hunk_header, format_hunk_lines, format_patch_header, hunks, is_byte_exact, patched_start_line, LineSelection};
use crate::{get_status, ExecOptions, GitError, GitRuntime};

/// Where discarded files go.
pub trait Trash {
    /// Moves the file or folder at `path` to the Recycle Bin.
    fn move_to_trash(&self, path: &Path) -> Result<(), String>;
}

/// Whether git puts a discarded file back from the index: a change to a
/// tracked file. A new file is removed instead.
fn is_restored_from_index(status: &FileEntry) -> bool {
    match status {
        FileEntry::Ordinary { kind, .. } => matches!(kind, AppFileStatusKind::Modified | AppFileStatusKind::Deleted),
        FileEntry::Renamed { .. } | FileEntry::Copied { .. } | FileEntry::Untracked { .. } => false,
        FileEntry::Conflicted { action, .. } => matches!(
            action,
            UnmergedEntrySummary::BothModified | UnmergedEntrySummary::BothAdded | UnmergedEntrySummary::AddedByUs | UnmergedEntrySummary::DeletedByThem
        ),
    }
}

pub(crate) fn is_submodule(file: &WorkingDirectoryFile) -> bool {
    match &file.status {
        FileEntry::Ordinary { submodule, .. }
        | FileEntry::Renamed { submodule, .. }
        | FileEntry::Copied { submodule, .. }
        | FileEntry::Conflicted { submodule, .. }
        | FileEntry::Untracked { submodule } => submodule.is_some(),
    }
}

/// The paths a discard removes from the working copy.
fn discarded_paths(files: &[WorkingDirectoryFile]) -> HashSet<String> {
    files
        .iter()
        .filter(|f| f.status.kind() != AppFileStatusKind::Deleted && !is_submodule(f))
        .map(|f| f.path.clone())
        .collect()
}

/// What stands where a discard would restore a file and isn't being
/// discarded too: a file where a folder must be, or a folder holding other
/// things where a file must be. Restoring would delete them.
fn items_in_the_way(files: &[WorkingDirectoryFile], discarded: &HashSet<String>, root: &Path) -> Vec<String> {
    let mut in_the_way = Vec::new();
    let add = |path: String, list: &mut Vec<String>| {
        if !list.contains(&path) {
            list.push(path);
        }
    };
    for file in files.iter().filter(|f| !is_submodule(f) && is_restored_from_index(&f.status)) {
        let components: Vec<&str> = file.path.split('/').collect();
        let mut folder = String::new();
        let mut parents_ok = true;
        for component in &components[..components.len() - 1] {
            if !folder.is_empty() {
                folder.push('/');
            }
            folder.push_str(component);
            match std::fs::symlink_metadata(root.join(&folder)) {
                Ok(m) if m.is_dir() => {}
                Err(_) => {
                    parents_ok = false;
                    break;
                }
                Ok(_) => {
                    if !discarded.contains(&folder) {
                        add(folder.clone(), &mut in_the_way);
                    }
                    parents_ok = false;
                    break;
                }
            }
        }
        if !parents_ok {
            continue;
        }
        if let Ok(m) = std::fs::symlink_metadata(root.join(&file.path)) {
            if m.is_dir() && !holds_only_discarded(&file.path, discarded, root) {
                add(file.path.clone(), &mut in_the_way);
            }
        }
    }
    in_the_way
}

fn holds_only_discarded(path: &str, discarded: &HashSet<String>, root: &Path) -> bool {
    let mut pending = vec![path.to_string()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&folder)) else { return false };
        for entry in entries.flatten() {
            let child = format!("{folder}/{}", entry.file_name().to_string_lossy());
            if discarded.contains(&child) {
                continue;
            }
            if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                return false;
            }
            pending.push(child);
        }
    }
    true
}

/// Discards `files`' changes: each file that isn't a deletion goes to the
/// Recycle Bin (or, with no `trash`, is deleted when git can't restore it),
/// then git restores the tracked ones from HEAD. Nothing standing in the
/// way of a restored file is deleted: with a Recycle Bin it goes there
/// first, without one the discard stops before changing anything. When
/// the Recycle Bin refuses a file, the files done so far are restored and
/// the discard stops.
pub fn discard_changes(
    runtime: &GitRuntime,
    path: &Path,
    files: &[WorkingDirectoryFile],
    trash: Option<&dyn Trash>,
    base: &ExecOptions,
) -> Result<(), GitError> {
    let discarded = discarded_paths(files);
    let in_the_way = items_in_the_way(files, &discarded, path);
    if !in_the_way.is_empty() {
        let names = in_the_way.iter().map(|p| format!("\u{201C}{p}\u{201D}")).collect::<Vec<_>>().join(", ");
        let Some(trash) = trash else {
            return Err(GitError::Parse(format!("Discarding would delete {names}.")));
        };
        for item in &in_the_way {
            let full = path.join(item);
            if full.symlink_metadata().is_ok() {
                trash.move_to_trash(&full).map_err(|e| {
                    GitError::Parse(format!("Discarding would delete {names}. It couldn't be moved to the Recycle Bin: {e}"))
                })?;
            }
        }
    }
    let mut processed: Vec<WorkingDirectoryFile> = Vec::new();
    for file in files {
        if file.status.kind() != AppFileStatusKind::Deleted && !is_submodule(file) {
            let full = path.join(&file.path);
            if full.symlink_metadata().is_ok() {
                match trash {
                    Some(trash) => {
                        if let Err(e) = trash.move_to_trash(&full) {
                            restore_from_index(runtime, path, &processed, base)?;
                            return Err(GitError::Parse(format!("{} couldn't be moved to the Recycle Bin: {e}", file.path)));
                        }
                    }
                    None if !is_restored_from_index(&file.status) => {
                        if full.is_dir() {
                            return Err(GitError::Parse(format!("{} is a folder.", file.path)));
                        }
                        std::fs::remove_file(&full).map_err(|e| GitError::Parse(format!("Couldn't delete {}: {e}", file.path)))?;
                    }
                    None => {}
                }
            }
        }
        processed.push(file.clone());
    }
    restore_from_index(runtime, path, &processed, base)
}

/// Resets the files' index entries to HEAD and checks them out: a rename's
/// old path comes back unless another file took its place.
fn restore_from_index(runtime: &GitRuntime, path: &Path, files: &[WorkingDirectoryFile], base: &ExecOptions) -> Result<(), GitError> {
    if files.is_empty() {
        return Ok(());
    }
    let discarded: HashSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
    let mut checkout = Vec::new();
    let mut reset = Vec::new();
    let mut submodules = Vec::new();
    for file in files {
        match (&file.status, &file.old_path) {
            (FileEntry::Renamed { .. }, Some(old)) => {
                reset.push(file.path.clone());
                reset.push(old.clone());
                if discarded.contains(old.as_str()) || path.join(old).symlink_metadata().is_err() {
                    checkout.push(old.clone());
                }
            }
            (FileEntry::Copied { .. }, _) => reset.push(file.path.clone()),
            _ if is_submodule(file) => {
                submodules.push(file.path.clone());
                reset.push(file.path.clone());
            }
            _ => {
                checkout.push(file.path.clone());
                reset.push(file.path.clone());
            }
        }
    }
    let in_index = index_changes(runtime, path, base)?;
    let reset: Vec<String> = reset.into_iter().filter(|p| in_index.contains(p)).collect();
    let has_head = runtime
        .git(&["rev-parse", "--verify", "--quiet", "HEAD"], path, "getHead", &ExecOptions { success_exit_codes: vec![0, 1], ..base.clone() })?
        .exit_code
        == 0;
    if !reset.is_empty() {
        let specs: Vec<String> = reset.iter().map(|p| literal_pathspec(p)).collect();
        let mut args: Vec<&str> = if has_head { vec!["reset", "-q", "HEAD", "--"] } else { vec!["rm", "--cached", "-q", "-r", "--ignore-unmatch", "--"] };
        args.extend(specs.iter().map(String::as_str));
        runtime.git(&args, path, "resetPaths", base)?;
    }
    if !submodules.is_empty() {
        let mut args = vec!["submodule", "update", "--recursive", "--force", "--"];
        args.extend(submodules.iter().map(String::as_str));
        runtime.git(&args, path, "resetSubmodulePaths", base)?;
    }
    let checkout: Vec<&String> = checkout.iter().filter(|p| !submodules.contains(p)).collect();
    if !checkout.is_empty() {
        let mut options = base.clone();
        options.stdin = Some(checkout.iter().map(|p| p.as_str()).collect::<Vec<_>>().join("\0").into_bytes());
        options.success_exit_codes = vec![0, 1];
        runtime.git(&["checkout-index", "-f", "-u", "-q", "--stdin", "-z"], path, "checkoutIndex", &options)?;
    }
    Ok(())
}

/// The paths whose index entry differs from HEAD's (or, on an unborn
/// branch, every path in the index).
fn index_changes(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<HashSet<String>, GitError> {
    let args = ["diff-index", "--cached", "--name-only", "--no-renames", "-z"];
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 128];
    let mut out = runtime.git(&[&args[..], &["HEAD", "--"]].concat(), path, "getIndexChanges", &options)?;
    if out.exit_code == 128 {
        let empty = runtime.git(&["hash-object", "-t", "tree", "--stdin"], path, "getNullTreeSHA", &ExecOptions { stdin: Some(Vec::new()), ..base.clone() })?;
        let tree = empty.stdout_text().trim().to_string();
        out = runtime.git(&[&args[..], &[tree.as_str()]].concat(), path, "getIndexChanges", base)?;
    }
    Ok(out.stdout_text().split('\0').filter(|p| !p.is_empty()).map(String::from).collect())
}

/// A patch that takes the selected lines out of the working copy: an
/// addition removed, a deletion put back (formatPatchToDiscardChanges).
pub fn format_patch_to_discard(file_path: &str, diff: &FileDiff, selection: &LineSelection) -> Option<String> {
    let mut patch = String::new();
    let mut line_delta: i64 = 0;
    for (start, hunk) in hunks(diff) {
        let Some(header) = diff.lines.get(start).filter(|l| l.kind == DiffLineKind::Hunk) else { continue };
        let new_start = hunk_new_start(&header.text);
        let mut lines = Vec::new();
        // The working copy's lines (the patch's old side) and the result's.
        let (mut old_count, mut new_count) = (0i64, 0i64);
        let mut any_change = false;
        for (offset, line) in hunk.iter().enumerate() {
            let index = start + 1 + offset;
            match line.kind {
                DiffLineKind::Hunk => {}
                DiffLineKind::Context => {
                    lines.push((line, ' '));
                    old_count += 1;
                    new_count += 1;
                }
                _ if selection.is_selected(index) => {
                    if line.kind == DiffLineKind::Add {
                        lines.push((line, '-'));
                        old_count += 1;
                    } else {
                        lines.push((line, '+'));
                        new_count += 1;
                    }
                    any_change = true;
                }
                DiffLineKind::Add => {
                    lines.push((line, ' '));
                    old_count += 1;
                    new_count += 1;
                }
                // An unselected deletion isn't in the working copy.
                _ => {}
            }
        }
        if !any_change {
            continue;
        }
        let result_start = patched_start_line(new_start, old_count, new_count, line_delta);
        patch += &format_hunk_header(new_start, old_count, result_start, new_count);
        patch += &format_hunk_lines(&lines);
        line_delta += new_count - old_count;
    }
    (!patch.is_empty()).then(|| format_patch_header(Some(file_path), Some(file_path)) + &patch)
}

/// The new side's first line in a `@@ -a[,b] +c[,d] @@` header.
fn hunk_new_start(header: &str) -> i64 {
    header
        .split(" +")
        .nth(1)
        .and_then(|rest| rest.split([',', ' ']).next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// Discards the selected lines of `file`, whose diff was `diff` when they
/// were chosen. Stops when the file changed since then.
pub fn discard_lines(
    runtime: &GitRuntime,
    path: &Path,
    file: &WorkingDirectoryFile,
    diff: &FileDiff,
    selection: &LineSelection,
    base: &ExecOptions,
) -> Result<(), GitError> {
    if !is_byte_exact(diff) {
        return Err(GitError::Parse(format!(
            "Some lines of {} can't be discarded on their own because the file isn't UTF-8 text. Discard the whole file instead.",
            file.path
        )));
    }
    let now = crate::working::get_working_directory_diff(runtime, path, file, base)?;
    if &now != diff {
        return Err(GitError::Parse("The file changed since its changes were shown. Review them and try again.".into()));
    }
    let Some(patch) = format_patch_to_discard(&file.path, diff, selection) else { return Ok(()) };
    let mut options = base.clone();
    options.stdin = Some(patch.into_bytes());
    runtime.git(&["apply", "--unidiff-zero", "--whitespace=nowarn", "-"], path, "discardChangesFromSelection", &options).map(|_| ())
}

/// Undoes HEAD's commit, `sha`, keeping its changes in the working copy:
/// a mixed reset to its parent, or for a first commit, removing the branch
/// so every file is new again. Stops when HEAD moved.
pub fn undo_commit(runtime: &GitRuntime, path: &Path, sha: &str, base: &ExecOptions) -> Result<(), GitError> {
    let head = runtime.git(&["rev-parse", "HEAD"], path, "getHead", base)?.stdout_text().trim().to_string();
    if head != sha {
        return Err(GitError::Parse("Only the latest commit on the branch can be undone.".into()));
    }
    let parents = runtime.git(&["rev-list", "--parents", "-n", "1", sha], path, "getParents", base)?.stdout_text();
    let parent = parents.split_whitespace().nth(1).map(String::from);
    match parent {
        Some(parent) => runtime.git(&["reset", "-q", &parent], path, "reset", base).map(|_| ()),
        None => {
            let symbolic = runtime.git(&["symbolic-ref", "-q", "HEAD"], path, "getBranch", &ExecOptions { success_exit_codes: vec![0, 1], ..base.clone() })?;
            if symbolic.exit_code != 0 {
                return Err(GitError::Parse("The first commit can only be undone on a branch.".into()));
            }
            // Files deleted since come back first, so they're kept as new.
            if let Some(status) = get_status(runtime, path, true)? {
                let deleted: Vec<String> =
                    status.files.iter().filter(|f| f.status.kind() == AppFileStatusKind::Deleted).map(|f| literal_pathspec(&f.path)).collect();
                if !deleted.is_empty() {
                    let mut args = vec!["checkout", "HEAD", "--"];
                    args.extend(deleted.iter().map(String::as_str));
                    runtime.git(&args, path, "checkoutPaths", base)?;
                }
            }
            runtime.git(&["update-ref", "-m", "Reverting first commit", "-d", "HEAD"], path, "deleteRef", base)?;
            let staged = runtime.git(&["ls-files", "--cached", "-z"], path, "undoFirstCommit", base)?;
            if !staged.stdout.is_empty() {
                runtime.git(&["rm", "--cached", "-r", "-f", "-q", "--", "."], path, "unstageAllFiles", base)?;
            }
            Ok(())
        }
    }
}

/// The Recycle Bin, through the shell.
#[cfg(windows)]
pub struct RecycleBin;

#[cfg(windows)]
impl Trash for RecycleBin {
    fn move_to_trash(&self, path: &Path) -> Result<(), String> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW};
        // A double-null-terminated list of one path.
        let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
        from.extend([0, 0]);
        let mut op = SHFILEOPSTRUCTW {
            hwnd: std::ptr::null_mut(),
            wFunc: FO_DELETE,
            pFrom: from.as_ptr(),
            pTo: std::ptr::null(),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
            fAnyOperationsAborted: 0,
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: std::ptr::null(),
        };
        // SAFETY: the struct and its strings outlive the call.
        let result = unsafe { SHFileOperationW(&mut op) };
        if result != 0 || op.fAnyOperationsAborted != 0 {
            return Err(format!("the shell refused it (code {result:#x})"));
        }
        Ok(())
    }
}
