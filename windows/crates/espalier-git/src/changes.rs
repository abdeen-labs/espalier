// A commit's changed files and a file's diff in it. The files come from
// GitKit's getChangedFiles and parseRawLogWithNumstat (Git/GitLog.swift);
// the diff from `git log --patch`, read by a small unified-diff reader
// that keeps what the diff view draws: hunks and their lines.

use std::path::Path;

use crate::diffs::DiffContent;
use crate::runner::{ExecOptions, GitOutput, GitRuntime};
use crate::status::AppFileStatusKind;
use crate::GitError;

/// A file a commit changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedFile {
    pub path: String,
    /// The path before a rename or copy.
    pub old_path: Option<String>,
    pub kind: AppFileStatusKind,
    /// Lines added and deleted; None for a binary file (`-` in numstat).
    pub added: Option<u32>,
    pub deleted: Option<u32>,
    /// A submodule on either side.
    pub is_submodule: bool,
}

/// The files a commit changed, and its lines added and deleted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changeset {
    pub files: Vec<CommittedFile>,
    pub lines_added: u32,
    pub lines_deleted: u32,
}

/// Escapes a path so git matches it as is (`literalPathspec`): `*`, `?`,
/// `[`, and a leading `:` stay literal.
pub fn literal_pathspec(path: &str) -> String {
    format!(":(literal){path}")
}

/// The files `sha` changed against its first parent, renames and copies
/// detected.
pub fn get_changed_files(runtime: &GitRuntime, path: &Path, sha: &str) -> Result<Changeset, GitError> {
    // -M before -C would miss copies; the order matters.
    let args = [
        "log", sha, "-C", "-M", "-m", "-1", "--no-show-signature", "--first-parent", "--raw",
        "--format=format:", "--numstat", "-z", "--",
    ];
    let output = runtime.git(&args, path, "getChangedFiles", &ExecOptions::default())?;
    parse_raw_log_with_numstat(&output.stdout_text())
}

/// The files changed from the commit `base` to `head`.
pub fn get_changed_files_between(runtime: &GitRuntime, path: &Path, base: &str, head: &str) -> Result<Changeset, GitError> {
    let args = ["diff", "-C", "-M", "--raw", "--numstat", "-z", "--no-ext-diff", base, head, "--"];
    let output = runtime.git(&args, path, "getBranchMergeBaseChangedFiles", &ExecOptions::default())?;
    parse_raw_log_with_numstat(&output.stdout_text())
}

fn map_raw_status(status: &str) -> AppFileStatusKind {
    match status.trim() {
        "M" => AppFileStatusKind::Modified,
        "A" => AppFileStatusKind::New,
        "?" => AppFileStatusKind::Untracked,
        "D" => AppFileStatusKind::Deleted,
        s if s.starts_with('R') => AppFileStatusKind::Renamed,
        s if s.starts_with('C') => AppFileStatusKind::Copied,
        // Type changes and the rest show as modified.
        _ => AppFileStatusKind::Modified,
    }
}

/// Parses `--raw --numstat -z` output: every raw record
/// (`:<srcMode> <dstMode> <srcSha> <dstSha> <status>`, then its path, or its
/// old and new paths), then a numstat record per file in the same order.
pub fn parse_raw_log_with_numstat(stdout: &str) -> Result<Changeset, GitError> {
    let fields: Vec<&str> = stdout.split('\0').collect();
    let mut set = Changeset::default();
    let mut numstat_count = 0;
    let invalid = |m: &str| GitError::Parse(m.into());

    let mut i = 0;
    while i + 1 < fields.len() {
        let field = fields[i];
        if let Some(raw) = field.strip_prefix(':') {
            let status = raw.rsplit(' ').next().unwrap_or_default();
            let is_submodule = raw.split(' ').take(2).any(|mode| mode == "160000");
            // `/^R|C/`: starts with R, or contains C.
            let renamed_or_copied = status.starts_with('R') || status.contains('C');
            let old_path = if renamed_or_copied {
                i += 1;
                Some(fields.get(i).ok_or_else(|| invalid("Missing old path"))?.to_string())
            } else {
                None
            };
            i += 1;
            let path = fields.get(i).ok_or_else(|| invalid("Missing path"))?.to_string();
            set.files.push(CommittedFile { path, old_path, kind: map_raw_status(status), added: None, deleted: None, is_submodule });
            i += 1;
        } else {
            // `(\d+|-)\t(\d+|-)\t<path>`; a rename's paths follow in two fields.
            let mut parts = field.splitn(3, '\t');
            let count = |p: Option<&str>| -> Result<Option<u32>, GitError> {
                match p {
                    Some("-") => Ok(None),
                    Some(n) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
                        n.parse().map(Some).map_err(|_| invalid("Invalid numstat line"))
                    }
                    _ => Err(invalid("Invalid numstat line")),
                }
            };
            let added = count(parts.next())?;
            let deleted = count(parts.next())?;
            let file = set
                .files
                .get_mut(numstat_count)
                .ok_or_else(|| invalid("Invalid numstat line: no file for entry"))?;
            file.added = added;
            file.deleted = deleted;
            set.lines_added += added.unwrap_or(0);
            set.lines_deleted += deleted.unwrap_or(0);
            if matches!(file.kind, AppFileStatusKind::Renamed | AppFileStatusKind::Copied) {
                i += 2;
            }
            numstat_count += 1;
            i += 1;
        }
    }
    Ok(set)
}

