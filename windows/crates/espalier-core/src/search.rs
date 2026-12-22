// What a typed search matches: commits by their text or the start of their
// SHA (SearchQuery), and files by a path's characters in order
// (FuzzyQuery, fuzzaldrin-plus's filter).

use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

/// A search for commits. Case and accents don't matter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    text: String,
    sha_prefix: Option<String>,
}

const MINIMUM_SHA_PREFIX: usize = 4;

impl SearchQuery {
    /// None for text that's only spaces.
    pub fn new(query: &str) -> Option<Self> {
        let text = query.trim();
        if text.is_empty() {
            return None;
        }
        let is_sha = text.len() >= MINIMUM_SHA_PREFIX && is_hexadecimal(text);
        Some(Self { text: fold(text), sha_prefix: is_sha.then(|| text.to_lowercase()) })
    }

    /// Whether the commit `sha` or any of its `texts` (its summary, body,
    /// author) match.
    pub fn matches<'a>(&self, sha: &str, texts: impl IntoIterator<Item = &'a str>) -> bool {
        self.sha_prefix.as_ref().is_some_and(|p| sha.starts_with(p)) || texts.into_iter().any(|t| fold(t).contains(&self.text))
    }
}

/// The commit a search could name: 7 to 64 hexadecimal digits.
pub fn commit_id(query: &str) -> Option<String> {
    let text = query.trim();
    ((7..=64).contains(&text.len()) && is_hexadecimal(text)).then(|| text.to_lowercase())
}

fn is_hexadecimal(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).collect()
}

/// Whether `text` has every character of `query` in order, without case.
/// Spaces, slashes, `_`, `-` and `:` needn't be there. An empty query
/// matches everything.
pub fn fuzzy_matches(query: &str, text: &str) -> bool {
    let is_optional = |c: &char| matches!(c, ' ' | '_' | '-' | ':' | '/' | '\\');
    let query = query.to_lowercase();
    let text = text.to_lowercase();
    let mut rest = text.chars();
    let has_core = query.chars().filter(|c| !is_optional(c)).all(|c| rest.any(|t| t == c));
    // Of a query with nothing else, some character has to be there.
    has_core && (query.is_empty() || query.chars().any(|c| text.contains(c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commits_match_by_text_without_case_or_accents_and_by_sha() {
        let query = |q: &str| SearchQuery::new(q).unwrap().matches("deadbeef01", ["Fix the Caf\u{e9} menu", "", "Zo\u{eb} Smith"]);
        assert!(query("cafe"));
        assert!(query("CAFE\u{301} menu "));
        assert!(query("zoe"));
        assert!(query("DEAD"));
        // Too short to be a SHA, or not its start.
        assert!(!query("dea"));
        assert!(!query("beef"));
        assert_eq!(SearchQuery::new("  "), None);
    }

    #[test]
    fn a_long_hexadecimal_search_names_a_commit() {
        assert_eq!(commit_id(" DEADBEE "), Some("deadbee".into()));
        assert_eq!(commit_id("deadbe"), None);
        assert_eq!(commit_id("deadbeg"), None);
        assert_eq!(commit_id(&"a".repeat(65)), None);
    }

    #[test]
    fn files_match_by_characters_in_order() {
        assert!(fuzzy_matches("smr", "src/main.rs"));
        assert!(fuzzy_matches("SRC main", "src/main.rs"));
        assert!(fuzzy_matches("", "a"));
        assert!(!fuzzy_matches("rsm", "src/main.s"));
        assert!(!fuzzy_matches("-", "main"));
    }
}
