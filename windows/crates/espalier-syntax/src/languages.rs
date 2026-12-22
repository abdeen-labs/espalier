// The languages there's color for: which one a file uses (Grammars), which
// query files each combines and in which order (LanguageSpec), and their
// compiled form, kept once made. A grammar's own patterns come after the
// ones it inherits, and Espalier's few own patterns last.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use tree_sitter::{Language, Query, QueryError};

use crate::categories::{paint, Paint};
use crate::injections::InjectionQuery;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LanguageId {
    Bash,
    C,
    Cpp,
    CSharp,
    Css,
    Go,
    Html,
    Java,
    JavaScript,
    Json,
    Kotlin,
    Lua,
    Markdown,
    ObjC,
    Php,
    Python,
    Ruby,
    Rust,
    Svelte,
    Swift,
    Toml,
    TypeScript,
    Tsx,
    Yaml,
    /// The text within Markdown's paragraphs.
    MarkdownInline,
}

/// A language files are written in, and the names that say so.
#[derive(Debug)]
pub struct Grammar {
    id: LanguageId,
    extensions: &'static [&'static str],
    names: &'static [&'static str],
}

impl Grammar {
    pub(crate) fn id(&self) -> LanguageId {
        self.id
    }
}

pub(crate) static ALL: [Grammar; 24] = [
    Grammar { id: LanguageId::Bash, extensions: &["sh", "bash", "zsh", "command"], names: &[".bashrc", ".bash_profile", ".zshrc", ".zprofile", ".profile"] },
    Grammar { id: LanguageId::C, extensions: &["c", "h"], names: &[] },
    Grammar { id: LanguageId::Cpp, extensions: &["cc", "cpp", "cxx", "c++", "hh", "hpp", "hxx", "h++", "ipp", "tpp", "inl"], names: &[] },
    Grammar { id: LanguageId::CSharp, extensions: &["cs", "csx"], names: &[] },
    Grammar { id: LanguageId::Css, extensions: &["css"], names: &[] },
    Grammar { id: LanguageId::Go, extensions: &["go"], names: &[] },
    Grammar { id: LanguageId::Html, extensions: &["html", "htm", "xhtml"], names: &[] },
    Grammar { id: LanguageId::Java, extensions: &["java"], names: &[] },
    Grammar { id: LanguageId::JavaScript, extensions: &["js", "mjs", "cjs", "jsx"], names: &[] },
    Grammar { id: LanguageId::Json, extensions: &["json", "geojson", "webmanifest"], names: &[".babelrc", ".eslintrc"] },
    Grammar { id: LanguageId::Kotlin, extensions: &["kt", "kts"], names: &[] },
    Grammar { id: LanguageId::Lua, extensions: &["lua"], names: &[] },
    Grammar { id: LanguageId::Markdown, extensions: &["md", "markdown", "mdown", "mkd"], names: &[] },
    Grammar { id: LanguageId::ObjC, extensions: &["m", "mm"], names: &[] },
    Grammar { id: LanguageId::Php, extensions: &["php", "phtml"], names: &[] },
    Grammar { id: LanguageId::Python, extensions: &["py", "pyi", "pyw"], names: &[] },
    Grammar { id: LanguageId::Ruby, extensions: &["rb", "rake", "gemspec"], names: &["Gemfile", "Rakefile", "Podfile", "Fastfile", "Brewfile"] },
    Grammar { id: LanguageId::Rust, extensions: &["rs"], names: &[] },
    Grammar { id: LanguageId::Svelte, extensions: &["svelte"], names: &[] },
    Grammar { id: LanguageId::Swift, extensions: &["swift"], names: &[] },
    Grammar { id: LanguageId::Toml, extensions: &["toml"], names: &["Cargo.lock", "Pipfile"] },
    Grammar { id: LanguageId::TypeScript, extensions: &["ts", "mts", "cts"], names: &[] },
    Grammar { id: LanguageId::Tsx, extensions: &["tsx"], names: &[] },
    Grammar { id: LanguageId::Yaml, extensions: &["yml", "yaml"], names: &[] },
];

