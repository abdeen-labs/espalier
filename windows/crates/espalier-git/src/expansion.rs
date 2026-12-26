// Expanding a diff's context (Expansion.swift, TextDiffExpansion.swift): the
// lines of the new file around and between the hunks, 20 at a time or all of
// them. Expanded lines are context lines that aren't in the diff git made, so
// each shown line knows which of that diff's lines it is.

use crate::changes::{contains_hidden_bidi_chars, DiffLine, DiffLineKind, FileDiff};

/// How many lines an expansion adds.
pub const EXPANSION_STEP: u32 = 20;

/// How a hunk's header can expand the diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expansion {
    None,
    /// Up only: the first hunk.
    Up,
    /// Down only: the end of the file.
    Down,
    /// The gap above is short enough to close at once.
    Short,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Header {
    old_start: u32,
    old_count: u32,
    new_start: u32,
    new_count: u32,
}

impl Header {
    /// "@@ -1,2 +3,4 @@ …"; a count that's left out is 1.
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.strip_prefix("@@ -")?.split(' ');
        let range = |part: &str| -> Option<(u32, u32)> {
            let (start, count) = part.split_once(',').unwrap_or((part, "1"));
            Some((start.parse().ok()?, count.parse().ok()?))
        };
        let (old_start, old_count) = range(parts.next()?)?;
        let (new_start, new_count) = range(parts.next()?.strip_prefix('+')?)?;
        (parts.next() == Some("@@")).then_some(Self { old_start, old_count, new_start, new_count })
    }

    fn new_end(&self) -> u32 {
        self.new_start + self.new_count
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Hunk {
    header: Header,
    /// The header's line: git's, or the ranges once they changed.
    text: String,
    /// Its lines, each with its index in git's diff.
    lines: Vec<(Option<usize>, DiffLine)>,
    /// The header at the end that only expands the diff down.
    is_end: bool,
}

/// A diff whose hunks can be expanded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expandable {
    hunks: Vec<Hunk>,
    new_lines: Vec<String>,
    original: FileDiff,
}

/// A diff as shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expanded {
    pub diff: FileDiff,
    /// Each line's index in git's diff; None for expanded lines and headers.
    pub origins: Vec<Option<usize>>,
    /// The headers' line indexes and what they expand, in order.
    pub hunks: Vec<(usize, Expansion)>,
}

