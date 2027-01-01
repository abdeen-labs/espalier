// What a changed file's diff shows (GitKit's GitDiff.swift, buildDiff):
// its lines, or that it's binary, an image's two versions, a submodule's
// move, or a diff too large to show; and the file's old and new text, for
// coloring the lines.

use std::path::Path;

use crate::changes::{commit_diff_output, range_diff_output, parse_unified_diff, CommittedFile, FileDiff};
use crate::runner::{ExecOptions, GitOutput, GitRuntime};
use crate::status::{AppFileStatusKind, FileEntry, SubmoduleStatus, WorkingDirectoryFile};
use crate::working::working_diff_output;
use crate::GitError;

/// A longer diff isn't shown at all.
const MAX_DIFF_SIZE: usize = 70_000_000;
/// A longer one, or one with a line longer than this, is shown on request.
const MAX_REASONABLE_DIFF_SIZE: usize = MAX_DIFF_SIZE / 16;
const MAX_CHARACTERS_PER_LINE: usize = 5000;
const IMAGE_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "gif", "ico", "webp", "bmp", "avif"];

/// What kind of change a diff shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DiffContent {
    #[default]
    Text,
    /// Lines, too many to show without asking.
    LargeText,
    Binary,
    /// An image's versions; None where there is none.
    Image { previous: Option<Vec<u8>>, current: Option<Vec<u8>> },
    Submodule(SubmoduleDiff),
    /// Too large to show at all.
    Unrenderable,
}

/// A submodule's change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmoduleDiff {
    pub path: String,
    pub url: Option<String>,
    pub modified_changes: bool,
    pub untracked_changes: bool,
    pub old_sha: Option<String>,
    pub new_sha: Option<String>,
}

/// Where a diff is from: a commit, one commit to another, or the working
/// copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffSource {
    Commit { sha: String, file: CommittedFile },
    Range { base: String, head: String, file: CommittedFile },
    Working(WorkingDirectoryFile),
    /// From the commit `base` to the working tree.
    Since { base: String, file: CommittedFile },
    /// Two texts of a conflicted file: as it is on disk, and as a
    /// resolution would leave it.
    Resolution { path: String, old: String, new: String },
}

impl DiffSource {
    pub fn path(&self) -> &str {
        match self {
            DiffSource::Commit { file, .. } | DiffSource::Range { file, .. } | DiffSource::Since { file, .. } => &file.path,
            DiffSource::Working(file) => &file.path,
            DiffSource::Resolution { path, .. } => path,
        }
    }

    pub fn kind(&self) -> AppFileStatusKind {
        match self {
            DiffSource::Commit { file, .. } | DiffSource::Range { file, .. } | DiffSource::Since { file, .. } => file.kind,
            DiffSource::Working(file) => file.status.kind(),
            DiffSource::Resolution { .. } => AppFileStatusKind::Conflicted,
        }
    }

    fn old_path(&self) -> &str {
        match self {
            DiffSource::Commit { file, .. } | DiffSource::Range { file, .. } | DiffSource::Since { file, .. } => file.old_path.as_deref().unwrap_or(&file.path),
            DiffSource::Working(file) => file.old_path.as_deref().unwrap_or(&file.path),
            DiffSource::Resolution { path, .. } => path,
        }
    }

    fn submodule(&self) -> Option<SubmoduleStatus> {
        match self {
            DiffSource::Commit { file, .. } | DiffSource::Range { file, .. } | DiffSource::Since { file, .. } => {
                file.is_submodule.then_some(SubmoduleStatus { commit_changed: true, modified_changes: false, untracked_changes: false })
            }
            DiffSource::Working(file) => match &file.status {
                FileEntry::Ordinary { submodule, .. }
                | FileEntry::Renamed { submodule, .. }
                | FileEntry::Copied { submodule, .. }
                | FileEntry::Conflicted { submodule, .. }
                | FileEntry::Untracked { submodule } => *submodule,
            },
            DiffSource::Resolution { .. } => None,
        }
    }

