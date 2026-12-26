// What a merge commit's summary says it merged ("Merge pull request #209
// from jonas/widget-refresh"), for History's simple list.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeSummary {
    pub branch: Option<String>,
    pub pull_request: Option<u64>,
}

impl MergeSummary {
    /// GitHub's, Bitbucket's, Azure DevOps' and git's own summaries.
    pub fn new(summary: &str) -> Option<Self> {
        let s = summary.trim();
        let (branch, number) = github(s).or_else(|| bitbucket(s)).or_else(|| azure(s)).or_else(|| git(s))?;
        let pull_request = number.and_then(|n| n.parse().ok()).filter(|n| *n > 0);
        let branch = branch.filter(|b| !b.is_empty()).map(str::to_string);
        (branch.is_some() || pull_request.is_some()).then_some(Self { branch, pull_request })
    }
}

type Found<'a> = Option<(Option<&'a str>, Option<&'a str>)>;

fn is_word(s: &str) -> bool {
    !s.is_empty() && !s.contains(char::is_whitespace)
}

/// The digits `s` starts with, and the rest.
fn number(s: &str) -> Option<(&str, &str)> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    (end > 0).then(|| s.split_at(end))
}

/// "Merge pull request #209 from jonas/widget-refresh"
fn github(s: &str) -> Found<'_> {
    let (n, rest) = number(s.strip_prefix("Merge pull request #")?)?;
    let branch = rest.strip_prefix(" from ").filter(|b| is_word(b))?;
    Some((Some(branch), Some(n)))
}

/// "Merged in feature/x (pull request #12)"
fn bitbucket(s: &str) -> Found<'_> {
    let (branch, rest) = s.strip_prefix("Merged in ")?.split_once(" (pull request #")?;
    let (n, rest) = number(rest)?;
    (is_word(branch) && rest.starts_with(')')).then_some((Some(branch), Some(n)))
}

/// "Merged PR 123: Title"
fn azure(s: &str) -> Found<'_> {
    let (n, rest) = number(s.strip_prefix("Merged PR ")?)?;
    rest.starts_with(": ").then_some((None, Some(n)))
}

/// "Merge branch 'x'", "Merge branch 'x' into main", "Merge remote-tracking
/// branch 'origin/x'", "Merge branch 'main' of github.com:owner/repo"
fn git(s: &str) -> Found<'_> {
    let s = s.strip_prefix("Merge ")?;
    let s = s.strip_prefix("remote-tracking ").unwrap_or(s);
    let (branch, mut rest) = s.strip_prefix("branch '")?.split_once('\'')?;
    if let Some(of) = rest.strip_prefix(" of ") {
        let end = of.find(char::is_whitespace).unwrap_or(of.len());
        if end == 0 {
            return None;
        }
        rest = &of[end..];
    }
    let into = rest.strip_prefix(" into ").is_some_and(|b| !b.is_empty());
    (rest.is_empty() || into).then_some((Some(branch), None))
}

#[cfg(test)]
mod tests {
    use super::MergeSummary;

    #[test]
    fn reads_what_each_host_and_git_write() {
        let read = |s: &str| MergeSummary::new(s).map(|m| (m.branch.unwrap_or_default(), m.pull_request.unwrap_or(0)));
        let found = |branch: &str, n: u64| Some((branch.to_string(), n));
        assert_eq!(read("Merge pull request #209 from jonas/widget"), found("jonas/widget", 209));
        assert_eq!(read("Merged in feature/x (pull request #12)"), found("feature/x", 12));
        assert_eq!(read("Merged PR 7: Fix it"), found("", 7));
        assert_eq!(read("Merge branch 'x'"), found("x", 0));
        assert_eq!(read("Merge branch 'x' into 'main'"), found("x", 0));
        assert_eq!(read("Merge remote-tracking branch 'origin/x'"), found("origin/x", 0));
        assert_eq!(read("Merge branch 'main' of github.com:o/r into dev"), found("main", 0));
    }

    #[test]
    fn leaves_other_summaries_alone() {
        for other in [
            "Merge the two parsers",
            "Merge pull request #x from a/b",
            "Merge pull request #1 from a b",
            "Merge branch 'x' and tidy up",
            "Merge branches 'a' and 'b'",
            "Merge branch ''",
        ] {
            assert_eq!(MergeSummary::new(other), None, "{other}");
        }
    }
}
