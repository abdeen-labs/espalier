// All Work: everything on the current branch that isn't in its base, its
// commits since the merge base and the uncommitted changes as one list, for
// reading (AllWorkModel.swift, GitDiff.swift). Nothing here writes to the
// repository.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::changes::{literal_pathspec, parse_raw_log_with_numstat, CommittedFile};
use crate::runner::{ExecOptions, GitOutput, GitRuntime};
use crate::status::{AppFileStatusKind, FileEntry, WorkingDirectoryFile};
use crate::GitError;

/// How the current branch compares with its base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllWorkComparison {
    pub base_name: String,
    pub merge_base: String,
    /// Commits since the merge base.
    pub commit_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllWorkFile {
    /// The change since the merge base; its counts are None for a binary
    /// file, and for an untracked one.
    pub file: CommittedFile,
    /// Names the content the file has now, so a mark on it ends when the
    /// file changes.
    pub content_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllWork {
    pub comparison: AllWorkComparison,
    /// None when only the comparison was asked for, or there are no commits.
    pub files: Option<Vec<AllWorkFile>>,
}

/// The content of a file that's gone.
const DELETED: &str = "deleted";

/// Compares HEAD with `base`, a branch's name and ref, and lists every file
/// that differs when `changed`, the uncommitted files, is given. None when
/// the two have no commit in common.
pub fn all_work(
    runtime: &GitRuntime,
    path: &Path,
    (base_name, base_ref): (&str, &str),
    changed: Option<&[WorkingDirectoryFile]>,
    options: &ExecOptions,
) -> Result<Option<AllWork>, GitError> {
    let mut quiet = options.clone();
    // 1: nothing in common; 128: a ref that isn't there.
    quiet.success_exit_codes = vec![0, 1, 128];
    let found = runtime.git(&["merge-base", base_ref, "HEAD"], path, "getMergeBase", &quiet)?;
    let merge_base = found.stdout_text().trim().to_string();
    if found.exit_code != 0 || merge_base.is_empty() {
        return Ok(None);
    }
    let range = format!("{merge_base}..HEAD");
    let commit_count = runtime.git(&["rev-list", "--count", &range, "--"], path, "getAheadBehind", options)?.stdout_text();
    let commit_count = commit_count.trim().parse().map_err(|_| GitError::Parse("Git's commit count couldn't be read.".into()))?;
    let comparison = AllWorkComparison { base_name: base_name.to_string(), merge_base, commit_count };
    let Some(changed) = changed.filter(|_| commit_count > 0) else {
        return Ok(Some(AllWork { comparison, files: None }));
    };

    let args = ["--no-optional-locks", "diff", "--no-ext-diff", "-C", "-M", "-z", "--raw", "--numstat", "--end-of-options", &comparison.merge_base, "--"];
    let mut files = parse_raw_log_with_numstat(&runtime.git(&args, path, "getWorkingTreeChangedFiles", options)?.stdout_text())?.files;
    let mut listed: HashSet<String> = files.iter().map(|f| f.path.clone()).collect();
    for file in changed.iter().filter(|f| f.status.kind() == AppFileStatusKind::Untracked) {
        if listed.insert(file.path.clone()) {
            files.push(CommittedFile {
                path: file.path.clone(),
                old_path: None,
                kind: AppFileStatusKind::Untracked,
                added: None,
                deleted: None,
                is_submodule: matches!(&file.status, FileEntry::Untracked { submodule: Some(_) }),
            });
        }
    }
    files.sort_by_cached_key(|f| f.path.to_lowercase());
    let mut ids = content_ids(runtime, path, &files, options)?;
    let files = files
        .into_iter()
        .map(|file| {
            let content_id = ids.remove(&file.path).unwrap_or_else(|| DELETED.into());
            AllWorkFile { file, content_id }
        })
        .collect();
    Ok(Some(AllWork { comparison, files: Some(files) }))
}

/// Each file's content on disk, named by its hash; a submodule's, by its
/// checked-out commit.
fn content_ids(runtime: &GitRuntime, path: &Path, files: &[CommittedFile], options: &ExecOptions) -> Result<HashMap<String, String>, GitError> {
    let mut ids = HashMap::new();
    let mut paths = Vec::new();
    for file in files.iter().filter(|f| f.kind != AppFileStatusKind::Deleted) {
        let full = path.join(&file.path);
        let Ok(info) = std::fs::symlink_metadata(&full) else { continue };
        if !info.is_dir() {
            paths.push(file.path.as_str());
            continue;
        }
        let mut quiet = options.clone();
        quiet.success_exit_codes = vec![0, 1, 128];
        let head = runtime.git(&["rev-parse", "--verify", "--quiet", "HEAD"], &full, "getSubmoduleContentID", &quiet)?;
        if head.exit_code == 0 {
            ids.insert(file.path.clone(), format!("submodule:{}", head.stdout_text().trim()));
        }
    }
    if paths.is_empty() {
        return Ok(ids);
    }
    // Paths on standard input, one a line, are plain paths, and there's no
    // limit to how many.
    let mut input = options.clone();
    input.stdin = Some((paths.join("\n") + "\n").into_bytes());
    let hashes = runtime.git(&["hash-object", "--no-filters", "--stdin-paths"], path, "getContentIDs", &input)?.stdout_text();
    ids.extend(paths.iter().zip(hashes.lines()).map(|(path, hash)| (path.to_string(), hash.trim().to_string())));
    Ok(ids)
}

/// Git's output for a listed file's diff from `base` to the working tree.
pub(crate) fn since_diff_output(
    runtime: &GitRuntime,
    path: &Path,
    base: &str,
    file: &CommittedFile,
    options: &ExecOptions,
    extra: &[&str],
) -> Result<GitOutput, GitError> {
    let mut options = options.clone();
    let mut args = vec!["--no-optional-locks", "diff", "--no-ext-diff", "--no-color"];
    args.extend(extra);
    let paths: Vec<String>;
    if file.kind == AppFileStatusKind::Untracked && !file.is_submodule {
        // `--no-index` exits as `diff` does: 1 when the files differ.
        options.success_exit_codes = vec![0, 1];
        args.extend(["--no-index", "--", "/dev/null", &file.path]);
    } else {
        paths = file.old_path.iter().chain([&file.path]).map(|p| literal_pathspec(p)).collect();
        args.extend(["-C", "-M", "--end-of-options", base, "--"]);
        args.extend(paths.iter().map(String::as_str));
    }
    runtime.git(&args, path, "getWorkingTreeDiff", &options)
}