// MARK: - Diffs

/// What a diff line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiffLineKind {
    Context,
    Add,
    Delete,
    /// The hunk's `@@ -a,b +c,d @@` line.
    Hunk,
}

/// A line of a diff, with its numbers in the old and new file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    /// The text without its `+`, `-`, or ` ` prefix (the whole line for a hunk).
    pub text: String,
    pub old_number: Option<u32>,
    pub new_number: Option<u32>,
    /// The line is its file's last and has no newline after it (git's
    /// "\\ No newline at end of file").
    pub no_trailing_newline: bool,
}

impl DiffLine {
    /// The text as shown: without a carriage return before the newline.
    pub fn display_text(&self) -> &str {
        self.text.strip_suffix('\r').unwrap_or(&self.text)
    }

    /// An added or deleted line, which a commit can include or leave out.
    pub fn is_change(&self) -> bool {
        matches!(self.kind, DiffLineKind::Add | DiffLineKind::Delete)
    }
}

/// A file's diff: its lines, or what it shows instead of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileDiff {
    pub lines: Vec<DiffLine>,
    pub content: DiffContent,
    /// The line endings git will convert, from and to.
    pub line_endings: Option<(String, String)>,
    /// The lines have invisible characters that change the order text is
    /// read in.
    pub has_hidden_bidi_chars: bool,
}

/// The diff of `file` in `sha` against its first parent.
pub fn get_commit_diff(runtime: &GitRuntime, path: &Path, sha: &str, file: &CommittedFile) -> Result<FileDiff, GitError> {
    Ok(parse_unified_diff(&commit_diff_output(runtime, path, sha, file, &[])?.stdout_text()))
}

/// Git's output for that diff, with `extra` options.
pub(crate) fn commit_diff_output(
    runtime: &GitRuntime,
    path: &Path,
    sha: &str,
    file: &CommittedFile,
    extra: &[&str],
) -> Result<GitOutput, GitError> {
    let mut args = vec![
        "log".to_string(), sha.into(), "-C".into(), "-M".into(), "-m".into(), "-1".into(),
        "--first-parent".into(), "--patch".into(), "--format=".into(), "--no-color".into(),
        "--no-ext-diff".into(), "--no-show-signature".into(),
    ];
    args.extend(extra.iter().map(|a| a.to_string()));
    args.push("--".into());
    if let Some(old) = &file.old_path {
        args.push(literal_pathspec(old));
    }
    args.push(literal_pathspec(&file.path));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    runtime.git(&args, path, "getCommitDiff", &ExecOptions::default())
}

/// A file's diff from the commit `base` to `head`.
pub(crate) fn range_diff_output(
    runtime: &GitRuntime,
    path: &Path,
    (base, head): (&str, &str),
    file: &CommittedFile,
    extra: &[&str],
) -> Result<GitOutput, GitError> {
    let mut args = vec!["diff", "-C", "-M", "--patch", "--no-color", "--no-ext-diff"];
    args.extend(extra);
    args.extend([base, head, "--"]);
    let paths: Vec<String> = file.old_path.iter().chain([&file.path]).map(|p| literal_pathspec(p)).collect();
    args.extend(paths.iter().map(String::as_str));
    runtime.git(&args, path, "getBranchMergeBaseDiff", &ExecOptions::default())
}

/// Whether `text` has invisible characters that change the order it's read in.
pub(crate) fn contains_hidden_bidi_chars(text: &str) -> bool {
    !text.is_ascii() && text.contains(is_hidden_bidi_char)
}

