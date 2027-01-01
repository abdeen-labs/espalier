// The working copy: its files' diffs, which of their changed lines go into
// the commit, the patch those lines make, staging, and committing. Ported
// from GitKit's GitDiff (getWorkingDirectoryDiff), DiffSelection,
// PatchFormatter (formatPatch), GitUpdateIndex (stageFiles), GitApply
// (applyPatchToIndex), and GitCommit (createCommit).

use std::collections::BTreeSet;
use std::path::Path;

use crate::changes::{literal_pathspec, parse_unified_diff, DiffLine, DiffLineKind, FileDiff};
use crate::discard::is_submodule;
use crate::runner::{ExecOptions, GitOutput, GitRuntime};
use crate::status::{AppFileStatusKind, WorkingDirectoryFile};
use crate::GitError;

// MARK: - Diffs

/// The diff of a changed file in the working copy against HEAD: a new or
/// untracked file against nothing, a renamed one against the index (which
/// holds the rename). Without diff drivers or text conversion, so its lines
/// are the file's own and a patch made from them applies.
pub fn get_working_directory_diff(
    runtime: &GitRuntime,
    path: &Path,
    file: &WorkingDirectoryFile,
    base: &ExecOptions,
) -> Result<FileDiff, GitError> {
    Ok(parse_unified_diff(&working_diff_output(runtime, path, file, base, &[])?.stdout_text()))
}

/// Git's output for that diff, with `extra` options.
pub(crate) fn working_diff_output(
    runtime: &GitRuntime,
    path: &Path,
    file: &WorkingDirectoryFile,
    base: &ExecOptions,
    extra: &[&str],
) -> Result<GitOutput, GitError> {
    let mut args: Vec<String> = ["diff", "--no-ext-diff", "--no-textconv", "--no-color"].map(String::from).to_vec();
    args.extend(extra.iter().map(|a| a.to_string()));
    let mut options = base.clone();
    match file.status.kind() {
        // A submodule's commits are in the plain diff against HEAD.
        AppFileStatusKind::New | AppFileStatusKind::Untracked if is_submodule(file) => {
            args.extend(["HEAD".into(), "--".into(), literal_pathspec(&file.path)])
        }
        AppFileStatusKind::New | AppFileStatusKind::Untracked => {
            // `diff --no-index` exits 1 when the files differ. Its paths are
            // plain paths, not pathspecs.
            options.success_exit_codes = vec![0, 1];
            args.extend(["--no-index", "--", "/dev/null", &file.path].map(String::from));
        }
        AppFileStatusKind::Renamed => args.extend(["--".into(), literal_pathspec(&file.path)]),
        _ => args.extend(["HEAD".into(), "--".into(), literal_pathspec(&file.path)]),
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    runtime.git(&args, path, "getWorkingDirectoryDiff", &options)
}

/// The tree of a repository with nothing in it, to diff against before
/// the first commit.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Each changed file's added and deleted lines, by path; a binary file has
/// none. Tracked files from `diff --numstat` against HEAD (the empty tree
/// before the first commit), untracked ones counted from the file.
pub fn get_line_counts(
    runtime: &GitRuntime,
    path: &Path,
    files: &[WorkingDirectoryFile],
    has_head: bool,
    base: &ExecOptions,
) -> Result<std::collections::HashMap<String, (u32, u32)>, GitError> {
    let mut counts = std::collections::HashMap::new();
    let against = if has_head { "HEAD" } else { EMPTY_TREE };
    let output = runtime.git(&["diff", "--numstat", "-z", "--no-ext-diff", "--no-textconv", "-M", against], path, "getLineCounts", base)?;
    let text = output.stdout_text();
    let mut records = text.split('\0').filter(|r| !r.is_empty());
    while let Some(record) = records.next() {
        let mut fields = record.splitn(3, '\t');
        let (added, deleted, name) = (fields.next(), fields.next(), fields.next().unwrap_or(""));
        // A rename's record ends in a tab; its old and new paths follow.
        let name = if name.is_empty() {
            records.next();
            records.next().unwrap_or("")
        } else {
            name
        };
        if let (Some(Ok(a)), Some(Ok(d))) = (added.map(str::parse), deleted.map(str::parse)) {
            counts.insert(name.to_string(), (a, d));
        }
    }
    for file in files.iter().filter(|f| f.status.kind() == AppFileStatusKind::Untracked) {
        if let Ok(bytes) = std::fs::read(path.join(&file.path)) {
            if !bytes.contains(&0) {
                let lines = bytes.iter().filter(|b| **b == b'\n').count() + usize::from(bytes.last().is_some_and(|b| *b != b'\n'));
                counts.insert(file.path.clone(), (lines as u32, 0));
            }
        }
    }
    Ok(counts)
}

// MARK: - Selection

/// Which of a file's changed lines go into the commit: every line, by
/// default, or none, except those toggled away from that default. Lines are
/// indexes into the file's diff (`FileDiff::lines`, hunk lines counted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineSelection {
    default: bool,
    toggled: BTreeSet<usize>,
}

