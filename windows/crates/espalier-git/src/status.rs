// Ported from GitKit/Lib/StatusParser.swift and Git/GitStatus.swift (in turn
// from desktop/app/src/lib/status-parser.ts and lib/git/status.ts).
//
// The parser reads the bytes directly: every field before the path is a fixed
// pattern followed by one space, so checking the fields in order accepts and
// rejects exactly the lines desktop's regular expressions do.

use std::path::Path;

use crate::runner::{ExecOptions, GitRuntime};
use crate::GitError;

/// A header line from `git status --branch --porcelain=2`, such as
/// `branch.head main`, without its `# ` prefix.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StatusHeader {
    pub value: String,
}

/// A parsed status entry from git status.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StatusEntry {
    /// The path to the file relative to the repository root.
    pub path: String,
    /// The two character status code.
    pub status_code: String,
    /// The four character submodule status code.
    pub submodule_status_code: String,
    /// The original path of a renamed or copied file.
    pub old_path: Option<String>,
    /// The rename or copy score of a renamed or copied file.
    pub rename_or_copy_score: Option<u32>,
}

/// One item of `git status` output: a header or an entry.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum StatusItem {
    Header(StatusHeader),
    Entry(StatusEntry),
}

/// Parses output from `git status --porcelain=2 -z`.
pub fn parse_porcelain_status(output: &[u8]) -> Result<Vec<StatusItem>, GitError> {
    // Every range between NULs, including empty ones and the trailing one.
    let tokens: Vec<&[u8]> = output.split(|b| *b == 0).collect();
    let mut entries = Vec::new();

    let mut i = 0;
    while i < tokens.len() {
        let field = tokens[i];
        i += 1;

        if field.len() > 2 && field[0] == b'#' && field[1] == b' ' {
            entries.push(StatusItem::Header(StatusHeader { value: text(&field[2..]) }));
            continue;
        }
        let Some(&kind) = field.first() else { continue };

        match kind {
            b'1' => entries.push(StatusItem::Entry(parse_changed_entry(field)?)),
            b'2' => {
                let old_path = tokens.get(i).map(|t| text(t));
                i += 1;
                entries.push(StatusItem::Entry(parse_renamed_or_copied_entry(field, old_path)?));
            }
            b'u' => entries.push(StatusItem::Entry(parse_unmerged_entry(field)?)),
            b'?' => entries.push(StatusItem::Entry(StatusEntry {
                // Git writes `? <path>`.
                path: text(&field[field.len().min(2)..]),
                // ?? rather than ?, as mapStatus expects.
                status_code: "??".into(),
                submodule_status_code: "????".into(),
                old_path: None,
                rename_or_copy_score: None,
            })),
            // Ignored files aren't shown.
            _ => {}
        }
    }
    Ok(entries)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

// 1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>
fn parse_changed_entry(field: &[u8]) -> Result<StatusEntry, GitError> {
    let mut s = Scanner::new(field);
    let parsed = (|| {
        s.expect(b'1')?;
        s.expect(b' ')?;
        let code = s.status_code()?;
        s.expect(b' ')?;
        let sub = s.submodule_status_code()?;
        s.expect(b' ')?;
        for _ in 0..3 {
            s.digits()?;
            s.expect(b' ')?;
        }
        for _ in 0..2 {
            s.hex()?;
            s.expect(b' ')?;
        }
        Some((code, sub))
    })();
    let (code, sub) = parsed.ok_or_else(|| GitError::Parse("Failed to parse status line for changed entry".into()))?;
    Ok(StatusEntry {
        path: text(s.remainder()),
        status_code: text(code),
        submodule_status_code: text(sub),
        old_path: None,
        rename_or_copy_score: None,
    })
}

// 2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path><sep><origPath>
fn parse_renamed_or_copied_entry(field: &[u8], old_path: Option<String>) -> Result<StatusEntry, GitError> {
    let mut s = Scanner::new(field);
    let parsed = (|| {
        s.expect(b'2')?;
        s.expect(b' ')?;
        let code = s.status_code()?;
        s.expect(b' ')?;
        let sub = s.submodule_status_code()?;
        s.expect(b' ')?;
        for _ in 0..3 {
            s.digits()?;
            s.expect(b' ')?;
        }
        for _ in 0..2 {
            s.hex()?;
            s.expect(b' ')?;
        }
        let score = s.score()?;
        s.expect(b' ')?;
        Some((code, sub, score))
    })();
    let (code, sub, score) =
        parsed.ok_or_else(|| GitError::Parse("Failed to parse status line for renamed or copied entry".into()))?;
    let old_path = old_path
        .filter(|p| !p.is_empty())
        .ok_or_else(|| GitError::Parse("Failed to parse renamed or copied entry, could not parse old path".into()))?;
    Ok(StatusEntry {
        path: text(s.remainder()),
        status_code: text(code),
        submodule_status_code: text(sub),
        old_path: Some(old_path),
        rename_or_copy_score: std::str::from_utf8(&score[1..]).ok().and_then(|v| v.parse().ok()),
    })
}

// u <xy> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>
fn parse_unmerged_entry(field: &[u8]) -> Result<StatusEntry, GitError> {
    let mut s = Scanner::new(field);
    let parsed = (|| {
        s.expect(b'u')?;
        s.expect(b' ')?;
        let code = s.fixed(2, b"DAU")?;
        s.expect(b' ')?;
        let sub = s.submodule_status_code()?;
        s.expect(b' ')?;
        for _ in 0..4 {
            s.digits()?;
            s.expect(b' ')?;
        }
        for _ in 0..3 {
            s.hex()?;
            s.expect(b' ')?;
        }
        Some((code, sub))
    })();
    let (code, sub) = parsed.ok_or_else(|| GitError::Parse("Failed to parse status line for unmerged entry".into()))?;
    Ok(StatusEntry {
        path: text(s.remainder()),
        status_code: text(code),
        submodule_status_code: text(sub),
        old_path: None,
        rename_or_copy_score: None,
    })
}

/// Matches a status entry's fixed-format fields in order.
struct Scanner<'a> {
    field: &'a [u8],
    position: usize,
}

