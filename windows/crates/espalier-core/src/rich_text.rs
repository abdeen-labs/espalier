// Commit messages' tokens (TextTokenParser.swift): emoji shortcodes, and
// links to URLs and, in GitHub repositories, issues and people. A URL,
// issue or mention leaves out the punctuation that ends a sentence or a
// parenthesis around it, as GitHub's own links do. emoji.txt is gemoji's
// table (MIT: github/gemoji at 50865e8): each emoji's code points, empty
// for GitHub's custom ones, which are images, then its names.

use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Text(String),
    /// A shortcode, and its characters where it has some.
    Emoji(String, Option<String>),
    Link { text: String, url: String },
}

/// The GitHub repository a message's references are in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    /// Its page.
    pub web: String,
    /// Its server's page, which people's pages are under.
    pub profiles: String,
}

static EMOJI: LazyLock<HashMap<&'static str, Option<String>>> = LazyLock::new(|| {
    let mut table = HashMap::new();
    for line in include_str!("emoji.txt").lines() {
        let Some((points, names)) = line.split_once('\t') else { continue };
        let characters: String = points.split(' ').filter_map(|p| u32::from_str_radix(p, 16).ok().and_then(char::from_u32)).collect();
        let emoji = (!characters.is_empty()).then_some(characters);
        table.extend(names.split(' ').map(|name| (name, emoji.clone())));
    }
    table
});

/// `text` with its shortcodes as emoji.
pub fn emojified(text: &str) -> String {
    if text.bytes().filter(|b| *b == b':').count() < 2 {
        return text.into();
    }
    tokenize(text, None)
        .into_iter()
        .map(|token| match token {
            Token::Emoji(_, Some(emoji)) => emoji,
            Token::Emoji(text, None) | Token::Text(text) | Token::Link { text, .. } => text,
        })
        .collect()
}

pub fn tokenize(text: &str, repository: Option<&Repository>) -> Vec<Token> {
    let mut results = Vec::new();
    let (mut pending, mut index) = (0, 0);
    while index < text.len() {
        let follows_word = pending < index && text[..index].chars().next_back().is_some_and(|c| !c.is_whitespace());
        let word = &text[index..end_of_word(text, index)];
        let found = match (text.as_bytes()[index], repository) {
            (b':', _) => emoji(word),
            (b'#', Some(repository)) => issue(word, repository),
            (b'@', Some(repository)) if !follows_word => mention(word, repository),
            (b'h', _) if !follows_word => hyperlink(word, repository),
            _ => None,
        };
        match found {
            Some((token, length)) => {
                if pending < index {
                    results.push(Token::Text(text[pending..index].into()));
                }
                results.push(token);
                index += length;
                pending = index;
            }
            None => index += text[index..].chars().next().map_or(1, char::len_utf8),
        }
    }
    if pending < index {
        results.push(Token::Text(text[pending..index].into()));
    }
    results
}

fn end_of_word(text: &str, start: usize) -> usize {
    let first = text[start..].chars().next().map_or(0, char::len_utf8);
    text[start + first..].find([' ', '\t', '\r', '\n']).map_or(text.len(), |at| start + first + at)
}

fn emoji(word: &str) -> Option<(Token, usize)> {
    let name = word.strip_prefix(':')?.strip_suffix(':')?;
    let emoji = EMOJI.get(name)?;
    Some((Token::Emoji(word.into(), emoji.clone()), word.len()))
}

fn issue(word: &str, repository: &Repository) -> Option<(Token, usize)> {
    let word = without_trailing_punctuation(word, 1);
    let digits = &word[1..];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = digits.trim_start_matches('0');
    let url = format!("{}/issues/{}", repository.web, if number.is_empty() { "0" } else { number });
    Some((Token::Link { text: word.into(), url }, word.len()))
}

fn mention(word: &str, repository: &Repository) -> Option<(Token, usize)> {
    let word = without_trailing_punctuation(word, 1);
    let name = &word[1..];
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    let url = format!("{}/{name}", repository.profiles.trim_end_matches('/'));
    Some((Token::Link { text: word.into(), url }, word.len()))
}

fn hyperlink(word: &str, repository: Option<&Repository>) -> Option<(Token, usize)> {
    let scheme = ["https://", "http://"].into_iter().find(|s| word.starts_with(s))?.len();
    let first = word[scheme..].chars().next().filter(|c| !matches!(c, '\u{2028}' | '\u{2029}'))?;
    let url = without_trailing_punctuation(word, scheme + first.len_utf8());
    // The repository's own issues are shortened to their numbers.
    let number = repository.and_then(|r| {
        url.to_lowercase().starts_with(&format!("{}/issues/", r.web.to_lowercase())).then_some(())?;
        issue_number(url)
    });
    let text = number.map_or_else(|| url.to_string(), |n| format!("#{n}"));
    Some((Token::Link { text, url: url.into() }, url.len()))
}