    /// The old and new versions' bytes; None for one that isn't there.
    fn versions(&self, runtime: &GitRuntime, path: &Path) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        let blob = |rev: &str, file: &str| {
            let spec = format!("{rev}:{file}");
            runtime.git(&["cat-file", "blob", &spec], path, "getBlobContents", &ExecOptions::default()).ok().map(|o| o.stdout)
        };
        let is_new = matches!(self.kind(), AppFileStatusKind::New | AppFileStatusKind::Untracked);
        let is_deleted = self.kind() == AppFileStatusKind::Deleted;
        match self {
            DiffSource::Commit { sha, file } => (
                (!is_new).then(|| blob(&format!("{sha}^"), self.old_path())).flatten(),
                (!is_deleted).then(|| blob(sha, &file.path)).flatten(),
            ),
            DiffSource::Range { base, head, file } => (
                (!is_new).then(|| blob(base, self.old_path())).flatten(),
                (!is_deleted).then(|| blob(head, &file.path)).flatten(),
            ),
            DiffSource::Since { base, file } => (
                (!is_new).then(|| blob(base, self.old_path())).flatten(),
                (!is_deleted).then(|| std::fs::read(path.join(&file.path)).ok()).flatten(),
            ),
            DiffSource::Working(file) => (
                (!is_new).then(|| blob("HEAD", self.old_path())).flatten(),
                (!is_deleted).then(|| std::fs::read(path.join(&file.path)).ok()).flatten(),
            ),
            DiffSource::Resolution { old, new, .. } => (Some(old.clone().into_bytes()), Some(new.clone().into_bytes())),
        }
    }

    /// The old and new versions' text, each up to `limit` bytes; None for a
    /// longer one, or one that isn't there.
    pub fn texts(&self, runtime: &GitRuntime, path: &Path, limit: usize) -> (Option<String>, Option<String>) {
        let text = |bytes: Option<Vec<u8>>| bytes.filter(|b| b.len() <= limit).map(|b| String::from_utf8_lossy(&b).into_owned());
        let (old, new) = self.versions(runtime, path);
        (text(old), text(new))
    }

    /// The file's diff.
    pub fn load(&self, runtime: &GitRuntime, path: &Path, base: &ExecOptions, hides_whitespace: bool) -> Result<FileDiff, GitError> {
        let extra: &[&str] = if hides_whitespace { &["-w"] } else { &[] };
        let output = match self {
            DiffSource::Commit { sha, file } => commit_diff_output(runtime, path, sha, file, extra)?,
            DiffSource::Range { base, head, file } => range_diff_output(runtime, path, (base, head), file, extra)?,
            DiffSource::Since { base: from, file } => crate::all_work::since_diff_output(runtime, path, from, file, base, extra)?,
            DiffSource::Working(file) => working_diff_output(runtime, path, file, base, extra)?,
            DiffSource::Resolution { old, new, .. } => crate::resolutions::text_diff_output(runtime, path, old, new, base, extra)?,
        };
        if let Some(status) = self.submodule() {
            return Ok(FileDiff { content: DiffContent::Submodule(self.submodule_diff(runtime, path, status, &output)), ..Default::default() });
        }
        if output.stdout.len() > MAX_DIFF_SIZE {
            return Ok(FileDiff { content: DiffContent::Unrenderable, ..Default::default() });
        }
        let mut diff = parse_unified_diff(&output.stdout_text());
        if diff.content == DiffContent::Binary {
            let extension = Path::new(self.path()).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
                let (previous, current) =
                    if self.kind() == AppFileStatusKind::Conflicted { (None, None) } else { self.versions(runtime, path) };
                diff.content = DiffContent::Image { previous, current };
            }
            return Ok(diff);
        }
        let is_large = |text: &str| text.len() > MAX_CHARACTERS_PER_LINE && text.encode_utf16().count() > MAX_CHARACTERS_PER_LINE;
        if output.stdout.len() >= MAX_REASONABLE_DIFF_SIZE || diff.lines.iter().any(|l| is_large(&l.text)) {
            diff.content = DiffContent::LargeText;
        }
        diff.line_endings = parse_line_endings_warning(&output.stderr_text());
        Ok(diff)
    }

    fn submodule_diff(&self, runtime: &GitRuntime, path: &Path, status: SubmoduleStatus, output: &GitOutput) -> SubmoduleDiff {
        let key = format!("submodule.{}.url", self.path());
        let url = runtime
            .git(&["config", "--local", "-z", "--get", &key], path, "getConfigValue", &ExecOptions::default())
            .ok()
            .map(|o| o.stdout_text().trim_end_matches('\0').to_string());
        let moved = status.commit_changed || matches!(self.kind(), AppFileStatusKind::New | AppFileStatusKind::Deleted);
        let text = output.stdout_text();
        let sha = |sign: &str| {
            let prefix = format!("{sign}Subproject commit ");
            moved
                .then(|| text.lines().find_map(|l| l.strip_prefix(&prefix)))
                .flatten()
                .map(|s| s.trim_end_matches("-dirty").to_string())
        };
        SubmoduleDiff {
            path: self.path().to_string(),
            url,
            modified_changes: status.modified_changes,
            untracked_changes: status.untracked_changes,
            old_sha: sha("-"),
            new_sha: sha("+"),
        }
    }
}

/// The line endings git says it will convert, from and to:
/// "', LF will be replaced by CRLF the …".
fn parse_line_endings_warning(stderr: &str) -> Option<(String, String)> {
    let is_ending = |s: &str| matches!(s, "CRLF" | "CR" | "LF");
    stderr.lines().find_map(|line| {
        let (before, after) = line.split_once(" will be replaced by ")?;
        let from = before.rsplit_once("', ")?.1;
        let to = after.split(' ').next()?;
        (is_ending(from) && is_ending(to)).then(|| (from.to_string(), to.to_string()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_line_endings_warning() {
        let warning = "warning: in the working copy of 'a', b.txt', LF will be replaced by CRLF the next time Git touches it\n";
        assert_eq!(parse_line_endings_warning(warning), Some(("LF".into(), "CRLF".into())));
        assert_eq!(parse_line_endings_warning("warning: something else\n"), None);
    }
}
