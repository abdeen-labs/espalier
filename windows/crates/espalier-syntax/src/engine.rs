// Parses with tree-sitter and paints the highlight queries' captures
// (SyntaxHighlightEngine, HighlightRun).

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use streaming_iterator::StreamingIterator;
use tree_sitter::{Node, Parser, QueryCursor, QueryPredicateArg, Range as TreeRange, Tree};

use crate::categories::Paint;
use crate::injections::{self, DOCUMENT};
use crate::languages::{compiled, CompiledLanguage, LanguageId};
use crate::locals::{self, key};
use crate::{LineTokens, TokenStyle};

/// How many languages deep injections go.
const MAXIMUM_DEPTH: usize = 3;
/// Wanted lines closer than this are painted together.
const SPAN_GAP: usize = 16;

pub fn highlight(lines: &[&str], language: LanguageId, wanted: &[usize]) -> HashMap<usize, LineTokens> {
    let Some(language) = compiled(language) else { return HashMap::new() };
    let mut run = Run::new(lines, wanted);
    if let Some(tree) = run.parse_root(&language) {
        run.paint(&language, &tree, None, 0);
    }
    run.tokens()
}

struct Run<'a> {
    text: String,
    lines: &'a [&'a str],
    /// Where each line starts, and past the end, where one more would.
    starts: Vec<usize>,
    wanted: &'a [usize],
    /// The wanted lines' stretches of the text.
    spans: Vec<Range<usize>>,
    parser: Parser,
    /// What each byte was painted, within the spans.
    painted: Vec<Painted>,
    injected: HashSet<locals::NodeKey>,
}

#[derive(Clone, Copy, PartialEq)]
enum Painted {
    Not,
    Plain,
    Style(TokenStyle),
}

