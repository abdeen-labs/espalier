//! What a model is told about conflicts: each file's conflicting sections,
//! and the commits and pull requests behind them (ConflictContext.swift).

use std::fmt::Write;
use std::sync::LazyLock;

use regex::Regex;

/// Larger files aren't read.
pub const MAX_FILE_SIZE: u64 = 10_485_760;
const MAX_LINE_LENGTH: usize = 5_000;
pub(crate) const MAX_CONTENT_SIZE: usize = 262_144;
const MAX_PULL_REQUEST_BODY: usize = 4_000;
const CONTEXT_LINES: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictHunk {
    pub ours: String,
    pub theirs: String,
    pub base: Option<String>,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictSide {
    Ours,
    Theirs,
}

/// What reading a conflicted file gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictContents {
    Text(String),
    /// One side deleted it, so it has no markers.
    DeletedBy(ConflictSide),
    UnresolvablePath,
    OutsideRepository,
    TooLarge,
    Unreadable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictFile {
    pub path: String,
    pub hunks: Vec<ConflictHunk>,
    /// Why it isn't sent to the model.
    pub skipped: Option<String>,
    /// The file as it was read.
    pub text: Option<String>,
    pub deleted_by: Option<ConflictSide>,
}

impl ConflictFile {
    pub fn new(path: &str, contents: ConflictContents) -> Self {
        let mut file = Self { path: path.into(), hunks: Vec::new(), skipped: None, text: None, deleted_by: None };
        let reason = match contents {
            ConflictContents::DeletedBy(side) => {
                file.deleted_by = Some(side);
                return file;
            }
            ConflictContents::Text(text) => {
                let lines = split_lines(&text);
                let blocks = find_blocks(&lines);
                let hunks = hunks(&lines, &blocks);
                if hunks.is_empty() {
                    "No conflict markers found"
                } else if let Some(reason) = too_large(&hunks) {
                    reason
                } else if has_unmatched_markers(&lines, &blocks) {
                    "Unmatched conflict markers found"
                } else {
                    file.hunks = hunks;
                    file.text = Some(text);
                    return file;
                }
            }
            ConflictContents::UnresolvablePath => "File path could not be resolved safely",
            ConflictContents::OutsideRepository => "File path is outside the repository",
            ConflictContents::TooLarge => "File too large to resolve automatically",
            ConflictContents::Unreadable => "File could not be read",
        };
        file.skipped = Some(reason.into());
        file
    }

    pub(crate) fn size(&self) -> usize {
        self.hunks.iter().map(|h| utf16(&h.ours) + utf16(&h.theirs) + h.base.as_deref().map_or(0, utf16)).sum()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictPullRequest {
    pub number: u64,
    pub title: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictCommit {
    pub sha: String,
    pub short_sha: String,
    pub summary: String,
    pub is_on_remote: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConflictContext {
    pub ours: String,
    pub theirs: String,
    pub files: Vec<ConflictFile>,
    pub pull_requests: Vec<ConflictPullRequest>,
    pub our_commits: Vec<ConflictCommit>,
    pub their_commits: Vec<ConflictCommit>,
}

impl ConflictContext {
    /// The same context, for some of its files.
    pub fn restricted(&self, paths: &[String]) -> Self {
        Self { files: self.files.iter().filter(|f| paths.contains(&f.path)).cloned().collect(), ..self.clone() }
    }
}

/// The pull requests commit messages mention by number ("#7", "GH-7"),
/// leaving out other repositories' ("owner/name#7").
pub fn pull_request_numbers<'a>(messages: impl IntoIterator<Item = &'a str>) -> Vec<u64> {
    static MENTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)([\w./-]*)(?:#|gh-)([0-9]+)\b").unwrap());
    let mut numbers = Vec::new();
    for mention in messages.into_iter().flat_map(|m| MENTION.captures_iter(m)) {
        match mention[2].parse() {
            Ok(number) if number > 0 && !mention[1].contains(char::is_alphanumeric) && !numbers.contains(&number) => numbers.push(number),
            _ => {}
        }
    }
    numbers
}

pub(crate) fn utf16(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

pub(crate) fn split_lines(text: &str) -> Vec<&str> {
    text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect()
}

fn starts_with_marker(line: &str, marker: char) -> bool {
    let mut chars = line.chars();
    (0..7).all(|_| chars.next() == Some(marker)) && chars.next().is_none_or(char::is_whitespace)
}

fn is_separator(line: &str) -> bool {
    line == "======="
}

fn is_opening_or_closing(line: &str) -> bool {
    starts_with_marker(line, '<') || starts_with_marker(line, '>')
}

fn is_marker(line: &str) -> bool {
    is_opening_or_closing(line) || starts_with_marker(line, '|') || is_separator(line)
}

/// A conflict's lines, by index: its opening and closing markers, and what
/// each side has between them.
pub(crate) struct Block {
    pub start: usize,
    pub end: usize,
    ours: std::ops::Range<usize>,
    base: Option<std::ops::Range<usize>>,
    theirs: std::ops::Range<usize>,
}

pub(crate) fn find_blocks(lines: &[&str]) -> Vec<Block> {
    let until = |from: usize, stops: &dyn Fn(&str) -> bool| (from..lines.len()).find(|i| stops(lines[*i])).unwrap_or(lines.len());
    let mut blocks = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if !starts_with_marker(lines[i], '<') {
            i += 1;
            continue;
        }
        let start = i;
        let ours = start + 1..until(start + 1, &|l| starts_with_marker(l, '|') || is_separator(l));
        let mut next = ours.end;
        let mut base = None;
        if next < lines.len() && !is_separator(lines[next]) {
            let range = next + 1..until(next + 1, &is_separator);
            next = range.end;
            base = Some(range);
        }
        let from = (next + 1).min(lines.len());
        let theirs = from..until(from, &|l| starts_with_marker(l, '>'));
        if theirs.end == lines.len() {
            // The closing marker never came.
            break;
        }
        i = theirs.end + 1;
        blocks.push(Block { start, end: theirs.end, ours, base, theirs });
    }
    blocks
}

fn has_unmatched_markers(lines: &[&str], blocks: &[Block]) -> bool {
    let mut next = 0;
    for block in blocks {
        if lines[next..block.start].iter().any(|l| is_opening_or_closing(l)) {
            return true;
        }
        next = block.end + 1;
    }
    lines[next..].iter().any(|l| is_opening_or_closing(l))
}

pub(crate) fn has_opening_or_closing_marker(text: &str) -> bool {
    split_lines(text).into_iter().any(is_opening_or_closing)
}

fn hunks(lines: &[&str], blocks: &[Block]) -> Vec<ConflictHunk> {
    blocks
        .iter()
        .map(|block| {
            // Up to a neighboring conflict's markers.
            let first = (block.start.saturating_sub(CONTEXT_LINES)..block.start).rev().take_while(|i| !is_marker(lines[*i])).last().unwrap_or(block.start);
            let after = lines[block.end + 1..].iter().take(CONTEXT_LINES).take_while(|l| !is_marker(l)).copied().collect::<Vec<_>>();
            ConflictHunk {
                ours: lines[block.ours.clone()].join("\n"),
                theirs: lines[block.theirs.clone()].join("\n"),
                base: block.base.clone().map(|b| lines[b].join("\n")),
                before: lines[first..block.start].join("\n"),
                after: after.join("\n"),
            }
        })
        .collect()
}

fn too_large(hunks: &[ConflictHunk]) -> Option<&'static str> {
    let mut total = 0;
    for hunk in hunks {
        for side in [&hunk.ours, &hunk.theirs].into_iter().chain(&hunk.base) {
            total += utf16(side);
            if side.split('\n').any(|l| utf16(l) > MAX_LINE_LENGTH) {
                return Some("Conflict contains lines too long to resolve automatically");
            }
        }
        if total > MAX_CONTENT_SIZE {
            return Some("Conflict region too large to resolve automatically");
        }
    }
    None
}

// MARK: The prompt

pub(crate) fn sanitized(path: &str) -> String {
    path.replace(['\r', '\n', '`'], "")
}

/// A code block whose fence is longer than any run of backticks in it.
fn fenced(content: &str, lang: &str) -> String {
    let (mut longest, mut run) = (2, 0);
    for c in content.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest + 1);
    format!("{fence}{lang}\n{content}\n{fence}\n")
}

fn language(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()) => ext,
        _ => "",
    }
}

