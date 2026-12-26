// Ported from GitKit/Git/GitLog.swift, Git/GitDelimiterParser.swift,
// Git/GitInterpretTrailers.swift, and Models/CommitIdentity.swift.

use std::path::Path;

use crate::runner::{ExecOptions, GitRuntime};
use crate::GitError;

/// A commit's summary and body are cut to this many bytes.
const MAXIMUM_MESSAGE_BYTES: usize = 100 * 1024;

/// The `--format` fields `get_commits` reads, in order, joined by NULs.
const COMMIT_FORMAT: [&str; 9] = [
    "%H",                       // SHA
    "%h",                       // short SHA
    "%s",                       // summary
    "%b",                       // body
    "%an <%ae> %ad",            // author, as GIT_AUTHOR_IDENT with --date=raw
    "%cn <%ce> %cd",            // committer
    "%P",                       // parent SHAs
    "%(trailers:unfold,only)",  // trailers
    "%D",                       // refs
];

/// A name, email, and date: a commit's author or committer.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CommitIdentity {
    pub name: String,
    pub email: String,
    /// Seconds since the Unix epoch.
    pub seconds: i64,
}

impl CommitIdentity {
    /// Parses a git ident string such as
    /// `Markus Olsson <j.markus.olsson@gmail.com> 1475670580 +0200`,
    /// matching desktop's `/^(.*?) <(.*?)> (\d+) (\+|-)?(\d{2})(\d{2})/`.
    pub fn parse(identity: &str) -> Result<Self, GitError> {
        let invalid = || GitError::Parse(format!("Couldn't parse identity {identity}"));
        // `.` in JavaScript stops at a line break.
        let line_end = identity
            .find(['\n', '\r', '\u{2028}', '\u{2029}'])
            .unwrap_or(identity.len());
        let line = &identity[..line_end];
        let bytes = line.as_bytes();

        // Non-greedy: the leftmost " <", then the leftmost "> " after it whose
        // suffix matches `\d+ [+-]?\d{4}`.
        for name_end in 0..bytes.len() {
            if bytes[name_end] != b' ' || bytes.get(name_end + 1) != Some(&b'<') {
                continue;
            }
            let email_start = name_end + 2;
            for email_end in email_start..bytes.len() {
                if bytes[email_end] != b'>' || bytes.get(email_end + 1) != Some(&b' ') {
                    continue;
                }
                let sec_start = email_end + 2;
                let mut sec_end = sec_start;
                while sec_end < bytes.len() && bytes[sec_end].is_ascii_digit() {
                    sec_end += 1;
                }
                if sec_end == sec_start || bytes.get(sec_end) != Some(&b' ') {
                    continue;
                }
                let mut tz = sec_end + 1;
                if matches!(bytes.get(tz), Some(b'+' | b'-')) {
                    tz += 1;
                }
                let digits = bytes[tz.min(bytes.len())..].iter().take(4).take_while(|b| b.is_ascii_digit()).count();
                if digits != 4 {
                    continue;
                }
                // Like JavaScript's parseInt, a long run of digits loses
                // precision rather than failing; past a JavaScript Date's
                // range it's invalid.
                let seconds: f64 = line[sec_start..sec_end].parse().map_err(|_| invalid())?;
                if (seconds * 1000.0).abs() > 8.64e15 {
                    return Err(GitError::Parse(format!("Couldn't parse identity {identity}, invalid date")));
                }
                return Ok(Self {
                    name: line[..name_end].into(),
                    email: line[email_start..email_end].into(),
                    seconds: seconds as i64,
                });
            }
        }
        Err(invalid())
    }
}

/// A commit message trailer, such as `Co-authored-by: Name <email>`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Trailer {
    pub token: String,
    pub value: String,
}

/// A commit, as History lists it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Commit {
    pub sha: String,
    pub short_sha: String,
    pub summary: String,
    pub body: String,
    pub author: CommitIdentity,
    pub committer: CommitIdentity,
    pub parent_shas: Vec<String>,
    pub trailers: Vec<Trailer>,
    pub tags: Vec<String>,
}

impl Commit {
    /// Whether the commit has more than one parent.
    pub fn is_merge_commit(&self) -> bool {
        self.parent_shas.len() > 1
    }
}

