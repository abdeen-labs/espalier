//! What the command palette's query finds, and how well: PaletteMatcher
//! and CommandPaletteSources.

use std::cmp::Ordering;

/// A text to look in, folded once.
#[derive(Clone, Debug, Default)]
pub struct SearchText {
    pub text: String,
    units: Vec<char>,
    word_starts: Vec<bool>,
}

fn folded(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// A letter or digit starts a word after anything else, an upper case
/// letter after a lower case one, and a digit after a letter.
fn starts_word(c: char, previous: Option<char>) -> bool {
    if !c.is_alphanumeric() {
        return false;
    }
    let Some(before) = previous.filter(|p| p.is_alphanumeric()) else { return true };
    before.is_lowercase() && c.is_uppercase() || before.is_alphabetic() && c.is_numeric()
}

impl SearchText {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let mut previous = None;
        let word_starts = text.chars().map(|c| starts_word(c, previous.replace(c))).collect();
        Self { units: text.chars().map(folded).collect(), word_starts, text }
    }
}

/// How a query matched, worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchKind {
    /// A word is only in the item's context.
    Context,
    Scattered,
    Substring,
    WordStarts,
    WordPrefix,
    Prefix,
    Exact,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub kind: MatchKind,
    score: i64,
    /// The matched characters, by index.
    pub positions: Vec<usize>,
}

impl Match {
    fn rank(&self, other: &Self) -> Ordering {
        (self.kind, self.score).cmp(&(other.kind, other.score))
    }
}

pub struct Query {
    words: Vec<Vec<char>>,
    units: Vec<char>,
}

impl Query {
    /// None for one without words.
    pub fn new(query: &str) -> Option<Self> {
        let words: Vec<Vec<char>> = query.split_whitespace().map(|w| w.chars().map(folded).collect()).collect();
        (!words.is_empty()).then(|| Self { units: words.join(&' '), words })
    }

    /// The whole query, or its words in any order, each in the text or in
    /// its context.
    pub fn matches(&self, text: &SearchText, context: Option<&SearchText>) -> Option<Match> {
        if self.words.len() == 1 {
            return find(&self.units, text, true);
        }
        let whole = find(&self.units, text, false);
        if whole.as_ref().is_some_and(|w| w.kind >= MatchKind::WordPrefix) {
            return whole;
        }
        match (whole, self.by_word(text, context)) {
            (Some(whole), Some(by_word)) => Some(if by_word.rank(&whole).is_ge() { by_word } else { whole }),
            (whole, by_word) => whole.or(by_word),
        }
    }

    fn by_word(&self, text: &SearchText, context: Option<&SearchText>) -> Option<Match> {
        let mut all = Match { kind: MatchKind::Exact, score: 0, positions: Vec::new() };
        for word in &self.words {
            if let Some(found) = find(word, text, true) {
                all.kind = all.kind.min(found.kind);
                all.score += found.score;
                all.positions.extend(found.positions);
            } else {
                all.score += find(word, context?, true)?.score;
                all.kind = MatchKind::Context;
            }
        }
        all.positions.sort_unstable();
        all.positions.dedup();
        Some(all)
    }
}

fn find(query: &[char], text: &SearchText, scatters: bool) -> Option<Match> {
    let (units, count) = (&text.units, query.len());
    if count == 0 || count > units.len() {
        return None;
    }
    let slack = (units.len() - count) as i64;
    let starts = || units.windows(count).enumerate().filter(|(_, w)| *w == query).map(|(i, _)| i);
    if let Some(start) = starts().find(|&i| i == 0 || text.word_starts[i]) {
        let positions = (start..start + count).collect();
        return Some(match start {
            0 => Match { kind: if slack == 0 { MatchKind::Exact } else { MatchKind::Prefix }, score: -slack, positions },
            _ => Match { kind: MatchKind::WordPrefix, score: -(start as i64) * 4 - slack, positions },
        });
    }
    if let Some(positions) = scatters.then(|| at_word_starts(query, text)).flatten() {
        let last = positions.last().map_or(0, |&p| p as i64);
        return Some(Match { kind: MatchKind::WordStarts, score: -last * 4 - slack, positions });
    }
    if let Some(start) = starts().next() {
        return Some(Match { kind: MatchKind::Substring, score: -(start as i64) * 4 - slack, positions: (start..start + count).collect() });
    }
    scatters.then(|| scattered(query, text)).flatten()
}

