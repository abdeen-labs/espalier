// Ported from the Mac app's EspalierSyntaxTests: a small sample in every
// language, and how overlapping captures, injections, local variables and
// the lines asked for come out.

use std::collections::{BTreeSet, HashMap};

use super::*;
use TokenStyle::*;

type Check = (&'static str, Option<&'static str>, Option<TokenStyle>);

fn all(lines: &[&str], path: &str) -> HashMap<usize, LineTokens> {
    highlight(lines, path, &(0..lines.len()).collect())
}

/// Checks each piece of a sample: its text (within its context, when there's
/// one) and the style all of it gets.
fn check(extension: &str, text: &str, checks: &[Check]) {
    let lines: Vec<&str> = text.split('\n').collect();
    let tokens = all(&lines, &format!("sample.{extension}"));
    for (piece, context, style) in checks {
        let outer = context.unwrap_or(piece);
        let (line, at) = lines.iter().enumerate().find_map(|(i, l)| Some((i, l.find(outer)?))).unwrap_or_else(|| panic!("{extension}: no {outer}"));
        let start = at + outer.find(piece).unwrap();
        for byte in start..start + piece.len() {
            let found = tokens.get(&line).and_then(|t| t.iter().find(|(r, _)| r.contains(&byte))).map(|(_, s)| *s);
            assert_eq!(found, *style, "{extension}: {piece:?} in {:?}", lines[line]);
        }
    }
}

#[test]
fn every_languages_queries_compile() {
    for grammar in &languages::ALL {
        let id = grammar.id();
        languages::CompiledLanguage::new(id).unwrap_or_else(|e| panic!("{id:?}: {e}"));
    }
    languages::CompiledLanguage::new(languages::LanguageId::MarkdownInline).unwrap();
}

#[test]
fn bash() {
    check(
        "sh",
        r##"#!/bin/bash
# Greets someone.
greet() {
  local name="$1"
  if [ -n "$name" ]; then echo "Hello, $name" 2>/dev/null; fi
}"##,
        &[
            ("if", None, Some(Keyword)),
            ("then", None, Some(Keyword)),
            ("fi", None, Some(Keyword)),
            ("\"Hello, ", None, Some(String)),
            ("# Greets someone.", None, Some(Comment)),
            ("2", Some("2>"), Some(Number)),
            ("greet", None, Some(Function)),
            ("echo", None, Some(Function)),
        ],
    );
}

#[test]
fn c() {
    check(
        "c",
        r##"#include <stdio.h>
/* Adds numbers. */
static int add(int a, int b) {
    return a + b; // sum
}
int main(void) { printf("%d\n", add(1, 2)); return 0; }"##,
        &[
            ("#include", None, Some(Keyword)),
            ("static", None, Some(Keyword)),
            ("return", None, Some(Keyword)),
            ("<stdio.h>", None, Some(String)),
            ("\"%d", None, Some(String)),
            ("/* Adds numbers. */", None, Some(Comment)),
            ("// sum", None, Some(Comment)),
            ("1", None, Some(Number)),
            ("int", None, Some(Type)),
            ("add", None, Some(Function)),
            ("printf", None, Some(Function)),
        ],
    );
}

#[test]
fn cpp() {
    check(
        "cpp",
        r##"#include <vector>
namespace app {
// A counter.
class Counter {
public:
    explicit Counter(int start) : value(start) {}
    int next() { return ++value; }
private:
    int value = 0;
};
}
auto counter = app::Counter(1);"##,
        &[
            ("namespace", None, Some(Keyword)),
            ("class", None, Some(Keyword)),
            ("public", None, Some(Keyword)),
            ("#include", None, Some(Keyword)),
            ("<vector>", None, Some(String)),
            ("// A counter.", None, Some(Comment)),
            ("0", None, Some(Number)),
            ("int", None, Some(Type)),
            ("auto", None, Some(Type)),
            ("next", None, Some(Function)),
        ],
    );
}