impl<'a> Scanner<'a> {
    fn new(field: &'a [u8]) -> Self {
        Self { field, position: 0 }
    }

    fn byte(&self, index: usize) -> Option<u8> {
        self.field.get(index).copied()
    }

    fn remainder(&self) -> &'a [u8] {
        &self.field[self.position.min(self.field.len())..]
    }

    fn expect(&mut self, byte: u8) -> Option<()> {
        (self.byte(self.position)? == byte).then(|| self.position += 1)
    }

    /// `[MADRCUTX?!.]{2}`
    fn status_code(&mut self) -> Option<&'a [u8]> {
        self.fixed(2, b"MADRCUTX?!.")
    }

    /// `N\.\.\.|S[C.][M.][U.]`
    fn submodule_status_code(&mut self) -> Option<&'a [u8]> {
        let start = self.position;
        let b = |i| self.byte(start + i);
        let matches = match b(0)? {
            b'N' => b(1) == Some(b'.') && b(2) == Some(b'.') && b(3) == Some(b'.'),
            b'S' => {
                matches!(b(1), Some(b'C' | b'.')) && matches!(b(2), Some(b'M' | b'.')) && matches!(b(3), Some(b'U' | b'.'))
            }
            _ => false,
        };
        if !matches {
            return None;
        }
        self.position += 4;
        Some(&self.field[start..self.position])
    }

    /// `\d+`
    fn digits(&mut self) -> Option<&'a [u8]> {
        self.run(|b| b.is_ascii_digit())
    }

    /// `[a-f0-9]+`
    fn hex(&mut self) -> Option<&'a [u8]> {
        self.run(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }

    /// `[RC]\d+`
    fn score(&mut self) -> Option<&'a [u8]> {
        let start = self.position;
        if !matches!(self.byte(start)?, b'R' | b'C') {
            return None;
        }
        self.position += 1;
        if self.digits().is_none() {
            self.position = start;
            return None;
        }
        Some(&self.field[start..self.position])
    }

    fn fixed(&mut self, count: usize, allowed: &[u8]) -> Option<&'a [u8]> {
        let start = self.position;
        for offset in 0..count {
            if !allowed.contains(&self.byte(start + offset)?) {
                return None;
            }
        }
        self.position += count;
        Some(&self.field[start..self.position])
    }

    fn run(&mut self, allowed: impl Fn(u8) -> bool) -> Option<&'a [u8]> {
        let start = self.position;
        let mut index = start;
        while self.byte(index).is_some_and(&allowed) {
            index += 1;
        }
        if index == start {
            return None;
        }
        self.position = index;
        Some(&self.field[start..index])
    }
}

// MARK: - Mapping status codes

/// A file's change in the index or the working tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GitStatusEntry {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    Unchanged,
    Untracked,
    Ignored,
    UpdatedButUnmerged,
}

/// How a conflicted file's sides differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnmergedEntrySummary {
    AddedByUs,
    DeletedByUs,
    AddedByThem,
    DeletedByThem,
    BothDeleted,
    BothAdded,
    BothModified,
}