fn shortened(body: &str) -> String {
    let mut length = 0;
    let cut = body.char_indices().find(|(_, c)| {
        length += c.len_utf16();
        length > MAX_PULL_REQUEST_BODY
    });
    cut.map_or_else(|| body.into(), |(end, _)| format!("{}\n\u{2026}(truncated)", &body[..end]))
}

pub(crate) fn prompt(context: &ConflictContext, files: &[ConflictFile]) -> String {
    let (ours, theirs) = (&context.ours, &context.theirs);
    let mut out = format!("Merge conflict between \"{ours}\" (ours) and \"{theirs}\" (theirs).\n\n");
    if !context.pull_requests.is_empty() {
        out.push_str("## Pull Request Context\nThese pull requests were referenced in the commit history and may explain the intent behind either side:\n\n");
        for pr in &context.pull_requests {
            let _ = writeln!(out, "PR #{}: {}", pr.number, pr.title);
            if !pr.body.is_empty() {
                let _ = write!(out, "Description:\n{}", fenced(&shortened(&pr.body), ""));
            }
            out.push('\n');
        }
    }
    if !context.our_commits.is_empty() || !context.their_commits.is_empty() {
        out.push_str("## Recent Commits\n\n");
        for (side, label, commits) in [("Ours", ours, &context.our_commits), ("Theirs", theirs, &context.their_commits)] {
            if commits.is_empty() {
                continue;
            }
            let _ = writeln!(out, "### {side} ({label}) commits:");
            for commit in commits {
                let _ = writeln!(out, "- {}: {}", commit.short_sha, commit.summary);
            }
            out.push('\n');
        }
    }
    for file in files {
        let path = sanitized(&file.path);
        if let Some(side) = file.deleted_by {
            let (deleted, modified) = if side == ConflictSide::Ours { ((ours, "ours"), (theirs, "theirs")) } else { ((theirs, "theirs"), (ours, "ours")) };
            let _ = write!(
                out,
                "## File: {path} (delete-vs-modify conflict)\n\nDeleted on \"{}\" ({}), modified on \"{}\" ({}).\n\nRespond with `\"action\": \"keep\"` to preserve the modified file, or `\"action\": \"delete\"` to accept the deletion.\n\n",
                deleted.0, deleted.1, modified.0, modified.1
            );
            continue;
        }
        let _ = write!(out, "## File: {path}\n\n");
        let lang = language(&file.path);
        for (i, hunk) in file.hunks.iter().enumerate() {
            let _ = write!(out, "### Conflict {} of {}\n\n", i + 1, file.hunks.len());
            let mut part = |title: &str, content: &str| {
                let _ = write!(out, "{title}\n{}\n", fenced(content, lang));
            };
            if !hunk.before.is_empty() {
                part("Context before:", &hunk.before);
            }
            part(&format!("Ours ({ours}):"), &hunk.ours);
            if let Some(base) = &hunk.base {
                part("Base (common ancestor):", base);
            }
            part(&format!("Theirs ({theirs}):"), &hunk.theirs);
            if !hunk.after.is_empty() {
                part("Context after:", &hunk.after);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_sent_only_when_every_marker_in_it_belongs_to_a_conflict() {
        let one = "a\nb\nc\nd\n<<<<<<< HEAD\nours\n||||||| base\nold\n=======\ntheirs\n>>>>>>> x\ne\n";
        let file = ConflictFile::new("a.rs", ConflictContents::Text(one.into()));
        assert_eq!(
            file.hunks,
            [ConflictHunk { ours: "ours".into(), theirs: "theirs".into(), base: Some("old".into()), before: "b\nc\nd".into(), after: "e\n".into() }]
        );
        let skipped = |text: String| ConflictFile::new("a.rs", ConflictContents::Text(text)).skipped;
        assert_eq!(skipped("plain\n".into()).unwrap(), "No conflict markers found");
        assert_eq!(skipped(format!("{one}<<<<<<< HEAD\nnever closed\n")).unwrap(), "Unmatched conflict markers found");
        assert_eq!(skipped(format!(">>>>>>> stray\n{one}")).unwrap(), "Unmatched conflict markers found");
        let long = format!("<<<<<<< a\n{}\n=======\n>>>>>>> b\n", "x".repeat(5_001));
        assert_eq!(skipped(long).unwrap(), "Conflict contains lines too long to resolve automatically");
        // A heading's underline and longer runs aren't markers.
        assert_eq!(skipped(format!("Title\n========\n<<<<<<<<\n{one}")), None);
    }

    #[test]
    fn mentions_are_of_this_repositorys_pull_requests() {
        let messages = ["Draw tides (#7)", "Fixes #12, gh-3 and #7.\nSee owner/name#8, name#9, #0, #4a and https://example.com/pull/5"];
        assert_eq!(pull_request_numbers(messages), [7, 12, 3]);
    }

    #[test]
    fn code_cannot_close_its_fence() {
        let file = ConflictFile::new("a`\nb.md", ConflictContents::Text("<<<<<<< a\n````\n=======\nb\n>>>>>>> b\n".into()));
        let text = prompt(&ConflictContext { ours: "a".into(), theirs: "b".into(), ..Default::default() }, &[file]);
        assert!(text.contains("## File: ab.md\n") && text.contains("`````md\n````\n`````\n"), "{text}");
    }
}