#[test]
fn csharp() {
    check(
        "cs",
        r##"using System;
// Greets.
public class Greeter {
    private int count = 42;
    public string Greet(string name) => $"Hello, {name}";
}"##,
        &[
            ("using", None, Some(Keyword)),
            ("public", None, Some(Keyword)),
            ("class", None, Some(Keyword)),
            ("Hello, ", None, Some(String)),
            ("// Greets.", None, Some(Comment)),
            ("42", None, Some(Number)),
            ("Greeter", None, Some(Type)),
            ("int", None, Some(Type)),
            ("Greet", Some("string Greet"), Some(Function)),
        ],
    );
}

#[test]
fn css() {
    check(
        "css",
        r##"/* Buttons */
.button:hover > a {
  color: #fff;
  margin: 4px 0;
  font-family: "Helvetica", sans-serif;
  background: rgba(0, 0, 0, 0.5);
}
@media (max-width: 600px) { a { display: none; } }"##,
        &[
            ("@media", None, Some(Keyword)),
            ("\"Helvetica\"", None, Some(String)),
            ("/* Buttons */", None, Some(Comment)),
            ("4", None, Some(Number)),
            ("px", None, Some(Type)),
            ("rgba", None, Some(Function)),
            ("a", Some("> a"), Some(Keyword)),
            ("hover", None, Some(Type)),
            ("color", None, None),
        ],
    );
}

#[test]
fn go() {
    check(
        "go",
        r##"package main

import "fmt"

// Point is a point.
type Point struct{ X, Y int }

func (p Point) Sum() int { return p.X + p.Y }

func main() {
	p := Point{1, 2}
	fmt.Println("sum:", p.Sum(), 3.5)
}"##,
        &[
            ("package", None, Some(Keyword)),
            ("func", None, Some(Keyword)),
            ("return", None, Some(Keyword)),
            ("\"fmt\"", None, Some(String)),
            ("// Point is a point.", None, Some(Comment)),
            ("3.5", None, Some(Number)),
            ("Point", Some("type Point"), Some(Type)),
            ("int", Some("Y int"), Some(Type)),
            ("Sum", None, Some(Function)),
            ("main", Some("func main"), Some(Function)),
            ("Println", None, Some(Function)),
        ],
    );
}

#[test]
fn html() {
    check(
        "html",
        r##"<!DOCTYPE html>
<!-- A page -->
<html lang="en">
<head><style>body { color: red; }</style></head>
<body><script>const answer = 42;</script><p class="a">Hi</p></body>
</html>"##,
        &[
            ("html", Some("<html"), Some(Keyword)),
            ("lang", None, Some(Type)),
            ("en", Some("lang=\"en\""), Some(String)),
            ("<!-- A page -->", None, Some(Comment)),
            ("color", None, None),
            ("const", None, Some(Keyword)),
            ("42", None, Some(Number)),
        ],
    );
}

#[test]
fn java() {
    check(
        "java",
        r##"package app;
// A greeter.
public class Greeter {
    private static final int LIMIT = 10;
    public String greet(String name) { return "Hello, " + name; }
}"##,
        &[
            ("package", None, Some(Keyword)),
            ("public", None, Some(Keyword)),
            ("return", None, Some(Keyword)),
            ("\"Hello, \"", None, Some(String)),
            ("// A greeter.", None, Some(Comment)),
            ("10", None, Some(Number)),
            ("String", None, Some(Type)),
            ("int", Some("final int"), Some(Type)),
            ("greet", Some("String greet"), Some(Function)),
            ("LIMIT", None, Some(Number)),
        ],
    );
}