/// The change a file shows as: its status tile's letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppFileStatusKind {
    New,
    Modified,
    Deleted,
    Copied,
    Renamed,
    Conflicted,
    Untracked,
}

/// What changed in a submodule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SubmoduleStatus {
    pub commit_changed: bool,
    pub modified_changes: bool,
    pub untracked_changes: bool,
}

impl WorkingDirectoryFile {
    /// What changed in the submodule this is; None for a file.
    pub fn submodule(&self) -> Option<SubmoduleStatus> {
        match &self.status {
            FileEntry::Ordinary { submodule, .. }
            | FileEntry::Renamed { submodule, .. }
            | FileEntry::Copied { submodule, .. }
            | FileEntry::Conflicted { submodule, .. }
            | FileEntry::Untracked { submodule } => *submodule,
        }
    }
}

/// A status code mapped to what it means.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileEntry {
    Ordinary {
        kind: AppFileStatusKind,
        index: Option<GitStatusEntry>,
        working_tree: Option<GitStatusEntry>,
        submodule: Option<SubmoduleStatus>,
    },
    Renamed {
        index: GitStatusEntry,
        working_tree: GitStatusEntry,
        submodule: Option<SubmoduleStatus>,
        score: Option<u32>,
    },
    Copied {
        index: GitStatusEntry,
        working_tree: GitStatusEntry,
        submodule: Option<SubmoduleStatus>,
    },
    Conflicted {
        action: UnmergedEntrySummary,
        submodule: Option<SubmoduleStatus>,
    },
    Untracked {
        submodule: Option<SubmoduleStatus>,
    },
}

impl FileEntry {
    /// The kind the file's status tile shows.
    pub fn kind(&self) -> AppFileStatusKind {
        match self {
            FileEntry::Ordinary { kind, .. } => *kind,
            FileEntry::Renamed { .. } => AppFileStatusKind::Renamed,
            FileEntry::Copied { .. } => AppFileStatusKind::Copied,
            FileEntry::Conflicted { .. } => AppFileStatusKind::Conflicted,
            FileEntry::Untracked { .. } => AppFileStatusKind::Untracked,
        }
    }
}

fn map_submodule_status(code: &str) -> Option<SubmoduleStatus> {
    let bytes = code.as_bytes();
    if bytes.first() != Some(&b'S') {
        return None;
    }
    Some(SubmoduleStatus {
        commit_changed: bytes.get(1) == Some(&b'C'),
        modified_changes: bytes.get(2) == Some(&b'M'),
        untracked_changes: bytes.get(3) == Some(&b'U'),
    })
}

/// Maps git's raw status codes to what they mean.
pub fn map_status(status_code: &str, submodule_status_code: &str, score: Option<u32>) -> FileEntry {
    use AppFileStatusKind as K;
    use GitStatusEntry as G;
    let submodule = map_submodule_status(submodule_status_code);
    let ordinary = |kind, index, working_tree| FileEntry::Ordinary { kind, index, working_tree, submodule };
    let conflicted = |action| FileEntry::Conflicted { action, submodule };
    match status_code {
        "??" => FileEntry::Untracked { submodule },
        ".M" => ordinary(K::Modified, Some(G::Unchanged), Some(G::Modified)),
        "M." => ordinary(K::Modified, Some(G::Modified), Some(G::Unchanged)),
        ".A" => ordinary(K::New, Some(G::Unchanged), Some(G::Added)),
        "A." => ordinary(K::New, Some(G::Added), Some(G::Unchanged)),
        ".D" => ordinary(K::Deleted, Some(G::Unchanged), Some(G::Deleted)),
        "D." => ordinary(K::Deleted, Some(G::Deleted), Some(G::Unchanged)),
        "R." => FileEntry::Renamed { index: G::Renamed, working_tree: G::Unchanged, submodule, score },
        ".R" => FileEntry::Renamed { index: G::Unchanged, working_tree: G::Renamed, submodule, score },
        "C." => FileEntry::Copied { index: G::Copied, working_tree: G::Unchanged, submodule },
        ".C" => FileEntry::Copied { index: G::Unchanged, working_tree: G::Copied, submodule },
        "AD" => ordinary(K::New, Some(G::Added), Some(G::Deleted)),
        // A change or a type change staged, then the file deleted.
        "MD" => ordinary(K::Deleted, Some(G::Modified), Some(G::Deleted)),
        "TD" => ordinary(K::Deleted, None, Some(G::Deleted)),
        "AM" => ordinary(K::New, Some(G::Added), Some(G::Modified)),
        // A new file staged, then its type changed in the working tree.
        "AT" => ordinary(K::New, Some(G::Added), None),
        "RM" => FileEntry::Renamed { index: G::Renamed, working_tree: G::Modified, submodule, score },
        "RD" => FileEntry::Renamed { index: G::Renamed, working_tree: G::Deleted, submodule, score },
        "DD" => conflicted(UnmergedEntrySummary::BothDeleted),
        "AU" => conflicted(UnmergedEntrySummary::AddedByUs),
        "UD" => conflicted(UnmergedEntrySummary::DeletedByThem),
        "UA" => conflicted(UnmergedEntrySummary::AddedByThem),
        "DU" => conflicted(UnmergedEntrySummary::DeletedByUs),
        "AA" => conflicted(UnmergedEntrySummary::BothAdded),
        "UU" => conflicted(UnmergedEntrySummary::BothModified),
        // As a fallback, the file is modified in some way.
        _ => ordinary(K::Modified, None, None),
    }
}