/// An invisible character that changes the order text is read in.
fn is_hidden_bidi_char(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Reads a unified diff's hunks. Header lines before the first hunk are
/// skipped; a "\\ No newline at end of file" marker marks the line before
/// it. Lines keep their bytes, a carriage return included, so a patch made
/// from them applies.
pub fn parse_unified_diff(text: &str) -> FileDiff {
    let mut diff = FileDiff::default();
    let (mut old, mut new) = (0u32, 0u32);
    let mut in_hunk = false;
    for line in text.split('\n') {
        if let Some(rest) = line.strip_prefix("@@ ") {
            // @@ -a[,b] +c[,d] @@
            let mut nums = rest.split(' ');
            let start = |s: Option<&str>, sign: char| {
                s.and_then(|s| s.strip_prefix(sign)).and_then(|s| s.split(',').next()).and_then(|n| n.parse().ok())
            };
            old = start(nums.next(), '-').unwrap_or(0);
            new = start(nums.next(), '+').unwrap_or(0);
            in_hunk = true;
            diff.lines.push(DiffLine { kind: DiffLineKind::Hunk, text: line.into(), old_number: None, new_number: None, no_trailing_newline: false });
            continue;
        }
        if !in_hunk {
            if line.starts_with("Binary files ") {
                diff.content = DiffContent::Binary;
            }
            continue;
        }
        let (kind, rest) = match line.chars().next() {
            Some('+') => (DiffLineKind::Add, &line[1..]),
            Some('-') => (DiffLineKind::Delete, &line[1..]),
            Some(' ') => (DiffLineKind::Context, &line[1..]),
            Some('\\') => {
                if let Some(last) = diff.lines.last_mut().filter(|l| l.kind != DiffLineKind::Hunk) {
                    last.no_trailing_newline = true;
                }
                continue;
            }
            // A new file's header ends the hunk (several files in one output).
            _ => {
                in_hunk = false;
                continue;
            }
        };
        let (old_number, new_number) = match kind {
            DiffLineKind::Add => (None, Some(new)),
            DiffLineKind::Delete => (Some(old), None),
            _ => (Some(old), Some(new)),
        };
        if kind != DiffLineKind::Add {
            old += 1;
        }
        if kind != DiffLineKind::Delete {
            new += 1;
        }
        diff.has_hidden_bidi_chars |= contains_hidden_bidi_chars(rest);
        diff.lines.push(DiffLine { kind, text: rest.into(), old_number, new_number, no_trailing_newline: false });
    }
    diff
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_raw_records_with_their_numstats() {
        let out = ":100644 100644 aaa bbb M\0a.txt\0:000000 100644 000 ccc A\0new.txt\0:100644 100644 ddd eee R087\0old.txt\0moved.txt\03\t1\ta.txt\0-\t-\tnew.txt\05\t2\0old.txt\0moved.txt\0";
        let set = parse_raw_log_with_numstat(out).unwrap();
        assert_eq!(set.files.len(), 3);
        assert_eq!(set.files[0].added, Some(3));
        assert_eq!(set.files[1].kind, AppFileStatusKind::New);
        assert_eq!(set.files[1].added, None);
        assert_eq!(set.files[2].kind, AppFileStatusKind::Renamed);
        assert_eq!(set.files[2].old_path.as_deref(), Some("old.txt"));
        assert_eq!(set.files[2].deleted, Some(2));
        assert_eq!((set.lines_added, set.lines_deleted), (8, 3));
    }

    #[test]
    fn rejects_a_numstat_without_its_file() {
        assert!(parse_raw_log_with_numstat("1\t1\ta\0").is_err());
    }

    #[test]
    fn numbers_diff_lines() {
        let diff = parse_unified_diff(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@ fn\n one\n-two\n+TWO\n+2b\n three\n\\ No newline at end of file\n",
        );
        let kinds: Vec<_> = diff.lines.iter().map(|l| l.kind).collect();
        use DiffLineKind::*;
        assert_eq!(kinds, [Hunk, Context, Delete, Add, Add, Context]);
        assert_eq!(diff.lines[2].old_number, Some(2));
        assert_eq!(diff.lines[4].new_number, Some(3));
        assert_eq!((diff.lines[5].old_number, diff.lines[5].new_number), (Some(3), Some(4)));
        assert!(diff.lines[5].no_trailing_newline);
        assert!(!diff.lines[4].no_trailing_newline);
    }

    #[test]
    fn marks_binary_diffs() {
        assert_eq!(parse_unified_diff("diff --git a/i b/i\nBinary files a/i and b/i differ\n").content, DiffContent::Binary);
    }
}
