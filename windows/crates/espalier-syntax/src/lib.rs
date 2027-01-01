// Syntax color for diffs: tree-sitter grammars and their highlight queries
// (EspalierSyntax on the Mac). It takes a file's lines and the lines the
// diff shows, and gives colored byte ranges for those lines only.
//
// Overlapping captures resolve as in tree-sitter's highlighter: they apply
// in the order the query cursor gives them, each over the ones before it. An
// injected language's colors go over the language it's in, and emphasis in
// Markdown keeps the color around it.

mod categories;
mod engine;
mod injections;
mod languages;
mod locals;

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

pub use languages::{grammar_for_path, Grammar};

/// How a token is colored (TokenStyle). Plain text has no token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenStyle {
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Function,
    OperatorOrPunctuation,
}

/// A line's tokens: byte ranges in the line, in order.
pub type LineTokens = Vec<(Range<usize>, TokenStyle)>;

/// Only this much of a file is colored.
pub const MAX_CONTENT_LENGTH: usize = 1024 * 1024;

/// The tokens of the lines in `wanted` (from 0) of the file at `path`. A
/// language there's no grammar for gives none.
pub fn highlight(lines: &[&str], path: &str, wanted: &BTreeSet<usize>) -> HashMap<usize, LineTokens> {
    let Some(grammar) = grammar_for_path(path) else { return HashMap::new() };
    let mut length = 0;
    let within = lines
        .iter()
        .take_while(|line| {
            let fits = length < MAX_CONTENT_LENGTH;
            length += line.len() + 1;
            fits
        })
        .count();
    let wanted: Vec<usize> = wanted.range(..within).copied().collect();
    if wanted.is_empty() {
        return HashMap::new();
    }
    engine::highlight(&lines[..within], grammar.id(), &wanted)
}

#[cfg(test)]
mod tests;