/// The grammar for a file, by its name, then its extension.
pub fn grammar_for_path(path: &str) -> Option<&'static Grammar> {
    let name = path.rsplit('/').next().unwrap_or(path);
    if let Some(grammar) = ALL.iter().find(|g| g.names.contains(&name)) {
        return Some(grammar);
    }
    let (stem, extension) = name.rsplit_once('.')?;
    let extension = extension.to_lowercase();
    ALL.iter().find(|g| !stem.is_empty() && g.extensions.contains(&extension.as_str()))
}

/// The language an injection names: by a common alias, its own name, or a
/// file extension.
pub fn injected_language(name: &str) -> Option<LanguageId> {
    use LanguageId::*;
    let name = name.to_lowercase();
    Some(match name.as_str() {
        "markdown_inline" => MarkdownInline,
        "shell" | "console" | "shellscript" | "bash" => Bash,
        "c++" | "cpp" => Cpp,
        "c#" | "cs" | "csharp" => CSharp,
        "golang" => Go,
        "node" | "javascript" => JavaScript,
        "jsonc" | "json5" => Json,
        "objective-c" | "objectivec" | "obj-c" | "objc" => ObjC,
        "python3" | "py3" | "python" => Python,
        "markdown" => Markdown,
        "typescript" => TypeScript,
        "kotlin" => Kotlin,
        "ruby" => Ruby,
        "rust" => Rust,
        "yaml" => Yaml,
        _ => return grammar_for_path(&format!("file.{name}")).map(|g| g.id),
    })
}

const SWIFT_ADDITIONS: &str = r##"
(call_expression
  [
    (simple_identifier) @variable
    (navigation_expression
      (navigation_suffix (simple_identifier) @variable.member))
  ]
  (call_suffix (value_arguments "[")))