/// The number after the first "/issues/" that has one.
fn issue_number(url: &str) -> Option<&str> {
    url.match_indices("/issues/").find_map(|(at, marker)| {
        let rest = &url[at + marker.len()..];
        let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        (end > 0).then(|| &rest[..end])
    })
}

/// `word` without the punctuation after it, keeping its first `keeping`
/// bytes; a closing parenthesis stays when the word opens it.
fn without_trailing_punctuation(word: &str, keeping: usize) -> &str {
    let mut word = word;
    while word.len() > keeping {
        let count = |c: char| word.matches(c).count();
        let trims = word.ends_with(['?', '!', '.', ',', ':', '*', '_', '~']) || (word.ends_with(')') && count(')') > count('('));
        if !trims {
            break;
        }
        word = &word[..word.len() - 1];
    }
    word
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEB: &str = "https://github.com/shiftkey/some-repo";

    fn repository() -> Repository {
        Repository { web: WEB.into(), profiles: "https://github.com".into() }
    }

    fn text(s: &str) -> Token {
        Token::Text(s.into())
    }

    fn link(text: &str, url: &str) -> Token {
        Token::Link { text: text.into(), url: url.into() }
    }

    fn issue(n: u32) -> Token {
        link(&format!("#{n}"), &format!("{WEB}/issues/{n}"))
    }

    fn mention(login: &str) -> Token {
        link(&format!("@{login}"), &format!("https://github.com/{login}"))
    }

    #[test]
    fn references_link_in_a_github_repository() {
        let upper = "https://GITHUB.COM/SHIFTKEY/SOME-REPO/Issues/9";
        let mixed = "https://GitHub.com/ShiftKey/some-repo/issues/9#issuecomment-1";
        let other = "https://github.com/someone/else/issues/3";
        let cases: Vec<(&str, Vec<Token>)> = vec![
            ("releasing the thing :unknown:", vec![text("releasing the thing :unknown:")]),
            ("mail support@github.com please", vec![text("mail support@github.com please")]),
            ("@shiftkey was here", vec![mention("shiftkey"), text(" was here")]),
            ("fix double http:// in avatar URLs", vec![text("fix double http:// in avatar URLs")]),
            ("Update README.md (#5203).", vec![text("Update README.md ("), issue(5203), text(").")]),
            ("typos - #3174, #3184. Thanks @strafe, and @jt2k!", vec![
                text("typos - "), issue(3174), text(", "), issue(3184), text(". Thanks "), mention("strafe"), text(", and "), mention("jt2k"), text("!"),
            ]),
            ("#007", vec![link("#007", &format!("{WEB}/issues/7"))]),
            ("#12a #", vec![text("#12a #")]),
            ("a#12", vec![text("a"), issue(12)]),
            ("(https://example.com)", vec![text("(https://example.com)")]),
            (other, vec![link(other, other)]),
            (upper, vec![link(upper, upper)]),
            (mixed, vec![link("#9", mixed)]),
            ("HTTPS://GITHUB.COM", vec![text("HTTPS://GITHUB.COM")]),
            ("Fixes #12\r\nby @alice\tthanks", vec![text("Fixes "), issue(12), text("\r\nby "), mention("alice"), text("\tthanks")]),
        ];
        for (message, expected) in cases {
            assert_eq!(tokenize(message, Some(&repository())), expected, "{message}");
        }
    }

    #[test]
    fn elsewhere_only_urls_link() {
        let cases: Vec<(&str, Vec<Token>)> = vec![
            ("Merge #955 from @shiftkey", vec![text("Merge #955 from @shiftkey")]),
            ("(see https://example.com/a).", vec![text("(see "), link("https://example.com/a", "https://example.com/a"), text(").")]),
            ("https://example.com/wiki/Swift_(language), then", vec![
                link("https://example.com/wiki/Swift_(language)", "https://example.com/wiki/Swift_(language)"), text(", then"),
            ]),
            ("https://.", vec![link("https://.", "https://.")]),
            ("see https://caf\u{e9}.example/\u{1F600}", vec![text("see "), link("https://caf\u{e9}.example/\u{1F600}", "https://caf\u{e9}.example/\u{1F600}")]),
        ];
        for (message, expected) in cases {
            assert_eq!(tokenize(message, None), expected, "{message}");
        }
    }

    #[test]
    fn shortcodes_become_emoji() {
        assert_eq!(emojified("Ship :tada: caf\u{e9}"), "Ship \u{1F389} caf\u{e9}");
        assert_eq!(emojified(":one: :hash:"), "1\u{fe0f}\u{20e3} #\u{fe0f}\u{20e3}");
        // The scan restarts at each colon.
        assert_eq!(emojified(":tada::tada:"), ":tada:\u{1F389}");
        // A custom emoji is an image, and the Kelvin sign isn't a K.
        assert_eq!(emojified("feat(ui): :shipit: :\u{212A}:"), "feat(ui): :shipit: :\u{212A}:");
    }
}