fn at_word_starts(query: &[char], text: &SearchText) -> Option<Vec<usize>> {
    let mut starts = (0..text.units.len()).filter(|&i| text.word_starts[i]);
    query.iter().map(|&unit| starts.find(|&i| text.units[i] == unit)).collect()
}

/// The query's letters in order, at the places that read best: word starts
/// and runs count for them, gaps against.
fn scattered(query: &[char], text: &SearchText) -> Option<Match> {
    const MATCH: i64 = 16;
    const WORD_START: i64 = 12;
    const FIRST: i64 = 8;
    const CONSECUTIVE: i64 = 14;
    const GAP: i64 = 3;
    const LEAD_LIMIT: usize = 12;
    let units = &text.units;
    let (width, height) = (units.len(), query.len());
    // Each letter's best score at each place, and where the one before was.
    let mut rows: Vec<Vec<Option<(i64, usize)>>> = Vec::with_capacity(height);
    for (row, &unit) in query.iter().enumerate() {
        let mut cells = vec![None; width];
        let mut best_earlier: Option<(i64, usize)> = None;
        for column in row..width {
            if row > 0 && column >= 2 {
                if let Some((score, _)) = rows[row - 1][column - 2] {
                    let score = score + GAP * (column as i64 - 2);
                    if best_earlier.is_none_or(|(best, _)| score > best) {
                        best_earlier = Some((score, column - 2));
                    }
                }
            }
            if units[column] != unit {
                continue;
            }
            let bonus = MATCH + if text.word_starts[column] { WORD_START } else { 0 } + if column == 0 { FIRST } else { 0 };
            if row == 0 {
                cells[column] = Some((bonus - column.min(LEAD_LIMIT) as i64, 0));
                continue;
            }
            let adjacent = rows[row - 1][column - 1].map(|(score, _)| (score + CONSECUTIVE, column - 1));
            let apart = best_earlier.map(|(score, from)| (score - GAP * (column as i64 - 1), from));
            let best = match (adjacent, apart) {
                (Some(a), Some(b)) => Some(if b.0 > a.0 { b } else { a }),
                (a, b) => a.or(b),
            };
            cells[column] = best.map(|(score, from)| (score + bonus, from));
        }
        rows.push(cells);
    }
    let mut end: Option<(i64, usize)> = None;
    for (column, cell) in rows.last()?.iter().enumerate() {
        if let Some((score, _)) = cell {
            if end.is_none_or(|(best, _)| *score > best) {
                end = Some((*score, column));
            }
        }
    }
    let (score, mut column) = end?;
    let mut positions = vec![0; height];
    for row in (0..height).rev() {
        positions[row] = column;
        column = rows[row][column]?.1;
    }
    Some(Match { kind: MatchKind::Scattered, score: score - (width - height) as i64, positions })
}

/// What to look through in a section.
pub struct Source<'a> {
    pub items: Vec<(&'a SearchText, Option<&'a SearchText>)>,
    pub limit: usize,
}

/// A section's matches, best first: each item's index and what matched.
pub type Found = Vec<(usize, Match)>;

