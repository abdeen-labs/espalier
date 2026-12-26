// Branch and tag names: what a typed name becomes, and which existing
// branches it can't sit beside. Ported from GitKit's SanitizeRefName and
// EspalierCore's RefNameConflict.

fn is_invalid(c: char) -> bool {
    c <= '\u{20}' || c == '\u{7f}' || r#"~^:?*[\|"<>"#.contains(c)
}

/// A proposed name with what git refuses replaced by dashes, as
/// `git check-ref-format` has it (`|`, `"`, `<` and `>` are Windows' own).
/// Empty when nothing of the name can be used, as for `HEAD`.
pub fn sanitized_ref_name(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut replaced = String::new();
    let mut i = 0;
    while i < chars.len() {
        let rest = &chars[i..];
        let run = |test: fn(char) -> bool| rest.iter().take_while(|c| test(**c)).count();
        let ends_component = |n: usize| rest.get(n).is_none_or(|c| *c == '/');
        let starts_component = i == 0 || chars[i - 1] == '/';
        let dots = run(|c| c == '.');
        let taken = if is_invalid(rest[0]) {
            run(is_invalid)
        } else if rest.starts_with(&['@', '{']) {
            2
        } else if dots > 1 {
            dots
        } else if dots == 1 && (starts_component || rest.len() == 1) {
            1
        } else if rest.starts_with(&['.', 'l', 'o', 'c', 'k']) && ends_component(5) {
            5
        } else if rest == ['/'] {
            1
        } else {
            0
        };
        if taken == 0 {
            // Slashes in a row leave an empty component.
            if rest[0] != '/' || !replaced.ends_with('/') {
                replaced.push(rest[0]);
            }
            i += 1;
        } else {
            replaced.push('-');
            i += taken;
        }
    }
    let sanitized = replaced.trim_start_matches(['-', '+', '/', '.']);
    if sanitized == "HEAD" { String::new() } else { sanitized.to_string() }
}

/// An existing branch a new name can't be created beside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefNameConflict {
    pub existing: String,
    /// The same name, perhaps in another case; otherwise one name is a
    /// folder of the other (`a` and `a/b`).
    pub is_same_name: bool,
}

/// The existing name that `name` conflicts with: refs are files, on a disk
/// that ignores case.
pub fn ref_name_conflict<'a>(name: &str, existing: impl IntoIterator<Item = &'a str>) -> Option<RefNameConflict> {
    let fold = |s: &str| s.split('/').map(str::to_lowercase).collect::<Vec<_>>();
    let parts = fold(name);
    let mut nested = None;
    for other in existing {
        let others = fold(other);
        if others == parts {
            return Some(RefNameConflict { existing: other.to_string(), is_same_name: true });
        }
        if nested.is_none() && (others.starts_with(&parts) || parts.starts_with(&others)) {
            nested = Some(RefNameConflict { existing: other.to_string(), is_same_name: false });
        }
    }
    nested
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_what_git_refuses() {
        for (name, expected) in [
            ("feature/charts", "feature/charts"),
            ("my new branch", "my-new-branch"),
            ("a  ~^b", "a-b"),
            ("a..b", "a-b"),
            ("a@{b", "a-b"),
            ("-+start", "start"),
            (".hidden", "hidden"),
            ("a/.b", "a/-b"),
            ("a.lock", "a-"),
            ("a.lock/b", "a-/b"),
            ("a.locks", "a.locks"),
            ("a//b", "a/b"),
            ("a/", "a-"),
            ("a.", "a-"),
            ("~.a", "a"),
            ("HEAD", ""),
            ("//", ""),
            ("été", "été"),
        ] {
            assert_eq!(sanitized_ref_name(name), expected, "{name}");
        }
    }

    #[test]
    fn finds_names_that_share_a_file_or_folder() {
        let existing = ["feature/a", "Main"];
        let conflict = |n| ref_name_conflict(n, existing).map(|c| (c.existing, c.is_same_name));
        assert_eq!(conflict("main"), Some(("Main".into(), true)));
        assert_eq!(conflict("feature"), Some(("feature/a".into(), false)));
        assert_eq!(conflict("feature/a/b"), Some(("feature/a".into(), false)));
        assert_eq!(conflict("feature/ab"), None);
    }
}
