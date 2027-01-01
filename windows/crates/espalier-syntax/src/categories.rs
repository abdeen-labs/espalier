// What the grammars' highlight queries call each piece of code (their
// capture names), reduced to the styles a theme colors (SyntaxCategory and
// TreeSitterHighlighter.style).

use crate::TokenStyle;

/// What a capture paints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    /// Nothing: a helper capture, or a name with no meaning here.
    Ignored,
    /// Plain text, over what's under it.
    Plain,
    /// Emphasis, which keeps the color under it.
    Transparent,
    Style(TokenStyle),
}

pub fn paint(name: &str) -> Paint {
    if name.starts_with('_') || name.starts_with("injection.") || name.starts_with("local.") || matches!(name, "spell" | "nospell" | "conceal") {
        return Paint::Ignored;
    }
    // The longest known part: "function.method.builtin" is a function.
    let mut candidate = name;
    loop {
        if let Some(paint) = known(candidate) {
            return paint;
        }
        match candidate.rfind('.') {
            Some(dot) => candidate = &candidate[..dot],
            None => return Paint::Ignored,
        }
    }
}

fn known(name: &str) -> Option<Paint> {
    use TokenStyle::*;
    let style = match name {
        "keyword" | "conditional" | "repeat" | "include" | "exception" | "storageclass" | "preproc" | "type.qualifier" => Keyword,
        "variable.builtin" | "parameter.builtin" | "tag" | "text.title" | "markup.heading" => Keyword,
        "string" | "character" | "string.escape" | "escape" | "text.literal" | "markup.raw" => String,
        "comment" | "text.uri" | "markup.link.url" => Comment,
        "number" | "float" | "constant.numeric" | "constant" | "constant.builtin" | "boolean" | "string.special.symbol" => Number,
        "type" | "constructor" | "namespace" | "module" | "attribute" | "tag.attribute" => Type,
        "function" | "method" | "text.reference" | "markup.link" | "markup.link.label" => Function,
        "keyword.conditional.ternary" | "operator" | "character.special" | "punctuation" | "delimiter" | "tag.delimiter" | "markup.list" => {
            OperatorOrPunctuation
        }
        "string.special.key" | "variable" | "parameter" | "variable.member" | "property" | "field" | "label" | "embedded" | "none" | "markup.quote" => {
            return Some(Paint::Plain);
        }
        "text.emphasis" | "text.strong" | "markup.italic" | "markup.strikethrough" | "markup.bold" => return Some(Paint::Transparent),
        _ => return None,
    };
    Some(Paint::Style(style))
}