// MARK: - getStatus

/// A file in the working directory and what changed in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkingDirectoryFile {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileEntry,
}

/// The branch and files `git status` reports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusResult {
    /// The current branch's name, or None when HEAD is detached.
    pub current_branch: Option<String>,
    /// The upstream's name, such as `origin/main`.
    pub current_upstream_branch: Option<String>,
    /// HEAD's commit, or None on an unborn branch.
    pub current_tip: Option<String>,
    /// Commits ahead of and behind the upstream.
    pub ahead_behind: Option<(u32, u32)>,
    pub files: Vec<WorkingDirectoryFile>,
}

/// Reads the status of the repository at `path`. Returns None when git
/// exits with 128 (most likely no repository at the path).
pub fn get_status(runtime: &GitRuntime, path: &Path, include_untracked: bool) -> Result<Option<StatusResult>, GitError> {
    let mut args = vec!["--no-optional-locks", "status"];
    if include_untracked {
        args.push("--untracked-files=all");
    }
    args.extend(["--branch", "--porcelain=2", "-z"]);
    let output = runtime.git(
        &args,
        path,
        "getStatus",
        &ExecOptions { success_exit_codes: vec![0, 128], ..Default::default() },
    )?;
    if output.exit_code == 128 {
        return Ok(None);
    }
    Ok(Some(build_status_result(parse_porcelain_status(&output.stdout)?)))
}

/// Builds the status from parsed items: the `branch.*` headers and the
/// entries, in the order git lists them.
pub fn build_status_result(items: Vec<StatusItem>) -> StatusResult {
    let mut result = StatusResult::default();
    for item in items {
        match item {
            StatusItem::Header(StatusHeader { value }) => parse_status_header(&mut result, &value),
            StatusItem::Entry(entry) => {
                let status = map_status(&entry.status_code, &entry.submodule_status_code, entry.rename_or_copy_score);
                match status {
                    // Added in the index, then deleted from the working tree:
                    // it won't be part of the commit, so it isn't listed.
                    FileEntry::Ordinary { index: Some(GitStatusEntry::Added), working_tree: Some(GitStatusEntry::Deleted), .. } => {
                        continue;
                    }
                    // A staged delete with an untracked file at the same path
                    // lists once: the untracked file, at the end.
                    FileEntry::Untracked { .. } => result.files.retain(|f| f.path != entry.path),
                    _ => {}
                }
                let file = WorkingDirectoryFile { path: entry.path, old_path: entry.old_path, status };
                // A path set again keeps its place.
                if let Some(existing) = result.files.iter_mut().find(|f| f.path == file.path) {
                    *existing = file;
                } else {
                    result.files.push(file);
                }
            }
        }
    }
    result
}

/// Reads one `branch.*` header, as desktop's regular expressions do:
/// `branch.oid` takes only a hex SHA (not `(initial)`), and the ahead and
/// behind counts need both numbers.
fn parse_status_header(result: &mut StatusResult, value: &str) {
    if let Some(sha) = value.strip_prefix("branch.oid ") {
        if !sha.is_empty() && sha.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            result.current_tip = Some(sha.into());
        }
    } else if let Some(rest) = header_value(value, "head") {
        // The value runs to the end of the line.
        let branch = rest.split('\n').next().unwrap_or_default();
        if branch != "(detached)" {
            result.current_branch = Some(branch.into());
        }
    } else if let Some(rest) = header_value(value, "upstream") {
        result.current_upstream_branch = Some(rest.split('\n').next().unwrap_or_default().into());
    } else if let Some(rest) = header_value(value, "ab") {
        let parsed = rest.strip_prefix('+').and_then(|r| r.split_once(" -")).and_then(|(a, b)| {
            let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            (digits(a) && digits(b)).then(|| (a.parse().ok(), b.parse().ok()))
        });
        if let Some((Some(ahead), Some(behind))) = parsed {
            result.ahead_behind = Some((ahead, behind));
        }
    }
}

