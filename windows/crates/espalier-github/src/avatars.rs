//! Where a person's avatar comes from, in order: the API's address when
//! it's known, a bot's by its app, then the server's by email. GitHub's
//! stand-in for an email it doesn't know isn't an avatar: a monogram shows
//! instead.

use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::accounts::Account;
use crate::api::Api;
use crate::endpoints::{is_dot_com, is_ghe, DOT_COM_API};
use crate::http::{Method, Request, Transport, TransportError};
use crate::remotes::encode_component;
use crate::users::private_email_host;

/// Who an avatar shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct AvatarUser {
    pub name: String,
    pub email: String,
    /// The API's address of it.
    pub url: Option<String>,
    /// The API of the repository's server; none for one that isn't on
    /// GitHub.
    pub endpoint: Option<String>,
}

impl AvatarUser {
    /// A repository's owner: GitHub.com's by login, an Enterprise owner's
    /// monogram.
    pub fn owner(login: &str, endpoint: &str) -> Self {
        let url = is_dot_com(endpoint).then(|| format!("https://avatars.githubusercontent.com/{}", encode_component(login)));
        Self { name: login.into(), email: String::new(), url, endpoint: Some(endpoint.into()) }
    }

    fn endpoint(&self) -> &str {
        self.endpoint.as_deref().unwrap_or(DOT_COM_API)
    }

    /// The login to look the avatar up by: a bot's, or on ghe.com anyone's.
    fn lookup_login(&self) -> Option<String> {
        let endpoint = self.endpoint.as_deref().filter(|_| self.url.is_none())?;
        let (_, login) = private_email_parts(&self.email, endpoint)?;
        (login.ends_with("[bot]") || is_ghe(endpoint)).then_some(login)
    }
}

/// GitHub.com's own bots: login, user ID, and app ID.
const BOTS: [(&str, u64, u64); 6] = [
    ("dependabot[bot]", 49_699_333, 29_110),
    ("github-actions[bot]", 41_898_282, 15_368),
    ("github-pages[bot]", 52_472_962, 34_598),
    ("Copilot", 175_728_472, 946_600),
    ("Copilot", 198_982_749, 1_143_301),
    ("Copilot", 223_556_219, 1_693_627),
];

/// The user ID, in the newer form, and login of a private address on the
/// server.
fn private_email_parts(email: &str, endpoint: &str) -> Option<(Option<u64>, String)> {
    static PRIVATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:(\d+)\+)?(.+?)@(users\.noreply\..+)$").expect("a valid pattern"));
    let found = PRIVATE.captures(email)?;
    (found[3] == private_email_host(endpoint)).then(|| (found.get(1).and_then(|id| id.as_str().parse().ok()), found[2].to_string()))
}

fn bot_url(user: &AvatarUser) -> Option<String> {
    let endpoint = user.endpoint();
    let (id, login) = private_email_parts(&user.email, endpoint).filter(|_| is_dot_com(endpoint))?;
    // An old address has no ID; Copilot's then means its last app.
    let bot = BOTS.iter().rev().find(|(name, user_id, _)| *name == login && id.is_none_or(|id| id == *user_id))?;
    Some(format!("https://avatars.githubusercontent.com/in/{}?v=4", bot.2))
}

/// The addresses to try, at `size` pixels.
fn candidates(user: &AvatarUser, size: u32) -> Vec<String> {
    let endpoint = user.endpoint();
    let is_server = !is_dot_com(endpoint) && !is_ghe(endpoint);
    let mut found = Vec::new();
    // A server's own addresses are behind its private mode.
    if let Some(url) = user.url.as_deref().filter(|u| !is_server && u.contains("://")) {
        found.push(sized(url, size));
    }
    // ghe.com has no address by email.
    if user.email.is_empty() || is_ghe(endpoint) {
        return found;
    }
    found.push(match private_email_parts(&user.email, endpoint) {
        Some((Some(id), _)) if !is_server => format!("https://avatars.githubusercontent.com/u/{id}?s={size}"),
        _ => {
            let base = if is_server { format!("{}/enterprise/avatars/u/e", endpoint.trim_end_matches('/')) } else { "https://avatars.githubusercontent.com/u/e".into() };
            format!("{base}?email={}&s={size}", encode_component(&user.email))
        }
    });
    found
}

/// The address with its `s` set, the API's being sized for GitHub's pages.
fn sized(url: &str, size: u32) -> String {
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let kept: Vec<&str> = query.split('&').filter(|item| !item.is_empty() && item.split('=').next() != Some("s")).collect();
    format!("{base}?{}s={size}", kept.iter().map(|item| format!("{item}&")).collect::<String>())
}

/// The SHA-256 of GitHub's stand-in for an email it doesn't know: one
/// picture for everyone.
const STAND_IN: &str = "1506265dd79492985d428bf3ac115e873c30eedde97749ace57dff5a0020a0a2";

fn is_stand_in(body: &[u8]) -> bool {
    Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect::<String>() == STAND_IN
}

/// What was found of an avatar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Avatar {
    Picture(Vec<u8>),
    /// There's none: the monogram stays.
    None,
    /// It couldn't be asked for, and may be tried again later.
    Failed,
}