/// How much of a file a selection takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionKind {
    All,
    Partial,
    None,
}

impl LineSelection {
    pub fn all() -> Self {
        Self { default: true, toggled: BTreeSet::new() }
    }

    pub fn none() -> Self {
        Self { default: false, toggled: BTreeSet::new() }
    }

    pub fn is_selected(&self, line: usize) -> bool {
        self.default != self.toggled.contains(&line)
    }

    /// Selects or deselects one line.
    pub fn set(&mut self, line: usize, selected: bool) {
        if selected == self.default {
            self.toggled.remove(&line);
        } else {
            self.toggled.insert(line);
        }
    }

    /// Whether the selection takes all, some, or none of `diff`'s changed
    /// lines.
    pub fn kind(&self, diff: &FileDiff) -> SelectionKind {
        let mut any = false;
        let mut all = true;
        for (index, line) in diff.lines.iter().enumerate() {
            if line.is_change() {
                let selected = self.is_selected(index);
                any |= selected;
                all &= selected;
            }
        }
        match (any, all) {
            (true, true) => SelectionKind::All,
            (false, _) => SelectionKind::None,
            _ => SelectionKind::Partial,
        }
    }
}

// MARK: - Patches

/// A patch of the selected lines of `file`'s diff, to apply to the index:
/// an unselected addition is dropped, an unselected deletion kept as
/// context (in a new file, unselected lines are dropped). None when no
/// changed line is selected. Fails when a line isn't UTF-8 text, which
/// wouldn't write back byte for byte.
pub fn format_patch(file: &WorkingDirectoryFile, diff: &FileDiff, selection: &LineSelection) -> Result<Option<String>, GitError> {
    if !is_byte_exact(diff) {
        return Err(GitError::Parse(format!(
            "Some lines of {} can't be committed on their own because the file isn't UTF-8 text. Include or discard the whole file instead.",
            file.path
        )));
    }
    let is_new = matches!(file.status.kind(), AppFileStatusKind::New | AppFileStatusKind::Untracked);
    let mut patch = String::new();
    // The lines the hunks written so far add less those they remove.
    let mut line_delta: i64 = 0;
    for (start, hunk) in hunks(diff) {
        let Some(header) = diff.lines.get(start).filter(|l| l.kind == DiffLineKind::Hunk) else {
            continue;
        };
        let old_start = hunk_old_start(&header.text);
        let mut lines: Vec<(&DiffLine, char)> = Vec::new();
        let (mut old_count, mut new_count) = (0i64, 0i64);
        let mut any_change = false;
        for (offset, line) in hunk.iter().enumerate() {
            let index = start + 1 + offset;
            match line.kind {
                DiffLineKind::Hunk => continue,
                DiffLineKind::Context => {
                    lines.push((line, ' '));
                    old_count += 1;
                    new_count += 1;
                }
                _ if selection.is_selected(index) => {
                    if line.kind == DiffLineKind::Add {
                        lines.push((line, '+'));
                        new_count += 1;
                    } else {
                        lines.push((line, '-'));
                        old_count += 1;
                    }
                    any_change = true;
                }
                // An unselected line of a new file never existed.
                _ if is_new => {}
                // An unselected addition isn't in this patch.
                DiffLineKind::Add => {}
                // An unselected deletion stays: it's context.
                _ => {
                    lines.push((line, ' '));
                    old_count += 1;
                    new_count += 1;
                }
            }
        }
        if !any_change {
            continue;
        }
        let new_start = patched_start_line(old_start, old_count, new_count, line_delta);
        patch += &format_hunk_header(old_start, old_count, new_start, new_count);
        patch += &format_hunk_lines(&lines);
        line_delta += new_count - old_count;
    }
    if patch.is_empty() {
        return Ok(None);
    }
    let header = if is_new {
        format_patch_header(None, Some(&file.path))
    } else {
        format_patch_header(Some(&file.path), Some(&file.path))
    };
    Ok(Some(header + &patch))
}