/// The text after `branch<any character><name> `: desktop's expressions
/// leave the dot unescaped, so any one character (not a line break) matches.
fn header_value<'a>(value: &'a str, name: &str) -> Option<&'a str> {
    let rest = value.strip_prefix("branch")?;
    let mut chars = rest.chars();
    let dot = chars.next()?;
    if matches!(dot, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
        return None;
    }
    chars.as_str().strip_prefix(name)?.strip_prefix(' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(output: &[u8]) -> Vec<StatusEntry> {
        parse_porcelain_status(output)
            .unwrap()
            .into_iter()
            .filter_map(|i| match i {
                StatusItem::Entry(e) => Some(e),
                _ => None,
            })
            .collect()
    }

    // From desktop's status-parser-test.ts.
    #[test]
    fn parses_changed_entries() {
        let out = b"1 .M N... 100644 100644 100644 e69de29bb2d1d6434b8b29ae775ad8c2e48c5391 e69de29bb2d1d6434b8b29ae775ad8c2e48c5391 modified\0? untracked\0";
        let e = entries(out);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].path, "modified");
        assert_eq!(e[0].status_code, ".M");
        assert_eq!(e[1].path, "untracked");
        assert_eq!(e[1].status_code, "??");
    }

    #[test]
    fn parses_renamed_entries_with_old_path() {
        let out = b"2 R. N... 100644 100644 100644 2de0487c2b0bc7fa2d0f3fc3c4d3d6d0dc5e2e7e 2de0487c2b0bc7fa2d0f3fc3c4d3d6d0dc5e2e7e R100 new name.txt\0old name.txt\0";
        let e = entries(out);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].path, "new name.txt");
        assert_eq!(e[0].old_path.as_deref(), Some("old name.txt"));
        assert_eq!(e[0].rename_or_copy_score, Some(100));
    }

    #[test]
    fn rejects_a_renamed_entry_without_its_old_path() {
        let out = b"2 R. N... 100644 100644 100644 2de0487c 2de0487c R100 new";
        assert!(parse_porcelain_status(out).is_err());
    }

    #[test]
    fn parses_unmerged_entries() {
        let out = b"u UU N... 100644 100644 100644 100644 aaaa bbbb cccc conflict.txt\0";
        let e = entries(out);
        assert_eq!(e[0].status_code, "UU");
        assert!(matches!(
            map_status(&e[0].status_code, &e[0].submodule_status_code, None),
            FileEntry::Conflicted { action: UnmergedEntrySummary::BothModified, .. }
        ));
    }

    #[test]
    fn keeps_spaces_and_non_ascii_in_paths() {
        let out = "1 A. N... 000000 100644 100644 0000000000000000000000000000000000000000 e69de29bb2d1d6434b8b29ae775ad8c2e48c5391  café  .txt\0".as_bytes();
        assert_eq!(entries(out)[0].path, " café  .txt");
    }

    #[test]
    fn rejects_malformed_changed_entries() {
        assert!(parse_porcelain_status(b"1 .M N.. 100644 100644 100644 aa bb f\0").is_err());
        assert!(parse_porcelain_status(b"1 .Z N... 100644 100644 100644 aa bb f\0").is_err());
    }

    #[test]
    fn reads_branch_headers() {
        let out = b"# branch.oid 1234abcd\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -3\0";
        let result = build_status_result(parse_porcelain_status(out).unwrap());
        assert_eq!(result.current_branch.as_deref(), Some("main"));
        assert_eq!(result.current_upstream_branch.as_deref(), Some("origin/main"));
        assert_eq!(result.current_tip.as_deref(), Some("1234abcd"));
        assert_eq!(result.ahead_behind, Some((2, 3)));
    }

    #[test]
    fn detached_and_unborn_heads_have_no_branch_or_tip() {
        let out = b"# branch.oid (initial)\0# branch.head (detached)\0";
        let result = build_status_result(parse_porcelain_status(out).unwrap());
        assert_eq!(result.current_branch, None);
        assert_eq!(result.current_tip, None);
    }

    #[test]
    fn reads_submodule_status() {
        match map_status(".M", "SC.U", None) {
            FileEntry::Ordinary { submodule: Some(s), .. } => {
                assert!(s.commit_changed && !s.modified_changes && s.untracked_changes)
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
