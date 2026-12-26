// Monospace arithmetic for the diff's text (DiffTextLayout.swift): how many
// columns a line takes, tabs and wide characters included, and where it
// wraps. A line's continuations hang under its first character that isn't
// a space, two columns further in, at most halfway across.

use std::ops::Range;

const CONTINUATION_INDENT: usize = 2;
/// Longer lines aren't compared with their pair.
const MAX_COMPARED_LENGTH: usize = 1024;

/// The columns a character takes.
fn width(c: char) -> usize {
    match c as u32 {
        0x20..=0x7E => 1,
        0..=0x9F => 0,
        0xAD => 1,
        // Combining marks, joiners, and direction marks.
        0x300..=0x36F | 0x483..=0x489 | 0x591..=0x5BD | 0x610..=0x61A | 0x64B..=0x65F | 0x1160..=0x11FF | 0x1AB0..=0x1AFF
        | 0x1DC0..=0x1DFF | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0x20D0..=0x20FF
        | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0xFEFF => 0,
        0x1100..=0x115F | 0x231A..=0x231B | 0x2329..=0x232A | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615
        | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA
        | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757
        | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55 | 0x2E80..=0x303E | 0x3041..=0x4DBF | 0x4E00..=0xA4CF
        | 0xA960..=0xA97F | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE10..=0xFE19 | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6
        | 0x16FE0..=0x18CFF | 0x1B000..=0x1B2FF | 0x1F004 | 0x1F0CF | 0x1F18E | 0x1F191..=0x1F19A | 0x1F200..=0x1F251
        | 0x1F300..=0x1F64F | 0x1F680..=0x1F6FF | 0x1F7E0..=0x1F7EB | 0x1F90C..=0x1F9FF | 0x1FA70..=0x1FAFF | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

/// The columns `text` takes, a tab advancing to the next stop.
pub fn columns(text: &str, tab: usize) -> usize {
    if text.bytes().all(|b| (0x20..0x7F).contains(&b)) {
        return text.len();
    }
    text.chars().fold(0, |at, c| if c == '\t' { at + tab - at % tab } else { at + width(c) })
}

/// A visual line: its bytes in the laid-out text, and the columns it's
/// indented by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub range: Range<usize>,
    pub indent: usize,
}

/// A line as drawn: its text with tabs as spaces, and its visual lines.
#[derive(Clone, Debug)]
pub struct Laid {
    pub text: String,
    pub parts: Vec<Part>,
    /// Where each tab ends in the original and how far the text after it
    /// moved along.
    shifts: Vec<(usize, usize)>,
}

impl Laid {
    /// Lays `text` out in lines of `per_line` columns.
    pub fn new(text: &str, tab: usize, per_line: usize) -> Self {
        let per_line = per_line.max(1);
        let leading: &str = &text[..text.len() - text.trim_start_matches([' ', '\t']).len()];
        let indent = (columns(leading, tab) + CONTINUATION_INDENT).min(per_line / 2);
        let mut out = String::with_capacity(text.len());
        let (mut parts, mut shifts) = (Vec::new(), Vec::new());
        let (mut start, mut start_column, mut column) = (0, 0, 0);
        for (at, c) in text.char_indices() {
            let is_tab = c == '\t';
            let mut w = if is_tab { tab - column % tab } else { width(c) };
            if w > 0 && column > start_column && column.saturating_add(w) > per_line {
                if is_tab && column < per_line {
                    // A tab stops at the end of its line.
                    w = per_line - column;
                } else {
                    parts.push(Part { range: start..out.len(), indent: start_column });
                    start = out.len();
                    (column, start_column) = (indent, indent);
                    if is_tab {
                        w = (tab - column % tab).min(per_line - column).max(1);
                    }
                }
            }
            if is_tab {
                out.extend(std::iter::repeat_n(' ', w));
                shifts.push((at + 1, out.len() - (at + 1)));
            } else {
                out.push(c);
            }
            column += w;
        }
        parts.push(Part { range: start..out.len(), indent: start_column });
        Laid { text: out, parts, shifts }
    }

    /// How many visual lines `text` takes.
    pub fn count(text: &str, tab: usize, per_line: usize) -> usize {
        if columns(text, tab) <= per_line { 1 } else { Laid::new(text, tab, per_line).parts.len() }
    }

    /// Where a byte of the original text is in the laid-out one.
    pub fn place(&self, at: usize) -> usize {
        let after = self.shifts.partition_point(|(end, _)| *end <= at);
        at + if after == 0 { 0 } else { self.shifts[after - 1].1 }
    }

    /// The byte of `text`, which this lays out, nearest a column of a visual
    /// line.
    pub fn nearest(&self, text: &str, part: usize, column: f32) -> usize {
        let Some(line) = self.parts.get(part) else { return text.len() };
        let mut left = line.indent as f32;
        for (at, c) in text.char_indices() {
            let start = self.place(at);
            if start < line.range.start {
                continue;
            }
            if start >= line.range.end {
                return at;
            }
            let end = at + c.len_utf8();
            let w = if c == '\t' { self.place(end) - start } else { width(c) } as f32;
            if column < left + w / 2. {
                return at;
            }
            left += w;
        }
        text.len()
    }

    /// The part of an original range that's on a visual line, in bytes from
    /// that line's start.
    pub fn within(&self, range: &Range<usize>, part: usize) -> Option<Range<usize>> {
        let line = &self.parts[part].range;
        let start = self.place(range.start).max(line.start);
        let end = self.place(range.end).min(line.end);
        (start < end).then(|| start - line.start..end - line.start)
    }
}

/// What changed between a deleted line and the added one that replaced it:
/// all between their common start and their common end.
pub fn changed_ranges(old: &str, new: &str) -> Option<(Range<usize>, Range<usize>)> {
    let is_long = |s: &str| s.len() >= MAX_COMPARED_LENGTH && s.encode_utf16().count() >= MAX_COMPARED_LENGTH;
    if is_long(old) || is_long(new) {
        return None;
    }
    let start: usize = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    let end: usize = old[start..].chars().rev().zip(new[start..].chars().rev()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    Some((start..old.len() - end, start..new.len() - end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(laid: &Laid) -> Vec<(usize, &str)> {
        laid.parts.iter().map(|p| (p.indent, &laid.text[p.range.clone()])).collect()
    }

    #[test]
    fn wraps_under_the_first_character() {
        let laid = Laid::new("  abcdefghij", 4, 8);
        assert_eq!(shown(&laid), [(0, "  abcdef"), (4, "ghij")]);
        assert_eq!(Laid::count("  abcdefghij", 4, 8), 2);
    }

    #[test]
    fn a_wide_character_that_does_not_fit_moves_on() {
        assert_eq!(shown(&Laid::new("abc漢d", 4, 4)), [(0, "abc"), (2, "漢"), (2, "d")]);
    }

    #[test]
    fn places_text_after_tabs() {
        let laid = Laid::new("\ta\tb", 4, usize::MAX);
        assert_eq!(laid.text, "    a   b");
        assert_eq!(laid.within(&(1..2), 0), Some(4..5));
        assert_eq!(laid.within(&(3..4), 0), Some(8..9));
    }

    #[test]
    fn a_range_splits_over_visual_lines() {
        let laid = Laid::new("abcdefgh", 4, 4);
        assert_eq!(shown(&laid), [(0, "abcd"), (2, "ef"), (2, "gh")]);
        assert_eq!(laid.within(&(2..5), 0), Some(2..4));
        assert_eq!(laid.within(&(2..5), 1), Some(0..1));
        assert_eq!(laid.within(&(2..5), 2), None);
    }

    #[test]
    fn a_column_finds_the_nearest_character() {
        let text = "\ta漢b";
        let laid = Laid::new(text, 4, usize::MAX);
        let near = |column| laid.nearest(text, 0, column);
        assert_eq!([near(-3.), near(1.9), near(2.1), near(4.6), near(5.9), near(6.1), near(99.)], [0, 0, 1, 2, 2, 5, 6]);
        // On a continuation, columns count from its indent.
        let laid = Laid::new("abcdefgh", 4, 4);
        assert_eq!([laid.nearest("abcdefgh", 1, 0.), laid.nearest("abcdefgh", 1, 3.2), laid.nearest("abcdefgh", 1, 9.)], [4, 5, 6]);
    }

    #[test]
    fn finds_what_changed_in_a_pair() {
        assert_eq!(changed_ranges("let a = 1;", "let bc = 1;"), Some((4..5, 4..6)));
        // The common start isn't counted again as a common end.
        assert_eq!(changed_ranges("aa", "aaa"), Some((2..2, 2..3)));
        assert_eq!(changed_ranges("é", "è"), Some((0..2, 0..2)));
        assert_eq!(changed_ranges(&"a".repeat(1024), "b"), None);
    }
}