((call_expression
  (simple_identifier) @type)
 (#match? @type "^[A-Z]"))
"##;

const SVELTE_INJECTIONS: &str = r##"
((script_element
  (start_tag
    (attribute
      (attribute_name) @_attr
      (quoted_attribute_value (attribute_value) @_lang)))
  (raw_text) @injection.content)
 (#eq? @_attr "lang")
 (#any-of? @_lang "ts" "typescript")
 (#set! injection.language "typescript"))
((script_element
  (raw_text) @injection.content)
 (#set! injection.language "javascript"))
((style_element
  (raw_text) @injection.content)
 (#set! injection.language "css"))
((svelte_raw_text) @injection.content
 (#set! injection.language "javascript"))
"##;

const JAVASCRIPT_PARAMS: &str = include_str!("../queries/javascript-params.scm");
const CPP_INJECTIONS: &str = include_str!("../queries/cpp-injections.scm");
const PHP_INJECTIONS_TEXT: &str = include_str!("../queries/php-injections-text.scm");

/// A language's parser and its query texts, which are joined.
struct Sources {
    language: Language,
    highlights: Vec<&'static str>,
    injections: Vec<&'static str>,
    locals: Vec<&'static str>,
}

fn sources(id: LanguageId) -> Sources {
    use tree_sitter_c::HIGHLIGHT_QUERY as C;
    use tree_sitter_javascript as js;
    use tree_sitter_typescript as ts;
    let of = |language: Language, highlights: &[&'static str]| Sources { language, highlights: highlights.to_vec(), injections: vec![], locals: vec![] };
    let injecting = |mut sources: Sources, injections: &[&'static str]| {
        sources.injections = injections.to_vec();
        sources
    };
    let with_locals = |mut sources: Sources, locals: &[&'static str]| {
        sources.locals = locals.to_vec();
        sources
    };
    match id {
        LanguageId::Bash => of(tree_sitter_bash::LANGUAGE.into(), &[tree_sitter_bash::HIGHLIGHT_QUERY]),
        LanguageId::C => of(tree_sitter_c::LANGUAGE.into(), &[C]),
        LanguageId::Cpp => injecting(of(tree_sitter_cpp::LANGUAGE.into(), &[C, tree_sitter_cpp::HIGHLIGHT_QUERY]), &[CPP_INJECTIONS]),
        LanguageId::CSharp => of(tree_sitter_c_sharp::LANGUAGE.into(), &[tree_sitter_c_sharp::HIGHLIGHTS_QUERY]),
        LanguageId::Css => of(tree_sitter_css::LANGUAGE.into(), &[tree_sitter_css::HIGHLIGHTS_QUERY]),
        LanguageId::Go => of(tree_sitter_go::LANGUAGE.into(), &[tree_sitter_go::HIGHLIGHTS_QUERY]),
        LanguageId::Html => injecting(of(tree_sitter_html::LANGUAGE.into(), &[tree_sitter_html::HIGHLIGHTS_QUERY]), &[tree_sitter_html::INJECTIONS_QUERY]),
        LanguageId::Java => of(tree_sitter_java::LANGUAGE.into(), &[tree_sitter_java::HIGHLIGHTS_QUERY]),
        LanguageId::JavaScript => with_locals(
            injecting(of(js::LANGUAGE.into(), &[js::HIGHLIGHT_QUERY, js::JSX_HIGHLIGHT_QUERY, JAVASCRIPT_PARAMS]), &[js::INJECTIONS_QUERY]),
            &[js::LOCALS_QUERY],
        ),
        LanguageId::Json => of(tree_sitter_json::LANGUAGE.into(), &[tree_sitter_json::HIGHLIGHTS_QUERY]),
        LanguageId::Kotlin => of(tree_sitter_kotlin::LANGUAGE.into(), &[tree_sitter_kotlin::HIGHLIGHTS_QUERY]),
        LanguageId::Lua => with_locals(
            injecting(of(tree_sitter_lua::LANGUAGE.into(), &[tree_sitter_lua::HIGHLIGHTS_QUERY]), &[tree_sitter_lua::INJECTIONS_QUERY]),
            &[tree_sitter_lua::LOCALS_QUERY],
        ),
        LanguageId::Markdown => injecting(of(tree_sitter_md::LANGUAGE.into(), &[tree_sitter_md::HIGHLIGHT_QUERY_BLOCK]), &[tree_sitter_md::INJECTION_QUERY_BLOCK]),
        LanguageId::MarkdownInline => {
            injecting(of(tree_sitter_md::INLINE_LANGUAGE.into(), &[tree_sitter_md::HIGHLIGHT_QUERY_INLINE]), &[tree_sitter_md::INJECTION_QUERY_INLINE])
        }
        LanguageId::ObjC => with_locals(
            injecting(of(tree_sitter_objc::LANGUAGE.into(), &[C, tree_sitter_objc::HIGHLIGHTS_QUERY]), &[tree_sitter_objc::INJECTIONS_QUERY]),
            &[tree_sitter_objc::LOCALS_QUERY],
        ),
        LanguageId::Php => {
            injecting(of(tree_sitter_php::LANGUAGE_PHP.into(), &[tree_sitter_php::HIGHLIGHTS_QUERY]), &[tree_sitter_php::INJECTIONS_QUERY, PHP_INJECTIONS_TEXT])
        }
        LanguageId::Python => of(tree_sitter_python::LANGUAGE.into(), &[tree_sitter_python::HIGHLIGHTS_QUERY]),
        LanguageId::Ruby => with_locals(of(tree_sitter_ruby::LANGUAGE.into(), &[tree_sitter_ruby::HIGHLIGHTS_QUERY]), &[tree_sitter_ruby::LOCALS_QUERY]),
        LanguageId::Rust => injecting(of(tree_sitter_rust::LANGUAGE.into(), &[tree_sitter_rust::HIGHLIGHTS_QUERY]), &[tree_sitter_rust::INJECTIONS_QUERY]),
        LanguageId::Svelte => injecting(
            of(tree_sitter_svelte_ng::LANGUAGE.into(), &[tree_sitter_html::HIGHLIGHTS_QUERY, tree_sitter_svelte_ng::HIGHLIGHTS_QUERY]),
            &[SVELTE_INJECTIONS],
        ),
        LanguageId::Swift => with_locals(
            injecting(of(tree_sitter_swift::LANGUAGE.into(), &[tree_sitter_swift::HIGHLIGHTS_QUERY, SWIFT_ADDITIONS]), &[tree_sitter_swift::INJECTIONS_QUERY]),
            &[tree_sitter_swift::LOCALS_QUERY],
        ),
        LanguageId::Toml => of(tree_sitter_toml_ng::LANGUAGE.into(), &[tree_sitter_toml_ng::HIGHLIGHTS_QUERY]),
        LanguageId::TypeScript => {
            with_locals(of(ts::LANGUAGE_TYPESCRIPT.into(), &[js::HIGHLIGHT_QUERY, ts::HIGHLIGHTS_QUERY]), &[js::LOCALS_QUERY, ts::LOCALS_QUERY])
        }
        LanguageId::Tsx => with_locals(
            of(ts::LANGUAGE_TSX.into(), &[js::HIGHLIGHT_QUERY, js::JSX_HIGHLIGHT_QUERY, ts::HIGHLIGHTS_QUERY]),
            &[js::LOCALS_QUERY, ts::LOCALS_QUERY],
        ),
        LanguageId::Yaml => of(tree_sitter_yaml::LANGUAGE.into(), &[tree_sitter_yaml::HIGHLIGHTS_QUERY]),
    }
}

/// A language's parser and compiled queries.
pub struct CompiledLanguage {
    pub language: Language,
    pub highlights: Query,
    /// What each capture of `highlights` paints.
    pub paints: Vec<Paint>,
    /// Whether each pattern leaves out local variables.
    pub skips_locals: Vec<bool>,
    pub injections: Option<InjectionQuery>,
    pub locals: Option<Query>,
    /// For one node, the first pattern wins instead of the last: Go's and
    /// JSON's queries are written that way.
    pub first_wins: bool,
}

impl CompiledLanguage {
    pub(crate) fn new(id: LanguageId) -> Result<Self, QueryError> {
        let sources = sources(id);
        let language = sources.language;
        let highlights = Query::new(&language, &sources.highlights.join("\n"))?;
        let paints = highlights.capture_names().iter().map(|name| paint(name)).collect();
        let skips_locals: Vec<bool> = (0..highlights.pattern_count())
            .map(|p| highlights.property_predicates(p).iter().any(|(property, is)| !is && &*property.key == "local"))
            .collect();
        let locals = if skips_locals.contains(&true) && !sources.locals.is_empty() { Some(Query::new(&language, &sources.locals.join("\n"))?) } else { None };
        let injections = if sources.injections.is_empty() { None } else { InjectionQuery::new(&language, &sources.injections.join("\n"))? };
        let first_wins = matches!(id, LanguageId::Go | LanguageId::Json);
        Ok(Self { language, highlights, paints, skips_locals, injections, locals, first_wins })
    }
}

/// A language's compiled form, made the first time it's asked for.
pub fn compiled(id: LanguageId) -> Option<Arc<CompiledLanguage>> {
    type Slot = Arc<OnceLock<Option<Arc<CompiledLanguage>>>>;
    static CACHE: OnceLock<Mutex<HashMap<LanguageId, Slot>>> = OnceLock::new();
    // The lock is held only to find the slot, so one language's queries
    // don't wait for another's.
    let slot = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).entry(id).or_default().clone();
    slot.get_or_init(|| match CompiledLanguage::new(id) {
        Ok(language) => Some(Arc::new(language)),
        Err(error) => {
            eprintln!("Couldn't read {id:?}'s highlight queries: {error}");
            None
        }
    })
    .clone()
}