#[test]
fn javascript() {
    check(
        "js",
        r##"import { readFile } from 'fs'
// Reads a file.
export async function load(path) {
  const text = await readFile(path, 'utf8')
  return text.length > 0x10 ? text : null
}
class Store extends Map {}
const element = <div className="x">{load('a')}</div>"##,
        &[
            ("import", None, Some(Keyword)),
            ("async", None, Some(Keyword)),
            ("const", None, Some(Keyword)),
            ("'fs'", None, Some(String)),
            ("// Reads a file.", None, Some(Comment)),
            ("0x10", None, Some(Number)),
            ("Store", None, Some(Type)),
            ("load", None, Some(Function)),
            ("readFile", Some("await readFile"), Some(Function)),
            ("null", None, Some(Number)),
            ("div", None, Some(Keyword)),
            ("className", None, Some(Type)),
        ],
    );
}

#[test]
fn json() {
    check(
        "json",
        r##"{
  "name": "espalier",
  "version": 3,
  "private": true,
  "tags": [null, "a\nb"]
}"##,
        &[
            ("\"name\"", None, None),
            ("\"espalier\"", None, Some(String)),
            ("3", None, Some(Number)),
            ("true", None, Some(Number)),
            ("null", None, Some(Number)),
            ("\\n", None, Some(String)),
        ],
    );
}

#[test]
fn kotlin() {
    check(
        "kt",
        r##"package app
// A greeter.
class Greeter(private val name: String) {
    fun greet(times: Int = 2): String = "Hello, $name".repeat(times)
}
fun main() { println(Greeter("x").greet()) }"##,
        &[
            ("class", None, Some(Keyword)),
            ("fun", None, Some(Keyword)),
            ("val", None, Some(Keyword)),
            ("\"Hello, ", None, Some(String)),
            ("// A greeter.", None, Some(Comment)),
            ("2", None, Some(Number)),
            ("String", None, Some(Type)),
            ("greet", Some("fun greet"), Some(Function)),
            ("println", None, Some(Function)),
        ],
    );
}

#[test]
fn lua() {
    check(
        "lua",
        r##"-- Adds numbers.
local function add(a, b)
  return a + b
end
local t = { name = "x", count = 3 }
print(add(1, 2), t.name)"##,
        &[
            ("local", None, Some(Keyword)),
            ("function", None, Some(Keyword)),
            ("return", None, Some(Keyword)),
            ("end", None, Some(Keyword)),
            ("\"x\"", None, Some(String)),
            ("-- Adds numbers.", None, Some(Comment)),
            ("3", None, Some(Number)),
            ("add", None, Some(Function)),
            ("print", None, Some(Function)),
        ],
    );
}