impl<'a> Run<'a> {
    fn new(lines: &'a [&'a str], wanted: &'a [usize]) -> Self {
        let mut starts = Vec::with_capacity(lines.len() + 1);
        let mut text = String::new();
        for line in lines {
            starts.push(text.len());
            text.push_str(line);
            text.push('\n');
        }
        starts.push(text.len());
        let mut spans: Vec<Range<usize>> = Vec::new();
        let mut last = None;
        for &line in wanted {
            let range = starts[line]..starts[line] + lines[line].len();
            match (last, spans.last_mut()) {
                (Some(last), Some(span)) if line - last <= SPAN_GAP => span.end = range.end,
                _ => spans.push(range),
            }
            last = Some(line);
        }
        let painted = vec![Painted::Not; text.len()];
        Self { text, lines, starts, wanted, spans, parser: Parser::new(), painted, injected: HashSet::new() }
    }

    fn parse(&mut self, language: &CompiledLanguage, ranges: &[TreeRange], end: usize) -> Option<Tree> {
        self.parser.set_language(&language.language).ok()?;
        self.parser.set_included_ranges(ranges).ok()?;
        self.parser.parse(&self.text.as_bytes()[..end], None)
    }

    /// Parses the file, or only its beginning when the wanted lines are all
    /// in it and it parses cleanly.
    fn parse_root(&mut self, language: &CompiledLanguage) -> Option<Tree> {
        if let Some(cut) = self.prefix_cut() {
            let tree = self.parse(language, &[], self.starts[cut]);
            if let Some(tree) = tree.filter(|t| !t.root_node().has_error()) {
                return Some(tree);
            }
        }
        self.parse(language, &[], self.text.len())
    }

    /// The line a long file can be cut at: the first after the wanted ones
    /// that follows a blank line and isn't indented.
    fn prefix_cut(&self) -> Option<usize> {
        let (count, last) = (self.lines.len(), *self.wanted.last()?);
        if count < 2_000 || last >= count / 2 {
            return None;
        }
        let is_space = |c: char| matches!(c, ' ' | '\t' | '\r' | '\x0C');
        (last + 2..count * 3 / 4).find(|&line| self.lines[line - 1].chars().all(is_space) && self.lines[line].chars().next().is_some_and(|c| !is_space(c)))
    }

    fn paint(&mut self, language: &CompiledLanguage, tree: &Tree, ranges: Option<&[TreeRange]>, depth: usize) {
        // An empty range would mean the whole file to the query cursor.
        let mut spans: Vec<Range<usize>> = self.spans.iter().filter(|s| !s.is_empty()).cloned().collect();
        if let Some(ranges) = ranges {
            spans = intersect(&spans, &ranges.iter().map(|r| r.start_byte..r.end_byte.min(self.text.len())).collect::<Vec<_>>());
        }
        let Some(end) = spans.last().map(|s| s.end) else { return };
        let source = self.text.as_bytes();
        let local = match &language.locals {
            Some(query) => locals::analyze(query, tree, source, end),
            None => HashSet::new(),
        };
        let query = &language.highlights;
        for span in &spans {
            let mut cursor = QueryCursor::new();
            cursor.set_byte_range(span.clone());
            let mut captures = cursor.captures(query, tree.root_node(), source);
            let mut previous: Option<Node> = None;
            while let Some((found, at)) = captures.next() {
                let capture = found.captures[*at];
                let paint = language.paints[capture.index as usize];
                let pattern = found.pattern_index;
                if paint == Paint::Ignored
                    || (language.skips_locals[pattern] && found.captures.iter().any(|c| local.contains(&key(c.node))))
                    || !passes_ancestry(query, found)
                {
                    continue;
                }
                // With the first pattern winning, a later pattern's capture
                // of the node just painted is dropped.
                if language.first_wins && previous == Some(capture.node) {
                    continue;
                }
                previous = Some(capture.node);
                let (start, end) = (capture.node.start_byte().max(span.start), capture.node.end_byte().min(span.end));
                if start >= end {
                    continue;
                }
                match paint {
                    Paint::Style(style) => self.painted[start..end].fill(Painted::Style(style)),
                    Paint::Plain => self.painted[start..end].fill(Painted::Plain),
                    Paint::Transparent | Paint::Ignored => {}
                }
            }
        }
        if depth < MAXIMUM_DEPTH {
            self.inject(language, tree, &spans, ranges.unwrap_or(&[DOCUMENT]), depth);
        }
    }

    fn inject(&mut self, language: &CompiledLanguage, tree: &Tree, spans: &[Range<usize>], parents: &[TreeRange], depth: usize) {
        let Some(query) = &language.injections else { return };
        // Each document to parse: its language and its nodes' ranges.
        let mut documents: Vec<(LanguageId, Vec<TreeRange>)> = Vec::new();
        let source = self.text.as_bytes();
        if let Some(combined) = &query.combined {
            // A pattern's nodes in one language make one document.
            let mut found_in: Vec<((usize, LanguageId), Vec<Node>, bool)> = Vec::new();
            let mut seen = HashSet::new();
            let mut cursor = QueryCursor::new();
            cursor.set_byte_range(0..self.spans.last().map_or(0, |s| s.end));
            let mut matches = cursor.matches(combined, tree.root_node(), source);
            while let Some(found) = matches.next() {
                let Some(site) = injections::site(combined, found, source).filter(|_| passes_ancestry(combined, found)) else { continue };
                if !seen.insert(key(site.content)) {
                    continue;
                }
                let id = (found.pattern_index, site.language);
                match found_in.iter_mut().find(|(other, ..)| *other == id) {
                    Some((_, nodes, _)) => nodes.push(site.content),
                    None => found_in.push((id, vec![site.content], site.includes_children)),
                }
            }
            for ((_, language), mut nodes, includes_children) in found_in {
                if nodes.iter().any(|n| self.touches_wanted(n.byte_range())) {
                    nodes.sort_by_key(|n| n.start_byte());
                    documents.push((language, injections::intersect(parents, &nodes, includes_children)));
                }
            }
        }
        if let Some(separate) = &query.separate {
            for span in spans {
                let mut cursor = QueryCursor::new();
                cursor.set_byte_range(span.clone());
                let mut matches = cursor.matches(separate, tree.root_node(), source);
                while let Some(found) = matches.next() {
                    let Some(site) = injections::site(separate, found, source).filter(|_| passes_ancestry(separate, found)) else { continue };
                    if self.injected.insert(key(site.content)) && self.touches_wanted(site.content.byte_range()) {
                        documents.push((site.language, injections::intersect(parents, &[site.content], site.includes_children)));
                    }
                }
            }
        }
        for (id, ranges) in documents {
            let Some(language) = compiled(id).filter(|_| !ranges.is_empty()) else { continue };
            if let Some(tree) = self.parse(&language, &ranges, self.text.len()) {
                self.paint(&language, &tree, Some(&ranges), depth + 1);
            }
        }
    }

    fn touches_wanted(&self, range: Range<usize>) -> bool {
        let first = self.wanted.partition_point(|&line| self.starts[line + 1] <= range.start);
        self.wanted.get(first).is_some_and(|&line| self.starts[line] < range.end.max(range.start + 1))
    }

    fn tokens(&self) -> HashMap<usize, LineTokens> {
        let mut result = HashMap::new();
        for &line in self.wanted {
            let start = self.starts[line];
            let mut tokens = LineTokens::new();
            for (at, painted) in self.painted[start..start + self.lines[line].len()].iter().enumerate() {
                let Painted::Style(style) = *painted else { continue };
                match tokens.last_mut() {
                    Some((range, last)) if *last == style && range.end == at => range.end += 1,
                    _ => tokens.push((at..at + 1, style)),
                }
            }
            if !tokens.is_empty() {
                result.insert(line, tokens);
            }
        }
        result
    }
}

/// Neovim's `has-ancestor?` and `has-parent?`, which Objective-C's queries
/// use. The binding evaluates the other predicates.
fn passes_ancestry(query: &tree_sitter::Query, found: &tree_sitter::QueryMatch) -> bool {
    query.general_predicates(found.pattern_index).iter().all(|predicate| {
        let (negated, name) = match predicate.operator.strip_prefix("not-") {
            Some(name) => (true, name),
            None => (false, &*predicate.operator),
        };
        let any_ancestor = match name {
            "has-ancestor?" => true,
            "has-parent?" => false,
            _ => return true,
        };
        let Some(QueryPredicateArg::Capture(capture)) = predicate.args.first() else { return true };
        let kinds: Vec<&str> = predicate.args[1..].iter().filter_map(|a| if let QueryPredicateArg::String(s) = a { Some(&**s) } else { None }).collect();
        found.captures.iter().filter(|c| c.index == *capture).all(|c| {
            let mut parent = c.node.parent();
            let mut has = false;
            while let Some(node) = parent {
                has = kinds.contains(&node.kind());
                parent = if has || !any_ancestor { None } else { node.parent() };
            }
            has != negated
        })
    })
}

/// The parts both lists cover. Each is in order.
fn intersect(a: &[Range<usize>], b: &[Range<usize>]) -> Vec<Range<usize>> {
    let (mut i, mut j) = (0, 0);
    let mut result = Vec::new();
    while i < a.len() && j < b.len() {
        let shared = a[i].start.max(b[j].start)..a[i].end.min(b[j].end);
        if !shared.is_empty() {
            result.push(shared);
        }
        if a[i].end <= b[j].end { i += 1 } else { j += 1 }
    }
    result
}
