// Which identifiers are local variables, so that highlight patterns marked
// `(#is-not? local)` skip them: JavaScript's queries use it for `require`
// and `console`, Ruby's to tell a method call without arguments from a
// variable (LocalVariables, after tree-sitter's highlight/src/lib.rs).

use std::collections::{HashMap, HashSet};

use streaming_iterator::StreamingIterator;
use tree_sitter::{Node, Query, QueryCursor, Tree};

/// A node by its place: where it starts and ends.
pub type NodeKey = (usize, usize);

pub fn key(node: Node) -> NodeKey {
    (node.start_byte(), node.end_byte())
}

struct Scope<'a> {
    inherits: bool,
    end: usize,
    /// Where each definition's value ends: a name isn't local within it.
    definitions: HashMap<&'a [u8], Vec<usize>>,
}

pub fn analyze(query: &Query, tree: &Tree, source: &[u8], end: usize) -> HashSet<NodeKey> {
    let mut locals = HashSet::new();
    let index = |name| query.capture_index_for_name(name);
    let (scope, definition) = (index("local.scope"), index("local.definition"));
    let (value, reference) = (index("local.definition-value"), index("local.reference"));
    if definition.is_none() && reference.is_none() {
        return locals;
    }
    let mut scopes = vec![Scope { inherits: false, end: usize::MAX, definitions: HashMap::new() }];
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(0..end);
    let mut captures = cursor.captures(query, tree.root_node(), source);
    while let Some((found, at)) = captures.next() {
        let capture = found.captures[*at];
        let range = capture.node.byte_range();
        while scopes.len() > 1 && range.start > scopes[scopes.len() - 1].end {
            scopes.pop();
        }
        let is = |index: Option<u32>| index == Some(capture.index);
        let name = &source[range.clone()];
        if is(scope) {
            let setting = query.property_settings(found.pattern_index).iter().find(|p| &*p.key == "local.scope-inherits");
            let inherits = setting.and_then(|p| p.value.as_deref()).is_none_or(|v| v == "true");
            scopes.push(Scope { inherits, end: range.end, definitions: HashMap::new() });
        } else if is(definition) {
            let value_end = found.captures.iter().find(|c| Some(c.index) == value).map_or(0, |c| c.node.end_byte());
            if let Some(scope) = scopes.last_mut() {
                scope.definitions.entry(name).or_default().push(value_end);
            }
            locals.insert(key(capture.node));
        } else if is(reference) && !locals.contains(&key(capture.node)) {
            for scope in scopes.iter().rev() {
                if scope.definitions.get(name).is_some_and(|ends| ends.iter().any(|end| range.start >= *end)) {
                    locals.insert(key(capture.node));
                    break;
                }
                if !scope.inherits {
                    break;
                }
            }
        }
    }
    locals
}