#[test]
fn markdown() {
    check(
        "md",
        r##"# Title

Some *emphasis*, `code`, and a [link](https://example.com).

```swift
let answer = 42 // one
```"##,
        &[
            ("Title", None, Some(Keyword)),
            ("code", None, Some(String)),
            ("link", None, Some(Function)),
            ("https://example.com", None, Some(Comment)),
            ("emphasis", None, None),
            ("let", None, Some(Keyword)),
            ("42", None, Some(Number)),
            ("// one", None, Some(Comment)),
        ],
    );
}

#[test]
fn objc() {
    check(
        "m",
        r##"#import <Foundation/Foundation.h>
// A greeter.
@interface Greeter : NSObject
- (NSString *)greet:(NSString *)name;
@end
@implementation Greeter
- (NSString *)greet:(NSString *)name { return [NSString stringWithFormat:@"Hello, %@ %d", name, 42]; }
@end"##,
        &[
            ("@interface", None, Some(Keyword)),
            ("@end", None, Some(Keyword)),
            ("return", None, Some(Keyword)),
            ("\"Hello, %@ %d\"", None, Some(String)),
            ("// A greeter.", None, Some(Comment)),
            ("42", None, Some(Number)),
            ("Greeter", Some("@interface Greeter"), Some(Type)),
            ("greet", Some("*)greet"), Some(Function)),
        ],
    );
}

#[test]
fn php() {
    check(
        "php",
        r##"<?php
// A greeter.
function greet(string $name): string {
    return "Hello, " . $name . 42;
}
echo greet('x');"##,
        &[
            ("function", None, Some(Keyword)),
            ("return", None, Some(Keyword)),
            ("echo", None, Some(Keyword)),
            ("\"Hello, \"", None, Some(String)),
            ("// A greeter.", None, Some(Comment)),
            ("42", None, Some(Number)),
            ("string", None, Some(Type)),
            ("greet", Some("function greet"), Some(Function)),
        ],
    );
}

#[test]
fn python() {
    check(
        "py",
        r##"import os
# Greets someone.
class Greeter:
    def greet(self, name: str) -> str:
        return f"Hello, {name}" * 2
print(Greeter().greet("x"), None)"##,
        &[
            ("import", None, Some(Keyword)),
            ("class", None, Some(Keyword)),
            ("def", None, Some(Keyword)),
            ("return", None, Some(Keyword)),
            ("\"x\"", None, Some(String)),
            ("f\"Hello, ", None, Some(String)),
            ("# Greets someone.", None, Some(Comment)),
            ("2", None, Some(Number)),
            ("str", None, Some(Type)),
            ("greet", None, Some(Function)),
            ("print", None, Some(Function)),
            ("None", None, Some(Number)),
        ],
    );
}

#[test]
fn ruby() {
    check(
        "rb",
        r##"# A greeter.
class Greeter
  def greet(name)
    "Hello, #{name}" * 2
  end
end
puts Greeter.new.greet(:x)"##,
        &[
            ("class", None, Some(Keyword)),
            ("def", None, Some(Keyword)),
            ("end", None, Some(Keyword)),
            ("\"Hello, ", None, Some(String)),
            ("# A greeter.", None, Some(Comment)),
            ("2", None, Some(Number)),
            ("Greeter", Some("class Greeter"), Some(Type)),
            ("greet", Some("def greet"), Some(Function)),
            (":x", None, Some(Number)),
        ],
    );
}

#[test]
fn rust() {
    check(
        "rs",
        r##"use std::fmt;
// A point.
#[derive(Debug)]
struct Point { x: i32, y: i32 }
impl Point {
    fn sum(&self) -> i32 { self.x + self.y + 1 }
}
fn main() { println!("{}", Point { x: 1, y: 2 }.sum()); }"##,
        &[
            ("use", None, Some(Keyword)),
            ("struct", None, Some(Keyword)),
            ("fn", None, Some(Keyword)),
            ("\"{}\"", None, Some(String)),
            ("// A point.", None, Some(Comment)),
            ("1", None, Some(Number)),
            ("Point", None, Some(Type)),
            ("i32", None, Some(Type)),
            ("sum", None, Some(Function)),
            ("println!", None, Some(Function)),
            ("#", Some("#["), Some(Type)),
            ("derive", None, Some(Type)),
        ],
    );
}

#[test]
fn svelte() {
    check(
        "svelte",
        r##"<!-- A list of items. -->
<ul class="list">
  {#each items as item}
    <li id="row">{item.name}</li>
  {:else}
    <li>None</li>
  {/each}
  {#if ready}<Spinner />{/if}
</ul>"##,
        &[
            ("ul", Some("<ul"), Some(Keyword)),
            ("class", None, Some(Type)),
            ("list", Some("\"list\""), Some(String)),
            ("<!-- A list of items. -->", None, Some(Comment)),
            ("each", Some("{#each"), Some(Keyword)),
            ("as", Some("items as item"), Some(Keyword)),
            ("else", Some("{:else}"), Some(Keyword)),
            ("if", Some("{#if"), Some(Keyword)),
            ("Spinner", None, Some(Keyword)),
        ],
    );
}

#[test]
fn swift() {
    check(
        "swift",
        r##"import Foundation
// A greeter.
struct Greeter {
    let name: String
    func greet(times: Int = 2) -> String {
        return "Hello, \(name)"
    }
}"##,
        &[
            ("import", None, Some(Keyword)),
            ("struct", None, Some(Keyword)),
            ("func", None, Some(Keyword)),
            ("return", None, Some(Keyword)),
            ("\"Hello, ", None, Some(String)),
            ("// A greeter.", None, Some(Comment)),
            ("2", None, Some(Number)),
            ("String", None, Some(Type)),
            ("greet", Some("func greet"), Some(Function)),
        ],
    );
}

#[test]
fn toml() {
    check(
        "toml",
        r##"# Settings
[package]
name = "espalier"
version = 3
enabled = true"##,
        &[
            ("\"espalier\"", None, Some(String)),
            ("# Settings", None, Some(Comment)),
            ("3", None, Some(Number)),
            ("true", None, Some(Number)),
            ("package", None, Some(Type)),
            ("name", None, None),
        ],
    );
}

#[test]
fn typescript() {
    check(
        "ts",
        r##"interface Item { id: number; name?: string }
// A store.
export class Store<T extends Item> {
  private items: T[] = []
  add(item: T): number { return this.items.push(item) }
}
const label = 'store', limit: number = 0x10"##,
        &[
            ("interface", None, Some(Keyword)),
            ("export", None, Some(Keyword)),
            ("class", None, Some(Keyword)),
            ("private", None, Some(Keyword)),
            ("return", None, Some(Keyword)),
            ("const", None, Some(Keyword)),
            ("'store'", None, Some(String)),
            ("// A store.", None, Some(Comment)),
            ("0x10", None, Some(Number)),
            ("Item", None, Some(Type)),
            ("number", None, Some(Type)),
            ("add", None, Some(Function)),
        ],
    );
}

#[test]
fn tsx() {
    check(
        "tsx",
        r##"import React from 'react'
// A button.
export function Button({ label }: { label: string }) {
  return <button className="b" disabled={false}>{label}</button>
}"##,
        &[
            ("import", None, Some(Keyword)),
            ("export", None, Some(Keyword)),
            ("return", None, Some(Keyword)),
            ("'react'", None, Some(String)),
            ("// A button.", None, Some(Comment)),
            ("string", None, Some(Type)),
            ("button", Some("<button"), Some(Keyword)),
            ("className", None, Some(Type)),
            ("false", None, Some(Number)),
        ],
    );
}

#[test]
fn yaml() {
    check(
        "yml",
        r##"# Settings
name: espalier
version: 3
enabled: true
tags: [a, "b"]
base: &base
  key: value"##,
        &[
            ("# Settings", None, Some(Comment)),
            ("name", None, None),
            ("espalier", None, Some(String)),
            ("3", None, Some(Number)),
            ("true", None, Some(Number)),
            ("\"b\"", None, Some(String)),
            ("base", Some("&base"), None),
        ],
    );
}

#[test]
fn markdown_injections() {
    check(
        "md",
        r##"# A *heading* with `code`

See [the guide](https://example.com/guide) and **this**.

```js
const answer = 42
```

```objective-c
@interface A : NSObject
@end
```

```unknown-language
const plain = 1
```"##,
        &[
            ("A ", None, Some(Keyword)),
            ("heading", None, Some(Keyword)),
            ("code", Some("`code`"), Some(String)),
            ("the guide", None, Some(Function)),
            ("https://example.com/guide", None, Some(Comment)),
            ("this", None, None),
            ("const", Some("const answer"), Some(Keyword)),
            ("42", None, Some(Number)),
            ("@interface", None, Some(Keyword)),
            ("const plain = 1", None, None),
        ],
    );
}

#[test]
fn tagged_templates() {
    check(
        "js",
        r##"import { html, css, sql } from "lit";
const title = "Hi";
const card = html`<section class="card">
  <h1>${title}</h1>
  <!-- note ${title} here -->
</section>`;
const item = lit.html`<li id="${title}">entry</li>`;
const styles = css`
  .card { color: red; margin: 4px; }
`;
const query = sql`SELECT ${title}`;"##,
        &[
            ("section", Some("<section"), Some(Keyword)),
            ("class", Some("class=\"card\""), Some(Type)),
            ("\"card\"", None, Some(String)),
            ("h1", Some("<h1>"), Some(Keyword)),
            ("li", Some("<li id"), Some(Keyword)),
            ("id", Some("<li id"), Some(Type)),
            ("card", Some(".card {"), None),
            ("color", None, None),
            ("4", Some("4px"), Some(Number)),
            ("px", None, Some(Type)),
            ("title", Some("${title}</h1>"), None),
            ("note ", None, Some(Comment)),
            ("title", Some("${title} here"), None),
            ("${", Some("${title} here"), Some(OperatorOrPunctuation)),
            ("SELECT ", None, Some(String)),
            ("const", Some("const query"), Some(Keyword)),
        ],
    );
}

#[test]
fn php_html() {
    check(
        "php",
        r##"<!DOCTYPE html>
<html>
<body class="<?php echo $theme; ?>">
<?php if ($show): ?>
  <h1 id="title">Hello, <?= $name ?></h1>
<?php endif; ?>
<script>
  const answer = 42;
</script>
<style>
  h1 { color: red; }
</style>
</body>
</html>"##,
        &[
            ("DOCTYPE", None, Some(Number)),
            ("html", Some("<html>"), Some(Keyword)),
            ("body", Some("<body"), Some(Keyword)),
            ("class", None, Some(Type)),
            ("echo", None, Some(Keyword)),
            ("if", Some("if ($show)"), Some(Keyword)),
            ("endif", None, Some(Keyword)),
            ("h1", Some("<h1 id"), Some(Keyword)),
            ("id", Some("<h1 id"), Some(Type)),
            ("title", Some("\"title\""), Some(String)),
            ("const", None, Some(Keyword)),
            ("42", None, Some(Number)),
            ("color", None, None),
            ("body", Some("</body>"), Some(Keyword)),
        ],
    );
}

#[test]
fn svelte_injections() {
    check(
        "svelte",
        r##"<script lang="ts">
  interface Item { name: string }
  let count: number = 42;
</script>
<button onclick={() => bump(count + 1)}>{label("add")}</button>
{#if count > 10}<p>Many</p>{/if}
<style>
  button { color: red; }
</style>"##,
        &[
            ("script", Some("<script"), Some(Keyword)),
            ("interface", None, Some(Keyword)),
            ("let", None, Some(Keyword)),
            ("42", None, Some(Number)),
            ("button", Some("<button"), Some(Keyword)),
            ("bump", None, Some(Function)),
            ("1", Some("count + 1"), Some(Number)),
            ("\"add\"", None, Some(String)),
            ("10", Some("count > 10"), Some(Number)),
            ("color", None, None),
        ],
    );
    check(
        "svelte",
        r##"<script>
  const answer = 42;
</script>"##,
        &[
            ("const", None, Some(Keyword)),
            ("42", None, Some(Number)),
        ],
    );
}

/// What one line's `text` gets.
fn style_of(tokens: &HashMap<usize, LineTokens>, lines: &[&str], line: usize, text: &str) -> Option<TokenStyle> {
    let at = lines[line].find(text).unwrap();
    tokens.get(&line)?.iter().find(|(r, _)| r.contains(&at)).map(|(_, s)| *s)
}

#[test]
fn a_tagged_templates_line_alone_comes_out_as_in_the_file() {
    let text = "import { html, css } from \"lit\";\nconst a = html`<b class=\"x\">\n  <i>${a}</i>\n</b>`;\nconst s = css`\n  .card { color: red; }\n`;";
    let lines: Vec<&str> = text.split('\n').collect();
    let whole = all(&lines, "a.js");
    for line in [1, 2, 5] {
        assert_eq!(highlight(&lines, "a.js", &BTreeSet::from([line])).get(&line), whole.get(&line), "line {line}");
    }
}

#[test]
fn go_and_json_take_the_first_pattern() {
    let lines = ["package main", "func main() { fmt.Println(x) }"];
    let tokens = all(&lines, "a.go");
    assert_eq!(style_of(&tokens, &lines, 1, "Println"), Some(Function));
    assert_eq!(style_of(&tokens, &lines, 1, "x"), None);
}

#[test]
fn swift_additions() {
    let lines = ["let a = cache[key]", "let c = Repository(path: a)", "VStack { load(b) }", "let e = store.count(of: d)"];
    let tokens = all(&lines, "a.swift");
    assert_eq!(style_of(&tokens, &lines, 0, "cache"), None);
    assert_eq!(style_of(&tokens, &lines, 1, "Repository"), Some(Type));
    assert_eq!(style_of(&tokens, &lines, 2, "VStack"), Some(Type));
    assert_eq!(style_of(&tokens, &lines, 2, "load"), Some(Function));
    assert_eq!(style_of(&tokens, &lines, 3, "count"), Some(Function));
}

#[test]
fn ranges_are_bytes_with_text_beyond_ascii() {
    let lines = ["\tlet café = \"naïve \u{1F600}\" // 日本語"];
    let tokens = &all(&lines, "a.swift")[&0];
    let text = |style| tokens.iter().filter(|(_, s)| *s == style).map(|(r, _)| &lines[0][r.clone()]).collect::<Vec<_>>();
    assert_eq!(text(Keyword), ["let"]);
    assert_eq!(text(String), ["\"naïve \u{1F600}\""]);
    assert_eq!(text(Comment), ["// 日本語"]);
}

#[test]
fn only_the_lines_asked_for() {
    let lines = ["/* A comment", "   over three lines", "   that ends here */", "int a = 1;", "", "char *b = \"two\";"];
    let whole = all(&lines, "a.c");
    let some = highlight(&lines, "a.c", &BTreeSet::from([2, 5, 40]));
    assert_eq!(some.len(), 2);
    assert_eq!(some[&2], [(0..20, Comment)]);
    assert_eq!(some[&5], whole[&5]);
    assert!(highlight(&lines, "a.c", &BTreeSet::from([4])).is_empty());
    assert!(highlight(&lines, "a.unknown", &BTreeSet::from([0])).is_empty());
}

#[test]
fn an_injection_is_colored_only_where_asked() {
    let lines = ["```swift", "let a = 1", "```", "", "```swift", "let b = 2", "```"];
    let tokens = highlight(&lines, "a.md", &BTreeSet::from([5]));
    assert_eq!(tokens.keys().collect::<Vec<_>>(), [&5]);
    assert_eq!(tokens[&5][0], (0..3, Keyword));
}

#[test]
fn local_variables() {
    let lines = ["def total", "  count = items", "  count + tax", "end"];
    let tokens = all(&lines, "a.rb");
    assert_eq!(style_of(&tokens, &lines, 1, "items"), Some(Function));
    assert_eq!(style_of(&tokens, &lines, 2, "count"), None);
    let lines = ["require('fs')", "function f(require) {", "  let x = [require]", "}"];
    let tokens = all(&lines, "a.js");
    assert_eq!(style_of(&tokens, &lines, 0, "require"), Some(Function));
    assert_eq!(style_of(&tokens, &lines, 2, "require"), None);
}

#[test]
fn a_shorter_parse_that_would_cut_a_comment_gives_way_to_the_whole_file() {
    let mut lines: Vec<std::string::String> = (0..30).map(|i| format!("int value{i} = {i};")).collect();
    lines.extend(["/* A long comment", "", "that has a blank line, then text at the margin"].map(Into::into));
    lines.extend((0..3_000).map(|i| format!("   still the comment {i}")));
    lines.extend(["*/", "", "int last = 0;"].map(Into::into));
    let lines: Vec<&str> = lines.iter().map(|l| l.as_str()).collect();
    let tokens = highlight(&lines, "a.c", &BTreeSet::from([0, 30]));
    assert_eq!(tokens[&30], [(0..17, Comment)]);
    assert_eq!(tokens[&0][0], (0..3, Type));
}
