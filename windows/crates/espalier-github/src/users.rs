//! People: who can be mentioned in a repository, and a user by login, with
//! the email a commit credits them by.

use serde::Deserialize;

use crate::api::Api;
use crate::endpoints::{html_url, is_dot_com, is_ghe};
use crate::http::{parsed, ApiError, Method};
use crate::remotes::encode_component;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub login: String,
    pub name: Option<String>,
    pub email: String,
}

/// The most people a completion offers.
pub(crate) const MAXIMUM_MATCHES: usize = 25;

/// Where the server's private emails are.
pub(crate) fn private_email_host(endpoint: &str) -> String {
    if is_dot_com(endpoint) || is_ghe(endpoint) {
        return "users.noreply.github.com".into();
    }
    let page = html_url(endpoint);
    let host = page.split_once("://").map_or(page.as_str(), |(_, rest)| rest);
    format!("users.noreply.{}", host.split(['/', ':']).next().unwrap_or_default())
}

/// The email an account commits with unless it's told another: its main
/// one when its profile shows it, else the private one.
pub fn preferred_email(account: &crate::Account) -> String {
    if let Some(shown) = account.emails.first().filter(|_| account.shows_email) {
        return shown.clone();
    }
    let host = format!("@{}", private_email_host(&account.endpoint));
    account.emails.iter().find(|e| e.to_lowercase().ends_with(&host)).cloned().unwrap_or_else(|| private_email(account))
}

/// The address GitHub gives an account to hide its own.
pub fn private_email(account: &crate::Account) -> String {
    format!("{}+{}@{}", account.id, account.login, private_email_host(&account.endpoint))
}

/// Whether commits with this email are the account's: one of its verified
/// addresses, or its private one in the form of now or before.
pub fn is_email_of(account: &crate::Account, email: &str) -> bool {
    let older = format!("{}@{}", account.login, private_email_host(&account.endpoint));
    account.emails.iter().chain([&private_email(account), &older]).any(|e| e.eq_ignore_ascii_case(email.trim()))
}

/// GitHub's coding agent, which can be credited on GitHub.com.
fn copilot() -> Person {
    Person { login: "Copilot".into(), name: Some("Copilot".into()), email: "198982749+Copilot@users.noreply.github.com".into() }
}

impl Api<'_> {
    /// Who can be mentioned in a repository.
    pub fn mentionable_users(&self, owner: &str, name: &str) -> Result<Vec<Person>, ApiError> {
        #[derive(Deserialize)]
        struct User {
            login: String,
            name: Option<String>,
            email: Option<String>,
        }
        let path = format!("repos/{}/{}/mentionables/users", encode_component(owner), encode_component(name));
        let response = self.request(Method::Get, &path, Some("application/vnd.github.jerry-maguire-preview"))?;
        let mut people: Vec<Person> = if response.status == 404 {
            Vec::new()
        } else {
            parsed::<Vec<User>>(&response)?
                .into_iter()
                .map(|u| {
                    let email = u.email.filter(|e| !e.is_empty()).unwrap_or_else(|| format!("{}@{}", u.login, private_email_host(self.endpoint)));
                    Person { login: u.login, name: u.name.filter(|n| !n.is_empty()), email }
                })
                .collect()
        };
        if is_dot_com(self.endpoint) && !people.iter().any(|p| p.login == "Copilot") {
            people.push(copilot());
        }
        Ok(people)
    }

    /// The person with a login: None when there's none, or it's an
    /// organization's or an app's.
    pub fn user(&self, login: &str) -> Result<Option<Person>, ApiError> {
        #[derive(Deserialize)]
        struct User {
            id: i64,
            login: String,
            name: Option<String>,
            email: Option<String>,
            #[serde(rename = "type")]
            kind: String,
        }
        let response = self.request(Method::Get, &format!("users/{}", encode_component(login)), None)?;
        if response.status == 404 {
            return Ok(None);
        }
        let user: User = parsed(&response)?;
        if user.kind != "User" {
            return Ok(None);
        }
        let email = user.email.filter(|e| !e.is_empty()).unwrap_or_else(|| format!("{}+{}@{}", user.id, user.login, private_email_host(self.endpoint)));
        Ok(Some(Person { name: user.name.filter(|n| !n.is_empty()), login: user.login, email }))
    }
}

/// The people whose login or name has `query`, the earliest matches first.
pub fn matching_people<'a>(people: &'a [Person], query: &str) -> Vec<&'a Person> {
    let query = query.to_lowercase();
    let mut hits: Vec<(usize, String, &Person)> = people
        .iter()
        .filter_map(|p| {
            let text = format!("{} {}", p.login, p.name.as_deref().unwrap_or_default()).trim().to_lowercase();
            text.find(&query).map(|at| (at, p.login.to_lowercase(), p))
        })
        .collect();
    hits.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    hits.into_iter().take(MAXIMUM_MATCHES).map(|(_, _, p)| p).collect()
}
