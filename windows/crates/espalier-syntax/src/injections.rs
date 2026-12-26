// Where a language injects another (Markdown's code blocks hold the language
// they name, HTML's scripts hold JavaScript), and the ranges the injected
// language parses (InjectionRanges, after tree-sitter's
// `HighlightIterLayer::intersect_ranges`).

use tree_sitter::{Node, Point, Query, QueryMatch, Range};

use crate::languages::{injected_language, LanguageId};

/// Languages the queries name that there's no grammar for.
const UNSUPPORTED: [&str; 6] = ["regex", "jsdoc", "phpdoc", "comment", "latex", "glimmer"];

const FAR: Point = Point { row: usize::MAX, column: usize::MAX };

/// The whole document, as a parent's range.
pub const DOCUMENT: Range = Range { start_byte: 0, end_byte: usize::MAX, start_point: Point { row: 0, column: 0 }, end_point: FAR };

pub struct InjectionQuery {
    /// The patterns whose nodes are parsed one by one.
    pub separate: Option<Query>,
    /// The patterns whose nodes are parsed together, as one document.
    pub combined: Option<Query>,
}

pub struct Site<'tree> {
    pub language: LanguageId,
    pub content: Node<'tree>,
    pub includes_children: bool,
}

impl InjectionQuery {
    pub fn new(language: &tree_sitter::Language, source: &str) -> Result<Option<Self>, tree_sitter::QueryError> {
        let (mut separate, mut combined) = (Query::new(language, source)?, Query::new(language, source)?);
        if separate.capture_index_for_name("injection.content").is_none() {
            return Ok(None);
        }
        let (mut uses_separate, mut uses_combined) = (false, false);
        for pattern in 0..separate.pattern_count() {
            let settings = separate.property_settings(pattern);
            let is_combined = settings.iter().any(|p| &*p.key == "injection.combined");
            let fixed = settings.iter().find(|p| &*p.key == "injection.language").and_then(|p| p.value.as_deref());
            let is_useless = fixed.is_some_and(|name| supported(name).is_none());
            if is_combined || is_useless {
                separate.disable_pattern(pattern);
            } else {
                uses_separate = true;
            }
            if !is_combined || is_useless {
                combined.disable_pattern(pattern);
            } else {
                uses_combined = true;
            }
        }
        Ok((uses_separate || uses_combined)
            .then(|| Self { separate: uses_separate.then_some(separate), combined: uses_combined.then_some(combined) }))
    }
}

fn supported(name: &str) -> Option<LanguageId> {
    if UNSUPPORTED.contains(&name.to_lowercase().as_str()) { None } else { injected_language(name) }
}

/// What a match injects: the language it names or its pattern sets.
pub fn site<'tree>(query: &Query, found: &QueryMatch<'_, 'tree>, source: &[u8]) -> Option<Site<'tree>> {
    let node = |name| query.capture_index_for_name(name).and_then(|i| found.captures.iter().find(|c| c.index == i)).map(|c| c.node);
    let content = node("injection.content")?;
    let settings = query.property_settings(found.pattern_index);
    let named = node("injection.language").and_then(|n| n.utf8_text(source).ok());
    let name = named.or_else(|| settings.iter().find(|p| &*p.key == "injection.language").and_then(|p| p.value.as_deref()))?;
    let includes_children = settings.iter().any(|p| &*p.key == "injection.include-children");
    Some(Site { language: supported(name)?, content, includes_children })
}

/// The parts of `nodes` within `parents`, without the nodes' named children
/// unless they're included. Anonymous children stay in: Markdown's inline
/// nodes have their punctuation as anonymous children, which the inline
/// grammar needs.
pub fn intersect(parents: &[Range], nodes: &[Node], includes_children: bool) -> Vec<Range> {
    let mut result = Vec::new();
    let mut parents = parents.iter();
    let Some(mut parent) = parents.next() else { return result };
    for node in nodes {
        let mut preceding = Range { start_byte: 0, end_byte: node.start_byte(), start_point: Point { row: 0, column: 0 }, end_point: node.start_position() };
        let following = Range { start_byte: node.end_byte(), end_byte: usize::MAX, start_point: node.end_position(), end_point: FAR };
        let children: Vec<Range> = if includes_children { Vec::new() } else { node.named_children(&mut node.walk()).map(|c| c.range()).collect() };
        for excluded in children.into_iter().chain([following]) {
            let mut range = Range {
                start_byte: preceding.end_byte,
                end_byte: excluded.start_byte,
                start_point: preceding.end_point,
                end_point: excluded.start_point,
            };
            preceding = excluded;
            if range.end_byte < parent.start_byte {
                continue;
            }
            while parent.start_byte <= range.end_byte {
                if parent.end_byte > range.start_byte {
                    if range.start_byte < parent.start_byte {
                        (range.start_byte, range.start_point) = (parent.start_byte, parent.start_point);
                    }
                    if parent.end_byte < range.end_byte {
                        if range.start_byte < parent.end_byte {
                            result.push(Range { end_byte: parent.end_byte, end_point: parent.end_point, ..range });
                        }
                        (range.start_byte, range.start_point) = (parent.end_byte, parent.end_point);
                    } else {
                        if range.start_byte < range.end_byte {
                            result.push(range);
                        }
                        break;
                    }
                }
                match parents.next() {
                    Some(next) => parent = next,
                    None => return result,
                }
            }
        }
    }
    result
}
