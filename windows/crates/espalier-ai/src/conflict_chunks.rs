//! Conflicted files split into requests, the ones that use each other
//! together (ConflictChunking.swift).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::conflict_context::ConflictFile;

static EXPORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"export\s+(?:function|const|let|class|interface|type|enum)\s+([A-Za-z0-9_]+)").unwrap());
static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"import\s+(?:type\s+)?(?:(\*\s+as\s+[A-Za-z0-9_]+)|([A-Za-z0-9_]+)\s*,\s*\{([^}]+)\}|\{([^}]+)\}|([A-Za-z0-9_]+))",
        r#"\s+from\s+['"]([^'"]+)['"]"#
    ))
    .unwrap()
});
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:extends|implements|instanceof|new|typeof)\s+([A-Za-z0-9_]+)").unwrap());
static EXTENSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.[^./]+$").unwrap());
static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\*\s+as\s+|type\s+)?(.*?)(?:\s+as\s+.*)?$").unwrap());

struct Symbols {
    exports: HashSet<String>,
    imports: HashSet<String>,
    references: HashSet<String>,
    name: String,
}

fn base_name(path: &str) -> String {
    let path = EXTENSION.replace(path, "");
    path.rsplit('/').next().unwrap_or_default().to_string()
}

fn symbols(file: &ConflictFile) -> Symbols {
    let text = file
        .hunks
        .iter()
        .flat_map(|h| [Some(&h.ours), Some(&h.theirs), Some(&h.before), Some(&h.after), h.base.as_ref()])
        .flatten()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    let mut found = Symbols { exports: HashSet::new(), imports: HashSet::new(), references: HashSet::new(), name: base_name(&file.path) };
    found.exports.extend(EXPORT.captures_iter(&text).map(|m| m[1].to_string()));
    found.references.extend(REFERENCE.captures_iter(&text).map(|m| m[1].to_string()));
    for import in IMPORT.captures_iter(&text) {
        found.imports.insert(base_name(&import[6]));
        for names in (1..=5).filter_map(|group| import.get(group)) {
            for name in names.as_str().split(',').map(str::trim) {
                if let Some(name) = NAME.captures(name).map(|m| m[1].trim().to_string()).filter(|n| !n.is_empty()) {
                    found.references.insert(name);
                }
            }
        }
    }
    found
}

pub(crate) fn chunks(files: Vec<ConflictFile>, most_files: usize, most_content: usize) -> Vec<Vec<ConflictFile>> {
    let sizes: Vec<usize> = files.iter().map(ConflictFile::size).collect();
    if files.len() <= most_files && sizes.iter().sum::<usize>() <= most_content {
        return vec![files];
    }
    let symbols: Vec<Symbols> = files.iter().map(symbols).collect();
    // Each file's group, named by its first file.
    let mut group: Vec<usize> = (0..files.len()).collect();
    for i in 0..files.len() {
        for j in i + 1..files.len() {
            let (a, b) = (&symbols[i], &symbols[j]);
            let related = a.imports.contains(&b.name)
                || b.imports.contains(&a.name)
                || !a.exports.is_disjoint(&b.references)
                || !b.exports.is_disjoint(&a.references);
            if related && group[i] != group[j] {
                let (keep, gone) = (group[i].min(group[j]), group[i].max(group[j]));
                group.iter_mut().filter(|g| **g == gone).for_each(|g| *g = keep);
            }
        }
    }
    let mut result: Vec<Vec<usize>> = vec![Vec::new()];
    let mut size = 0;
    for root in 0..files.len() {
        let members: Vec<usize> = (0..files.len()).filter(|i| group[*i] == root).collect();
        let total: usize = members.iter().map(|i| sizes[*i]).sum();
        // A group too large for one request is split, in order.
        let is_split = members.len() >= most_files || total > most_content;
        let parts: Vec<Vec<usize>> = if is_split { members.into_iter().map(|i| vec![i]).collect() } else { vec![members] };
        if is_split {
            result.push(Vec::new());
            size = 0;
        }
        for part in parts {
            let part_size: usize = part.iter().map(|i| sizes[*i]).sum();
            let last = result.last().map_or(0, Vec::len);
            if last > 0 && (last + part.len() > most_files || size + part_size > most_content) {
                result.push(Vec::new());
                size = 0;
            }
            if let Some(chunk) = result.last_mut() {
                chunk.extend(part);
            }
            size += part_size;
        }
        if is_split {
            result.push(Vec::new());
            size = 0;
        }
    }
    let mut files: Vec<Option<ConflictFile>> = files.into_iter().map(Some).collect();
    result.into_iter().filter(|c| !c.is_empty()).map(|c| c.into_iter().filter_map(|i| files[i].take()).collect()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conflict_context::ConflictContents;

    fn file(path: &str, ours: &str) -> ConflictFile {
        ConflictFile::new(path, ConflictContents::Text(format!("<<<<<<< a\n{ours}\n=======\n>>>>>>> b\n")))
    }

    #[test]
    fn files_that_use_each_other_go_together_and_each_goes_once() {
        let mut files = vec![file("src/tide.ts", "export class Tide {}")];
        files.extend((0..5).map(|n| file(&format!("docs/{n}.md"), "words")));
        files.push(file("src/chart.ts", "import { type Tide } from './tide'"));
        let paths = |chunks: Vec<Vec<ConflictFile>>| chunks.into_iter().map(|c| c.into_iter().map(|f| f.path).collect::<Vec<_>>()).collect::<Vec<_>>();
        let found = paths(chunks(files.clone(), 4, 10_000));
        assert_eq!(found, [vec!["src/tide.ts", "src/chart.ts", "docs/0.md", "docs/1.md"], vec!["docs/2.md", "docs/3.md", "docs/4.md"]]);
        // One request for each file that's as large as a request may be.
        let large = (0..3).map(|n| file(&format!("{n}.txt"), &"x".repeat(100))).collect();
        assert_eq!(paths(chunks(large, 20, 150)), [["0.txt"], ["1.txt"], ["2.txt"]]);
    }
}