/// The sources with matches, the one with the best match first.
pub fn search(query: &Query, sources: &[Source]) -> Vec<(usize, Found)> {
    let mut sections: Vec<(usize, Found)> = Vec::new();
    for (ix, source) in sources.iter().enumerate() {
        let mut found: Found = source.items.iter().enumerate().filter_map(|(i, (text, context))| Some((i, query.matches(text, *context)?))).collect();
        found.sort_by(|a, b| b.1.rank(&a.1));
        found.truncate(source.limit);
        if !found.is_empty() {
            sections.push((ix, found));
        }
    }
    sections.sort_by(|a, b| b.1[0].1.rank(&a.1[0].1));
    sections
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(query: &str, items: &[(&str, Option<&str>)]) -> Vec<String> {
        let texts: Vec<_> = items.iter().map(|(text, context)| (SearchText::new(*text), context.map(SearchText::new))).collect();
        let source = Source { items: texts.iter().map(|(t, c)| (t, c.as_ref())).collect(), limit: 50 };
        let sections = search(&Query::new(query).unwrap(), &[source]);
        sections.into_iter().flat_map(|(_, found)| found).map(|(ix, _)| items[ix].0.to_string()).collect()
    }

    #[test]
    fn ranks_the_whole_then_a_prefix_a_word_word_starts_inside_and_scattered() {
        let cases: [(&str, &[&str], &[&str]); 8] = [
            ("push", &["Publish Branch", "Force Push…", "Pull", "Push"], &["Push", "Force Push…", "Publish Branch"]),
            ("sb", &["Show Stashed Changes", "Usb Devices", "Switch Branch…"], &["Switch Branch…", "Usb Devices"]),
            ("MAIN", &["feature/MAIN-menu", "Maintenance", "main"], &["main", "Maintenance", "feature/MAIN-menu"]),
            ("login", &["relogin", "feature/login", "login-flow"], &["login-flow", "feature/login", "relogin"]),
            ("kit", &["skittles", "GitKit", "kitchen"], &["kitchen", "GitKit", "skittles"]),
            ("branch", &["Compare to Branch…", "New Branch…", "Branch"], &["Branch", "New Branch…", "Compare to Branch…"]),
            ("fcr", &["fabric-core", "fix/crash"], &["fix/crash", "fabric-core"]),
            ("hsup", &["Push", "Force Push…"], &[]),
        ];
        for (query, texts, ranked) in cases {
            let items: Vec<_> = texts.iter().map(|t| (*t, None)).collect();
            assert_eq!(listed(query, &items), ranked, "{query}");
        }
    }

    #[test]
    fn a_scattered_match_marks_word_starts_and_the_run_after_them() {
        let found = Query::new("fcr").unwrap().matches(&SearchText::new("fix/crash"), None).unwrap();
        assert_eq!(found.positions, [0, 4, 5]);
    }

    #[test]
    fn words_match_in_any_order_and_all_but_a_lone_one_in_the_context() {
        let items = [("New Branch…", Some("Branch")), ("Rename…", Some("Branch")), ("Remove…", Some("Repository")), ("Switch Branch…", Some("Branch"))];
        assert_eq!(listed("new branch", &items), ["New Branch…"]);
        assert_eq!(listed("branch new", &items), ["New Branch…"]);
        assert_eq!(listed("branch rename", &items), ["Rename…"]);
        assert_eq!(listed("repository re", &items), ["Remove…"]);
        assert_eq!(listed("branch", &items), ["New Branch…", "Switch Branch…"]);
    }

    #[test]
    fn the_section_with_the_best_match_comes_first() {
        let texts = ["Show Main Window", "main", "feature/login"].map(SearchText::new);
        let sources = [Source { items: vec![(&texts[0], None)], limit: 50 }, Source { items: vec![(&texts[1], None), (&texts[2], None)], limit: 50 }];
        let order = |query: &str| search(&Query::new(query).unwrap(), &sources).into_iter().map(|(ix, _)| ix).collect::<Vec<_>>();
        assert_eq!(order("main"), [1, 0]);
        assert_eq!(order("show"), [0]);
        assert!(Query::new("  ").is_none());
    }
}