/// Loads an avatar. An account's token goes only to its own Enterprise
/// server, and only for its avatars and for looking up a login.
pub fn load_avatar(transport: &dyn Transport, accounts: &[Account], user: &AvatarUser, size: u32) -> Avatar {
    let mut user = user.clone();
    if user.url.is_none() {
        user.url = bot_url(&user);
    }
    let mut has_failed = false;
    if let Some(login) = user.lookup_login() {
        if let Some(account) = accounts.iter().find(|a| Some(&a.endpoint) == user.endpoint.as_ref() && !a.token.is_empty()) {
            match (Api { endpoint: &account.endpoint, token: &account.token, transport }).avatar_url(&login) {
                Ok(url) => user.url = url,
                Err(()) => has_failed = true,
            }
        }
    }
    for url in candidates(&user, size) {
        let mut headers = Vec::new();
        if !is_dot_com(user.endpoint()) && !is_ghe(user.endpoint()) {
            let is_its = |a: &&Account| url.starts_with(&format!("{}/enterprise/avatars/", a.endpoint.trim_end_matches('/')));
            let account = accounts.iter().filter(|a| !a.token.is_empty()).find(is_its);
            headers.extend(account.map(|a| ("Authorization", format!("token {}", a.token))));
        }
        // With a token, a redirect elsewhere isn't followed.
        let follows_redirects = headers.is_empty();
        match transport.send(Request { method: Method::Get, url, headers, body: Vec::new(), follows_redirects }) {
            Ok(response) if response.ok() && is_stand_in(&response.body) => {}
            Ok(response) if response.ok() && !response.body.is_empty() => return Avatar::Picture(response.body),
            Ok(_) | Err(TransportError::TimedOut | TransportError::Unreachable | TransportError::Untrusted) => has_failed = true,
        }
    }
    if has_failed { Avatar::Failed } else { Avatar::None }
}

impl Api<'_> {
    /// The address of a user's avatar.
    fn avatar_url(&self, login: &str) -> Result<Option<String>, ()> {
        #[derive(Deserialize)]
        struct User {
            avatar_url: Option<String>,
        }
        let response = self.request(Method::Get, &format!("users/{}", encode_component(login)), None).map_err(drop)?;
        if response.status == 404 {
            return Ok(None);
        }
        let user: User = serde_json::from_slice(&response.body).map_err(drop)?;
        Ok(user.avatar_url.filter(|url| !url.is_empty()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by(email: &str, url: Option<&str>, endpoint: Option<&str>) -> AvatarUser {
        AvatarUser { name: "Amal".into(), email: email.into(), url: url.map(Into::into), endpoint: endpoint.map(Into::into) }
    }

    #[test]
    fn tries_each_server_s_addresses_in_order() {
        let dot_com = "https://avatars.githubusercontent.com";
        let server = "https://git.example.com/api/v3";
        let cases: [(&str, AvatarUser, Vec<String>); 8] = [
            ("an email, off GitHub", by("a+b@example.com", None, None), vec![format!("{dot_com}/u/e?email=a%2Bb%40example.com&s=36")]),
            ("the API's address first", by("a@b.c", Some("https://x.test/u/1?s=80&v=4"), None), vec!["https://x.test/u/1?v=4&s=36".into(), format!("{dot_com}/u/e?email=a%40b.c&s=36")]),
            ("a private email's user ID", by("12+amal@users.noreply.github.com", None, None), vec![format!("{dot_com}/u/12?s=36")]),
            ("a private email without one", by("amal@users.noreply.github.com", None, None), vec![format!("{dot_com}/u/e?email=amal%40users.noreply.github.com&s=36")]),
            ("a server's own, not its address", by("a@b.c", Some("https://git.example.com/u/1"), Some(server)), vec![format!("{server}/enterprise/avatars/u/e?email=a%40b.c&s=36")]),
            ("another server's private email", by("12+amal@users.noreply.github.com", None, Some(server)), vec![format!("{server}/enterprise/avatars/u/e?email=12%2Bamal%40users.noreply.github.com&s=36")]),
            ("ghe.com has none by email", by("a@b.c", None, Some("https://api.acme.ghe.com")), vec![]),
            ("nobody", by("", None, None), vec![]),
        ];
        for (name, user, expected) in cases {
            assert_eq!(candidates(&user, 36), expected, "{name}");
        }
    }

    #[test]
    fn knows_githubs_bots_by_their_addresses() {
        let app = |email: &str, endpoint: Option<&str>| bot_url(&by(email, None, endpoint)).and_then(|u| u.split("/in/").nth(1).map(str::to_string));
        assert_eq!(app("49699333+dependabot[bot]@users.noreply.github.com", None).as_deref(), Some("29110?v=4"));
        assert_eq!(app("github-actions[bot]@users.noreply.github.com", Some(DOT_COM_API)).as_deref(), Some("15368?v=4"));
        assert_eq!(app("198982749+Copilot@users.noreply.github.com", None).as_deref(), Some("1143301?v=4"));
        assert_eq!(app("1+dependabot[bot]@users.noreply.github.com", None), None);
        assert_eq!(app("49699333+dependabot[bot]@users.noreply.github.com", Some("https://git.example.com/api/v3")), None);
    }
}