/// A file's lines, without their endings.
pub fn split_lines(text: &str) -> Vec<String> {
    text.split_terminator('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect()
}

impl Expandable {
    /// `diff` with the contents of its files; None where it has no hunks or
    /// the new file has no lines.
    pub fn new(diff: &FileDiff, old_text: &str, new_text: &str) -> Option<Self> {
        let new_lines = split_lines(new_text);
        if new_lines.is_empty() {
            return None;
        }
        let mut hunks: Vec<Hunk> = Vec::new();
        for (ix, line) in diff.lines.iter().enumerate() {
            if line.kind == DiffLineKind::Hunk {
                hunks.push(Hunk { header: Header::parse(&line.text)?, text: line.text.clone(), lines: Vec::new(), is_end: false });
            } else {
                hunks.last_mut()?.lines.push((Some(ix), line.clone()));
            }
        }
        let last = hunks.last()?.header;
        if last.new_end() <= new_lines.len() as u32 {
            let old_start = last.old_start + last.old_count;
            let header = Header {
                old_start,
                old_count: (split_lines(old_text).len() as u32 + 1).saturating_sub(old_start),
                new_start: last.new_end(),
                new_count: new_lines.len() as u32 + 1 - last.new_end(),
            };
            hunks.push(Hunk { header, text: String::new(), lines: Vec::new(), is_end: true });
        }
        Some(Self { hunks, new_lines, original: diff.clone() })
    }

    pub fn expansion(&self, ix: usize) -> Expansion {
        let header = self.hunks[ix].header;
        if self.hunks[ix].is_end {
            Expansion::Down
        } else if ix == 0 {
            if header.old_start > 1 && header.new_start > 1 { Expansion::Up } else { Expansion::None }
        } else {
            let previous = self.hunks[ix - 1].header;
            let distance = header.old_start as i64 - (previous.old_start + previous.old_count) as i64;
            if distance <= EXPANSION_STEP as i64 { Expansion::Short } else { Expansion::Both }
        }
    }

    /// Whether Expand Whole File would add anything.
    pub fn can_expand_whole(&self) -> bool {
        self.hunks.len() != 1 || self.expansion(0) != Expansion::None
    }

    /// Adds the lines next to a hunk, joining it with its neighbor where
    /// they reach it. False where there are none to add.
    pub fn expand(&mut self, ix: usize, direction: Direction, step: u32) -> bool {
        let Some(hunk) = self.hunks.get(ix).filter(|h| !h.is_end) else { return false };
        let header = hunk.header;
        let is_up = direction == Direction::Up;
        // The lines' new numbers, up to but without `to`.
        let (from, to, joins) = if is_up {
            let limit = ix.checked_sub(1).map(|p| self.hunks[p].header.new_end());
            let from = header.new_start.saturating_sub(step).max(limit.unwrap_or(1));
            (from, header.new_start, limit == Some(from))
        } else {
            let limit = self.hunks.get(ix + 1).filter(|h| !h.is_end).map(|h| h.header.new_start);
            let to = header.new_end().saturating_add(step).min(limit.unwrap_or(u32::MAX));
            (header.new_end(), to, limit == Some(to))
        };
        let to = to.min(self.new_lines.len() as u32 + 1);
        if from == 0 || from >= to {
            return false;
        }
        let added = to - from;
        if is_up && header.old_start <= added {
            return false;
        }
        let old_from = if is_up { header.old_start - added } else { header.old_start + header.old_count };
        let lines = (0..added).map(|i| {
            let line = DiffLine {
                kind: DiffLineKind::Context,
                text: self.new_lines[(from + i) as usize - 1].clone(),
                old_number: Some(old_from + i),
                new_number: Some(from + i),
                no_trailing_newline: false,
            };
            (None, line)
        });
        let lines: Vec<_> = lines.collect();
        let hunk = &mut self.hunks[ix];
        if is_up {
            hunk.header.old_start -= added;
            hunk.header.new_start -= added;
            hunk.lines.splice(0..0, lines);
        } else {
            hunk.lines.extend(lines);
        }
        hunk.header.old_count += added;
        hunk.header.new_count += added;
        self.describe(ix);
        if joins {
            let first = if is_up { ix - 1 } else { ix };
            let second = self.hunks.remove(first + 1);
            let hunk = &mut self.hunks[first];
            hunk.header.old_count += second.header.old_count;
            hunk.header.new_count += second.header.new_count;
            hunk.lines.extend(second.lines);
            self.describe(first);
        }
        // Nothing's left for the end's header to expand.
        if let [.., last, end] = &self.hunks[..] {
            if end.is_end && last.header.new_end() > self.new_lines.len() as u32 {
                self.hunks.pop();
            }
        }
        true
    }

    fn describe(&mut self, ix: usize) {
        let Header { old_start, old_count, new_start, new_count } = self.hunks[ix].header;
        self.hunks[ix].text = format!("@@ -{old_start},{old_count} +{new_start},{new_count} @@");
    }

    /// Adds every line of the file.
    pub fn expand_whole(&mut self) -> bool {
        let all = self.new_lines.len() as u32;
        let mut changed = self.expansion(0) == Expansion::Up && self.expand(0, Direction::Up, all);
        while self.hunks.len() > 1 && self.expand(0, Direction::Down, all) {
            changed = true;
        }
        changed
    }

    pub fn shown(&self) -> Expanded {
        let mut shown = Expanded {
            diff: FileDiff { lines: Vec::new(), ..self.original.clone() },
            origins: Vec::new(),
            hunks: Vec::new(),
        };
        for (ix, hunk) in self.hunks.iter().enumerate() {
            shown.hunks.push((shown.origins.len(), self.expansion(ix)));
            shown.origins.push(None);
            shown.diff.lines.push(DiffLine {
                kind: DiffLineKind::Hunk,
                text: hunk.text.clone(),
                old_number: None,
                new_number: None,
                no_trailing_newline: false,
            });
            for (origin, line) in &hunk.lines {
                shown.diff.has_hidden_bidi_chars |= origin.is_none() && contains_hidden_bidi_chars(&line.text);
                shown.origins.push(*origin);
                shown.diff.lines.push(line.clone());
            }
        }
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::parse_unified_diff;

    /// A file of `count` numbered lines, and the diff changing `changed`.
    fn sample(count: u32, changed: &[u32]) -> Expandable {
        let old: String = (1..=count).map(|n| format!("line {n}\n")).collect();
        let new: String = (1..=count).map(|n| if changed.contains(&n) { format!("new {n}\n") } else { format!("line {n}\n") }).collect();
        let diff: String = changed.iter().map(|n| format!("@@ -{n} +{n} @@ fn\n-line {n}\n+new {n}\n")).collect();
        Expandable::new(&parse_unified_diff(&diff), &old, &new).unwrap()
    }

    fn kinds(e: &Expandable) -> Vec<Expansion> {
        e.shown().hunks.iter().map(|(_, k)| *k).collect()
    }

    /// Every line's numbers follow its predecessor's, and its text is the
    /// file's.
    fn assert_whole(e: &Expandable, count: u32) {
        let shown = e.shown();
        assert_eq!(shown.hunks.len(), 1);
        let new: Vec<_> = shown.diff.lines.iter().filter_map(|l| l.new_number).collect();
        let old: Vec<_> = shown.diff.lines.iter().filter_map(|l| l.old_number).collect();
        assert_eq!(new, (1..=count).collect::<Vec<_>>());
        assert_eq!(old, (1..=count).collect::<Vec<_>>());
        for line in shown.diff.lines.iter().filter(|l| l.kind == DiffLineKind::Context) {
            assert_eq!(line.text, format!("line {}", line.new_number.unwrap()));
        }
    }

    #[test]
    fn headers_say_what_they_expand() {
        assert_eq!(kinds(&sample(100, &[50, 71, 93])), [Expansion::Up, Expansion::Short, Expansion::Both, Expansion::Down]);
        assert_eq!(kinds(&sample(3, &[1, 3])), [Expansion::None, Expansion::Short]);
    }

    #[test]
    fn expands_a_step_and_keeps_the_original_indexes() {
        let mut e = sample(100, &[50]);
        assert!(e.expand(0, Direction::Up, EXPANSION_STEP));
        let shown = e.shown();
        assert_eq!(shown.diff.lines[0].text, "@@ -30,21 +30,21 @@");
        assert_eq!((shown.diff.lines[1].text.as_str(), shown.diff.lines[1].old_number, shown.diff.lines[1].new_number), ("line 30", Some(30), Some(30)));
        assert_eq!(shown.origins[..2], [None, None]);
        assert_eq!(shown.origins[21..23], [Some(1), Some(2)]);
        assert!(e.expand(0, Direction::Down, EXPANSION_STEP));
        assert_eq!(e.shown().diff.lines[42].text, "line 70");
        assert_eq!(kinds(&e), [Expansion::Up, Expansion::Down]);
    }

    #[test]
    fn reaching_the_next_hunk_joins_them() {
        for direction in [Direction::Up, Direction::Down] {
            let mut e = sample(40, &[10, 20]);
            assert!(e.expand((direction == Direction::Up) as usize, direction, EXPANSION_STEP));
            let shown = e.shown();
            assert_eq!(shown.diff.lines[0].text, "@@ -10,11 +10,11 @@");
            assert_eq!(shown.origins.iter().flatten().copied().collect::<Vec<_>>(), [1, 2, 4, 5]);
            assert_eq!(kinds(&e), [Expansion::Up, Expansion::Down]);
        }
    }

    #[test]
    fn the_ends_of_the_file_stop_an_expansion() {
        let mut e = sample(12, &[5]);
        assert!(e.expand(0, Direction::Down, EXPANSION_STEP));
        assert_eq!(kinds(&e), [Expansion::Up]);
        assert!(!e.expand(0, Direction::Down, EXPANSION_STEP));
        assert!(e.expand(0, Direction::Up, EXPANSION_STEP));
        assert!(!e.can_expand_whole());
        assert_whole(&e, 12);
    }

    #[test]
    fn expands_the_whole_file() {
        for changed in [&[50][..], &[1, 100], &[3, 5, 60, 99]] {
            let mut e = sample(100, changed);
            assert!(e.expand_whole());
            assert_whole(&e, 100);
            assert!(!e.expand_whole());
        }
    }

    #[test]
    fn numbers_follow_added_and_deleted_lines() {
        let diff = parse_unified_diff("@@ -2,1 +2,3 @@\n b\n+x\n+y\n");
        let mut e = Expandable::new(&diff, "a\nb\nc\n", "a\r\nb\nx\ny\nc").unwrap();
        assert!(e.expand_whole());
        let numbers: Vec<_> = e.shown().diff.lines[1..].iter().map(|l| (l.text.clone(), l.old_number, l.new_number)).collect();
        assert_eq!(numbers.first().unwrap(), &("a".into(), Some(1), Some(1)));
        assert_eq!(numbers.last().unwrap(), &("c".into(), Some(3), Some(5)));
    }

    #[test]
    fn some_diffs_have_nothing_to_expand() {
        let added = parse_unified_diff("@@ -0,0 +1,2 @@\n+a\n+b\n");
        assert_eq!(kinds(&Expandable::new(&added, "", "a\nb\n").unwrap()), [Expansion::None]);
        let deleted = parse_unified_diff("@@ -1 +0,0 @@\n-a\n");
        assert_eq!(Expandable::new(&deleted, "a\n", ""), None);
        assert_eq!(Expandable::new(&FileDiff::default(), "a", "a"), None);
    }
}