/// Each hunk's header index and the lines after it up to the next header.
pub(crate) fn hunks(diff: &FileDiff) -> Vec<(usize, &[DiffLine])> {
    let starts: Vec<usize> = diff.lines.iter().enumerate().filter(|(_, l)| l.kind == DiffLineKind::Hunk).map(|(i, _)| i).collect();
    starts
        .iter()
        .enumerate()
        .map(|(n, &start)| {
            let end = starts.get(n + 1).copied().unwrap_or(diff.lines.len());
            (start, &diff.lines[start + 1..end])
        })
        .collect()
}

/// The old side's first line in a `@@ -a[,b] +c[,d] @@` header.
pub(crate) fn hunk_old_start(header: &str) -> i64 {
    header
        .strip_prefix("@@ -")
        .and_then(|rest| rest.split([',', ' ']).next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// Whether every line decoded as UTF-8: a replacement character means one
/// didn't, and its bytes are gone.
pub fn is_byte_exact(diff: &FileDiff) -> bool {
    !diff.lines.iter().any(|l| l.text.contains('\u{FFFD}'))
}

pub(crate) fn format_patch_header(from: Option<&str>, to: Option<&str>) -> String {
    let from = from.map_or("/dev/null".to_string(), |p| quote_patch_path(&format!("a/{p}")));
    let to = to.map_or("/dev/null".to_string(), |p| quote_patch_path(&format!("b/{p}")));
    format!("--- {from}\n+++ {to}\n")
}

/// A path as git quotes it in a patch header: in double quotes, with
/// escapes, when it has a control character, a quote, or a backslash.
pub fn quote_patch_path(path: &str) -> String {
    let needs_quoting = path.bytes().any(|b| b < 0x20 || b == 0x7F || b == b'"' || b == b'\\');
    if !needs_quoting {
        return path.to_string();
    }
    let mut quoted = String::from("\"");
    for c in path.chars() {
        match c {
            '"' => quoted += "\\\"",
            '\\' => quoted += "\\\\",
            '\u{07}' => quoted += "\\a",
            '\u{08}' => quoted += "\\b",
            '\t' => quoted += "\\t",
            '\n' => quoted += "\\n",
            '\u{0B}' => quoted += "\\v",
            '\u{0C}' => quoted += "\\f",
            '\r' => quoted += "\\r",
            c if (c as u32) < 0x20 || c as u32 == 0x7F => quoted += &format!("\\{:03o}", c as u32),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

pub(crate) fn format_hunk_header(old_start: i64, old_count: i64, new_start: i64, new_count: i64) -> String {
    let range = |start: i64, count: i64| if count == 1 { format!("{start}") } else { format!("{start},{count}") };
    format!("@@ -{} +{} @@\n", range(old_start, old_count), range(new_start, new_count))
}

/// Where a hunk starts on the patched side: an empty side starts on the
/// line before.
pub(crate) fn patched_start_line(from_start: i64, from_count: i64, to_count: i64, line_delta: i64) -> i64 {
    let first = (if from_count == 0 { from_start + 1 } else { from_start }) + line_delta;
    if to_count == 0 {
        first - 1
    } else {
        first
    }
}

const NO_NEWLINE_MARKER: &str = "\\ No newline at end of file\n";

/// A hunk's lines. A line without a newline that stops being last on the
/// new side (context followed by a kept addition) is rewritten as removed
/// and added again, so the newline the new side gains shows.
pub(crate) fn format_hunk_lines(lines: &[(&DiffLine, char)]) -> String {
    let last_on_new_side = lines.iter().rposition(|(_, p)| *p != '-');
    let mut out = String::new();
    for (index, (line, prefix)) in lines.iter().enumerate() {
        let new_side_follows = last_on_new_side.is_some_and(|last| index < last);
        let push = |out: &mut String, prefix: char| {
            out.push(prefix);
            out.push_str(&line.text);
            out.push('\n');
        };
        match prefix {
            '-' => {
                push(&mut out, '-');
                if line.no_trailing_newline {
                    out += NO_NEWLINE_MARKER;
                }
            }
            '+' => {
                push(&mut out, '+');
                if line.no_trailing_newline && !new_side_follows {
                    out += NO_NEWLINE_MARKER;
                }
            }
            _ if line.no_trailing_newline && new_side_follows => {
                push(&mut out, '-');
                out += NO_NEWLINE_MARKER;
                push(&mut out, '+');
            }
            _ => {
                push(&mut out, ' ');
                if line.no_trailing_newline {
                    out += NO_NEWLINE_MARKER;
                }
            }
        }
    }
    out
}

// MARK: - Staging and committing

/// A file going into a commit: all of it, or the selected lines of the
/// diff they were chosen in.
#[derive(Clone, Debug)]
pub struct FileToCommit {
    pub file: WorkingDirectoryFile,
    pub lines: Option<(FileDiff, LineSelection)>,
}

/// Commits `files` with `message`, as they are in the working copy or as
/// far as their selected lines go, and returns the new commit's SHA. The
/// index is cleared first, so the commit holds exactly what's chosen. A
/// file whose diff changed since its lines were chosen isn't committed:
/// nothing is, and the error says so.
pub fn create_commit(
    runtime: &GitRuntime,
    path: &Path,
    message: &str,
    files: &[FileToCommit],
    base: &ExecOptions,
) -> Result<String, GitError> {
    commit_files(runtime, path, message, files, &CommitOptions::default(), base)
}

/// How a commit is made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitOptions {
    /// Replaces this commit, HEAD's, with one holding its changes and the
    /// files'. Nothing is committed when HEAD is at another by then.
    pub amend: Option<String>,
    /// Leaves out the pre-commit and commit-msg hooks.
    pub skip_hooks: bool,
    /// Adds a Signed-off-by trailer.
    pub sign_off: bool,
    /// Allows a commit with no changes.
    pub allow_empty: bool,
    /// Trailers the message ends in, as token and value.
    pub trailers: Vec<(String, String)>,
}

/// `message` with `trailers` at its end, as git writes them (mergeTrailers).
pub(crate) fn with_trailers(runtime: &GitRuntime, path: &Path, message: &str, trailers: &[(String, String)], base: &ExecOptions) -> Result<String, GitError> {
    if trailers.is_empty() {
        return Ok(message.to_string());
    }
    let trailers: Vec<String> = trailers.iter().map(|(token, value)| format!("{token}={value}")).collect();
    let mut args = vec!["interpret-trailers", "--no-divider"];
    for trailer in &trailers {
        args.extend(["--trailer", trailer]);
    }
    let mut options = base.clone();
    options.stdin = Some(format!("{}\n", message.trim_end()).into_bytes());
    Ok(runtime.git(&args, path, "mergeTrailers", &options)?.stdout_text())
}

/// A commit message without the co-authors its trailers name, and those
/// co-authors' names and emails. Only the last paragraph holds trailers.
pub fn split_co_authors(message: &str) -> (String, Vec<(String, String)>) {
    let message = message.trim_end().replace("\r\n", "\n");
    let Some(at) = message.rfind("\n\n") else { return (message, Vec::new()) };
    let (rest, trailers) = message.split_at(at);
    let mut found = Vec::new();
    let kept: Vec<&str> = trailers
        .trim_start_matches('\n')
        .lines()
        .filter(|line| {
            let author = line.split_once(':').filter(|(token, _)| token.eq_ignore_ascii_case("co-authored-by")).and_then(|(_, value)| parse_author(value));
            let is_author = author.is_some();
            found.extend(author);
            !is_author
        })
        .collect();
    if found.is_empty() {
        return (message, found);
    }
    let kept = kept.join("\n");
    (if kept.trim().is_empty() { rest.trim_end().to_string() } else { format!("{rest}\n\n{kept}") }, found)
}

/// "Name <email>" as its two parts.
pub fn parse_author(text: &str) -> Option<(String, String)> {
    let (name, rest) = text.trim().split_once('<')?;
    let (email, _) = rest.split_once('>')?;
    let has_space = name.ends_with(char::is_whitespace);
    (has_space && !name.trim().is_empty()).then(|| (name.trim().to_string(), email.trim().to_string()))
}

/// The files of `paths` over 100 MB that Git LFS doesn't track, which
/// GitHub won't take.
pub fn oversized_files(runtime: &GitRuntime, path: &Path, paths: &[String], limit: u64, base: &ExecOptions) -> Vec<String> {
    let large: Vec<String> = paths.iter().filter(|p| std::fs::metadata(path.join(p)).is_ok_and(|m| m.is_file() && m.len() > limit)).cloned().collect();
    if large.is_empty() {
        return large;
    }
    let mut options = base.clone();
    options.stdin = Some(large.iter().flat_map(|p| p.bytes().chain([0])).collect());
    let Ok(output) = runtime.git(&["check-attr", "--stdin", "-z", "filter"], path, "filesNotTrackedByLFS", &options) else { return large };
    // Triples of path, attribute, and value.
    let text = output.stdout_text();
    let fields: Vec<&str> = text.split('\0').collect();
    let tracked: Vec<&str> = fields.chunks_exact(3).filter(|f| f[2] == "lfs").map(|f| f[0]).collect();
    large.into_iter().filter(|p| !tracked.contains(&p.as_str())).collect()
}

/// Like `create_commit`, made the way `how` says.
pub fn commit_files(
    runtime: &GitRuntime,
    path: &Path,
    message: &str,
    files: &[FileToCommit],
    how: &CommitOptions,
    base: &ExecOptions,
) -> Result<String, GitError> {
    if let Some(amended) = &how.amend {
        let head = runtime.git(&["rev-parse", "HEAD"], path, "getHead", base)?;
        if head.stdout_text().trim() != amended {
            return Err(GitError::Parse("The commit being amended isn't the latest one anymore, so nothing was committed.".into()));
        }
    }
    // Check every partial file before touching the index.
    for f in files {
        if let Some((diff, _)) = &f.lines {
            let now = get_working_directory_diff(runtime, path, &f.file, base)?;
            // Only the lines: what was shown also has notes on them, such as
            // the line endings git will convert.
            if now.lines != diff.lines {
                return Err(GitError::Parse(format!(
                    "{} changed since its lines were chosen. Look over its lines and commit again.",
                    f.file.path
                )));
            }
        }
    }
    let message = with_trailers(runtime, path, message, &how.trailers, base)?;
    unstage_all(runtime, path, base)?;
    stage_files(runtime, path, files, base)?;
    let mut options = base.clone();
    options.stdin = Some(message.into_bytes());
    let mut args = vec!["commit", "-F", "-"];
    if how.amend.is_some() {
        args.push("--amend");
    }
    if how.skip_hooks {
        args.push("--no-verify");
    }
    if how.sign_off {
        args.push("--signoff");
    }
    // An amend with no file chosen rewords the commit.
    if how.allow_empty || how.amend.is_some() {
        args.push("--allow-empty");
    }
    runtime.git(&args, path, "createCommit", &options)?;
    let head = runtime.git(&["rev-parse", "HEAD"], path, "createCommit", base)?;
    Ok(head.stdout_text().trim().to_string())
}

/// The most text `files_diff_text` gives.
const MAX_DIFF_TEXT: usize = 10 * 1024 * 1024;

/// Files left out of `files_diff_text` when others changed too: they say
/// little, at length.
const LOCK_FILES: [&str; 20] = [
    "package-lock.json", "npm-shrinkwrap.json", "yarn.lock", "pnpm-lock.yaml", "bun.lock", "bun.lockb", "cargo.lock", "poetry.lock", "pipfile.lock",
    "uv.lock", "gemfile.lock", "composer.lock", "go.sum", "podfile.lock", "package.resolved", "flake.lock", "mix.lock", "pubspec.lock",
    "gradle.lockfile", "packages.lock.json",
];

/// The diff of the commit `files` would make, or the commit `amending`
/// would become with them. They're staged in a copy of the index, so the
/// repository's own is only read (getFilesDiffText).
pub fn files_diff_text(runtime: &GitRuntime, path: &Path, files: &[FileToCommit], amending: Option<&str>, base: &ExecOptions) -> Result<String, GitError> {
    const NAME: &str = "getFilesDiffText";
    let failed = |e: std::io::Error| GitError::Parse(format!("Couldn't copy the index. {e}"));
    let index = runtime.git(&["rev-parse", "--git-path", "index"], path, NAME, base)?.stdout_text();
    let index = path.join(index.trim_end_matches(['\r', '\n']));
    let folder = tempfile::tempdir().map_err(failed)?;
    let copy = folder.path().join("index");
    match std::fs::copy(&index, &copy) {
        Ok(_) => {}
        // Nothing was ever staged.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(failed(error)),
    }
    let mut options = base.clone();
    options.env.insert("GIT_INDEX_FILE".into(), Some(copy.to_string_lossy().into_owned()));
    unstage_all(runtime, path, &options)?;
    stage_files(runtime, path, files, &options)?;

    let against = match amending {
        Some(sha) => {
            let parent = format!("{sha}^");
            let mut quiet = base.clone();
            quiet.success_exit_codes = vec![0, 1];
            let has_parent = runtime.git(&["rev-parse", "--verify", "--quiet", &parent], path, NAME, &quiet)?.exit_code == 0;
            if has_parent {
                Some(parent)
            } else {
                let mut empty = base.clone();
                empty.stdin = Some(Vec::new());
                Some(runtime.git(&["hash-object", "-t", "tree", "--stdin"], path, NAME, &empty)?.stdout_text().trim().to_string())
            }
        }
        None => None,
    };
    let diff = |specs: &[String]| {
        let mut args = vec!["diff", "--no-ext-diff", "--patch-with-raw", "--no-color", "--staged"];
        args.extend(against.as_deref());
        args.push("--");
        args.extend(specs.iter().map(String::as_str));
        let output = runtime.git(&args, path, NAME, &options)?;
        if output.stdout.len() > MAX_DIFF_TEXT {
            return Err(GitError::Parse("Diff is too large to render".into()));
        }
        Ok(output.stdout_text())
    };
    let mut specs = vec![":(top)".to_string()];
    specs.extend(LOCK_FILES.map(|name| format!(":(top,exclude,glob,icase)**/{name}")));
    let rest = diff(&specs)?;
    if rest.is_empty() { diff(&[]) } else { Ok(rest) }
}

/// Empties the index of changes: it matches HEAD again.
pub fn unstage_all(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<(), GitError> {
    runtime.git(&["reset", "--", "."], path, "unstageAll", base).map(|_| ())
}

/// Stages `files`: whole files through `update-index` (a rename's old path
/// removed first, so a new file in its place stays out; deleted files
/// removed by force), then each partial file's patch.
pub fn stage_files(runtime: &GitRuntime, path: &Path, files: &[FileToCommit], base: &ExecOptions) -> Result<(), GitError> {
    let mut normal = Vec::new();
    let mut old_renamed = Vec::new();
    let mut deleted = Vec::new();
    let mut partial = Vec::new();
    for f in files {
        match &f.lines {
            Some((diff, selection)) if selection.kind(diff) != SelectionKind::All => partial.push(f),
            _ => {
                normal.push(f.file.path.as_str());
                if f.file.status.kind() == AppFileStatusKind::Renamed {
                    if let Some(old) = &f.file.old_path {
                        old_renamed.push(old.as_str());
                    }
                } else if f.file.status.kind() == AppFileStatusKind::Deleted {
                    deleted.push(f.file.path.as_str());
                }
            }
        }
    }
    update_index(runtime, path, &old_renamed, true, base)?;
    update_index(runtime, path, &normal, false, base)?;
    update_index(runtime, path, &deleted, true, base)?;
    for f in partial {
        if let Some((diff, selection)) = &f.lines {
            apply_patch_to_index(runtime, path, &f.file, diff, selection, base)?;
        }
    }
    Ok(())
}

/// `update-index --add --remove --replace` on `paths` (read as plain paths
/// from standard input), `--force-remove` too when asked.
fn update_index(runtime: &GitRuntime, path: &Path, paths: &[&str], force_remove: bool, base: &ExecOptions) -> Result<(), GitError> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut args = vec!["update-index", "--add", "--remove"];
    if force_remove {
        args.push("--force-remove");
    }
    args.extend(["--replace", "-z", "--stdin"]);
    let mut options = base.clone();
    options.stdin = Some(paths.join("\0").into_bytes());
    runtime.git(&args, path, "updateIndex", &options).map(|_| ())
}

/// Stages the selected lines of `file`: a rename is recreated in the index
/// first (the old path removed, its blob added under the new name), then
/// the patch is applied to the index.
fn apply_patch_to_index(
    runtime: &GitRuntime,
    path: &Path,
    file: &WorkingDirectoryFile,
    diff: &FileDiff,
    selection: &LineSelection,
    base: &ExecOptions,
) -> Result<(), GitError> {
    if file.status.kind() == AppFileStatusKind::Renamed {
        if let Some(old) = &file.old_path {
            runtime.git(&["add", "--update", "--", &literal_pathspec(old)], path, "applyPatchToIndex", base)?;
            // <mode> SP <type> SP <object> TAB <file>
            let tree = runtime.git(&["ls-tree", "HEAD", "--", &literal_pathspec(old)], path, "applyPatchToIndex", base)?;
            let text = tree.stdout_text();
            let fields: Vec<&str> = text.split('\t').next().unwrap_or("").split(' ').collect();
            let (mode, oid) = (fields.first().copied().unwrap_or(""), fields.get(2).copied().unwrap_or(""));
            let cacheinfo = format!("{mode},{oid},{}", file.path);
            runtime.git(&["update-index", "--add", "--cacheinfo", &cacheinfo], path, "applyPatchToIndex", base)?;
        }
    }
    let Some(patch) = format_patch(file, diff, selection)? else {
        return Ok(());
    };
    let mut options = base.clone();
    options.stdin = Some(patch.into_bytes());
    runtime
        .git(&["apply", "--cached", "--unidiff-zero", "--whitespace=nowarn", "-"], path, "applyPatchToIndex", &options)
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::FileEntry;

    fn file(path: &str, kind: AppFileStatusKind) -> WorkingDirectoryFile {
        let status = if kind == AppFileStatusKind::Untracked {
            FileEntry::Untracked { submodule: None }
        } else {
            FileEntry::Ordinary { kind, index: None, working_tree: None, submodule: None }
        };
        WorkingDirectoryFile { path: path.into(), old_path: None, status }
    }

    fn diff(text: &str) -> FileDiff {
        parse_unified_diff(text)
    }

    const MODIFIED: &str = "@@ -1,4 +1,4 @@\n one\n-two\n-three\n+TWO\n+THREE\n four\n";

    #[test]
    fn an_unselected_addition_drops_and_an_unselected_deletion_stays() {
        let d = diff(MODIFIED);
        let mut selection = LineSelection::all();
        // Leave out "-three" (index 3) and "+THREE" (index 5).
        selection.set(3, false);
        selection.set(5, false);
        assert_eq!(selection.kind(&d), SelectionKind::Partial);
        let patch = format_patch(&file("f.txt", AppFileStatusKind::Modified), &d, &selection).unwrap().unwrap();
        assert_eq!(patch, "--- a/f.txt\n+++ b/f.txt\n@@ -1,4 +1,4 @@\n one\n-two\n three\n+TWO\n four\n");
    }

    #[test]
    fn a_new_files_unselected_lines_never_existed() {
        let d = diff("@@ -0,0 +1,3 @@\n+a\n+b\n+c\n");
        let mut selection = LineSelection::none();
        selection.set(2, true);
        let patch = format_patch(&file("n.txt", AppFileStatusKind::Untracked), &d, &selection).unwrap().unwrap();
        assert_eq!(patch, "--- /dev/null\n+++ b/n.txt\n@@ -0,0 +1 @@\n+b\n");
    }

    #[test]
    fn later_hunks_start_where_earlier_ones_leave_them() {
        let d = diff("@@ -1,2 +1,3 @@\n a\n+x\n b\n@@ -10,2 +11,2 @@\n j\n-k\n+K\n");
        // Only the second hunk: its new side starts where the old does.
        let mut selection = LineSelection::all();
        selection.set(2, false);
        let patch = format_patch(&file("f", AppFileStatusKind::Modified), &d, &selection).unwrap().unwrap();
        assert!(patch.ends_with("@@ -10,2 +10,2 @@\n j\n-k\n+K\n"), "{patch}");
        // Both: the second hunk's new side is one line later.
        let patch = format_patch(&file("f", AppFileStatusKind::Modified), &d, &LineSelection::all()).unwrap().unwrap();
        assert!(patch.contains("@@ -10,2 +11,2 @@"), "{patch}");
    }

    #[test]
    fn nothing_selected_is_no_patch() {
        let d = diff(MODIFIED);
        assert_eq!(LineSelection::none().kind(&d), SelectionKind::None);
        assert_eq!(format_patch(&file("f", AppFileStatusKind::Modified), &d, &LineSelection::none()).unwrap(), None);
    }

    #[test]
    fn a_last_line_without_a_newline_gains_one_when_a_line_follows() {
        // "b" had no newline; "c" is added after it. Taking "c" means "b"
        // gets a newline, so "b" is rewritten.
        let d = diff("@@ -1,2 +1,3 @@\n a\n-b\n\\ No newline at end of file\n+b\n+c\n\\ No newline at end of file\n");
        let mut selection = LineSelection::all();
        // Leave out "-b" and "+b": "b" stays as context, "c" follows it.
        selection.set(2, false);
        selection.set(3, false);
        let patch = format_patch(&file("f", AppFileStatusKind::Modified), &d, &selection).unwrap().unwrap();
        assert!(patch.ends_with(" a\n-b\n\\ No newline at end of file\n+b\n+c\n\\ No newline at end of file\n"), "{patch}");
    }

    #[test]
    fn a_line_that_isnt_utf8_cant_be_committed_alone() {
        let d = diff("@@ -1 +1 @@\n-a\u{FFFD}\n+b\n");
        assert!(format_patch(&file("f", AppFileStatusKind::Modified), &d, &LineSelection::all()).is_err());
    }

    #[test]
    fn paths_with_quotes_and_controls_are_quoted() {
        assert_eq!(quote_patch_path("a/plain é.txt"), "a/plain é.txt");
        assert_eq!(quote_patch_path("a/say \"hi\"\t.txt"), "\"a/say \\\"hi\\\"\\t.txt\"");
        assert_eq!(quote_patch_path("a/\u{01}"), "\"a/\\001\"");
    }
}