/// Parses each line of `%(trailers:unfold,only)` output split at its first
/// separator; a line starting with a separator, or without one, is skipped.
pub fn parse_raw_unfolded_trailers(trailers: &str, separators: &str) -> Vec<Trailer> {
    trailers
        .split('\n')
        .filter_map(|line| {
            separators.chars().find_map(|sep| {
                let ix = line.find(sep)?;
                (ix > 0).then(|| Trailer {
                    token: js_trim(&line[..ix]).into(),
                    value: js_trim(&line[ix + sep.len_utf8()..]).into(),
                })
            })
        })
        .collect()
}

/// JavaScript's `trim`: whitespace and line terminators, as Rust's `trim`
/// with U+FEFF besides.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

fn utf8(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Parses `git log -z` output in `COMMIT_FORMAT`.
pub fn parse_commits(stdout: &[u8]) -> Result<Vec<Commit>, GitError> {
    let tokens: Vec<&[u8]> = stdout.split(|b| *b == 0).collect();
    let keys = COMMIT_FORMAT.len();
    if tokens.len() <= keys {
        return Ok(Vec::new());
    }
    let mut commits = Vec::with_capacity((tokens.len() - 1) / keys);
    let mut i = 0;
    while i < tokens.len() - keys {
        commits.push(parse_commit(&tokens[i..i + keys])?);
        i += keys;
    }
    Ok(commits)
}

fn parse_commit(fields: &[&[u8]]) -> Result<Commit, GitError> {
    // Refs look like `HEAD -> main, tag: v1, tag: a,b, origin/main`; a tag
    // name may hold a comma, so they're split on ", " and read by prefix.
    let refs = utf8(fields[8]);
    let tags = refs
        .split(", ")
        .filter_map(|r| r.strip_prefix("tag: ").map(String::from))
        .collect();
    let cut = |b: &[u8]| utf8(&b[..b.len().min(MAXIMUM_MESSAGE_BYTES)]);
    let parents = utf8(fields[6]);
    Ok(Commit {
        sha: utf8(fields[0]),
        short_sha: utf8(fields[1]),
        summary: cut(fields[2]),
        body: cut(fields[3]),
        author: CommitIdentity::parse(&utf8(fields[4]))?,
        committer: CommitIdentity::parse(&utf8(fields[5]))?,
        parent_shas: if parents.is_empty() { Vec::new() } else { parents.split(' ').map(String::from).collect() },
        // %(trailers:unfold) separates each key and value with ':'.
        trailers: parse_raw_unfolded_trailers(&utf8(fields[7]), ":"),
        tags,
    })
}

/// Reads up to `limit` commits of `revision_range` (HEAD's history when
/// None), newest first. An unborn HEAD has no history.
pub fn get_commits(
    runtime: &GitRuntime,
    path: &Path,
    revision_range: Option<&str>,
    limit: Option<usize>,
    skip: Option<usize>,
    additional_args: &[&str],
) -> Result<Vec<Commit>, GitError> {
    let format = format!("--format={}", COMMIT_FORMAT.join("%x00"));
    let limit_arg = limit.map(|l| format!("--max-count={l}"));
    let skip_arg = skip.map(|s| format!("--skip={s}"));
    let mut args: Vec<&str> = vec!["log", "--date=raw"];
    args.extend(limit_arg.as_deref());
    args.extend(skip_arg.as_deref());
    args.extend(["-z", format.as_str()]);
    // Messages come out as UTF-8 whatever i18n.logOutputEncoding says.
    args.extend(["--encoding=UTF-8", "--no-show-signature", "--no-color"]);
    args.extend_from_slice(additional_args);
    if let Some(range) = revision_range {
        // The range must not inherit a `--not` left active by additional_args.
        if additional_args.iter().filter(|a| **a == "--not").count() % 2 == 1 {
            args.push("--not");
        }
        args.extend(["--end-of-options", range]);
    }
    args.push("--");
    let output = runtime.git(
        &args,
        path,
        "getCommits",
        &ExecOptions { success_exit_codes: vec![0, 128], ..Default::default() },
    )?;
    if output.exit_code == 128 {
        return Ok(Vec::new());
    }
    parse_commits(&output.stdout)
}

/// Reads commits as `get_commits` does, each with how many files it changed
/// from its first parent. `revisions` go to git as given.
pub fn get_commits_with_file_counts(
    runtime: &GitRuntime,
    path: &Path,
    revisions: &[&str],
    limit: Option<usize>,
    additional_args: &[&str],
) -> Result<Vec<(Commit, usize)>, GitError> {
    if revisions.is_empty() {
        return Ok(Vec::new());
    }
    let format = format!("--format={}", COMMIT_FORMAT.join("%x00"));
    let limit = limit.map(|l| format!("--max-count={l}"));
    let mut args: Vec<&str> = vec!["log", "--date=raw"];
    args.extend(limit.as_deref());
    args.extend(["-z", &format, "--encoding=UTF-8", "--no-show-signature", "--no-color"]);
    // --root and --diff-merges are given so log.showRoot and log.diffMerges
    // can't change the counts.
    args.extend(["--raw", "-M", "--root", "--diff-merges=first-parent"]);
    args.extend_from_slice(additional_args);
    args.extend_from_slice(revisions);
    args.push("--");
    let output = runtime.git(&args, path, "getCommitsWithChangedFileCounts", &ExecOptions::default())?;
    parse_commits_with_raw_entries(&output.stdout)
}

/// Parses commits each followed, when it has changes, by a newline and its
/// `--raw -z` entries: `:100644 100644 5716ca5 db3c77d M`, then the path, or
/// for a rename or copy both paths.
fn parse_commits_with_raw_entries(stdout: &[u8]) -> Result<Vec<(Commit, usize)>, GitError> {
    let tokens: Vec<&[u8]> = stdout.split(|b| *b == 0).collect();
    let keys = COMMIT_FORMAT.len();
    let mut commits = Vec::new();
    let mut i = 0;
    while i + keys < tokens.len() {
        let commit = parse_commit(&tokens[i..i + keys])?;
        i += keys;
        let mut files = 0;
        while let Some(entry) = tokens.get(i).map(|t| t.strip_prefix(b"\n").unwrap_or(t)).filter(|t| t.starts_with(b":")) {
            let status = entry.rsplit(|b| *b == b' ').next().and_then(|s| s.first());
            i += if matches!(status, Some(b'R' | b'C')) { 3 } else { 2 };
            files += 1;
        }
        commits.push((commit, files));
    }
    Ok(commits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_identities() {
        let id = CommitIdentity::parse("Markus Olsson <j.markus.olsson@gmail.com> 1475670580 +0200").unwrap();
        assert_eq!(id.name, "Markus Olsson");
        assert_eq!(id.email, "j.markus.olsson@gmail.com");
        assert_eq!(id.seconds, 1475670580);
    }

    #[test]
    fn identities_take_the_leftmost_match() {
        let id = CommitIdentity::parse("a <b> c <d@e> 1 +0000").unwrap();
        assert_eq!(id.name, "a");
        assert_eq!(id.email, "b> c <d@e");
    }

    #[test]
    fn identities_without_email_or_date_fail() {
        assert!(CommitIdentity::parse("Name <email>").is_err());
        assert!(CommitIdentity::parse("Name email 1 +0000").is_err());
        assert!(CommitIdentity::parse("Name <e> 1 +00").is_err());
    }

    #[test]
    fn parses_trailers_at_their_first_separator() {
        let t = parse_raw_unfolded_trailers("Co-authored-by: A <a@b>\n: none\nSigned-off-by:x:y\nplain", ":");
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].token, "Co-authored-by");
        assert_eq!(t[0].value, "A <a@b>");
        assert_eq!(t[1].value, "x:y");
    }

    #[test]
    fn parses_log_records_and_tags() {
        let rec = [
            "abc", "ab", "Summary", "Body", "A <a@x> 10 +0000", "C <c@x> 20 -0100", "p1 p2", "",
            "HEAD -> main, tag: v1, tag: odd,name, origin/main",
        ];
        let mut out = rec.join("\0");
        out.push('\0');
        let commits = parse_commits(out.as_bytes()).unwrap();
        assert_eq!(commits.len(), 1);
        let c = &commits[0];
        assert_eq!(c.parent_shas, ["p1", "p2"]);
        assert!(c.is_merge_commit());
        assert_eq!(c.tags, ["v1", "odd,name"]);
        assert_eq!(c.committer.seconds, 20);
    }
}
