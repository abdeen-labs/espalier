//! The repositories an account can clone (APIRepositoriesModel.swift), and
//! what to clone for one that's named (CloneInfo.swift).

use crate::http::{next_page, parsed};
use crate::{is_dot_com, Account, Api, ApiError, Method, Repository, Transport, DOT_COM_API};

/// What to give git for a repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloneInfo {
    pub url: String,
    pub default_branch: Option<String>,
}

/// A repository named in the Clone sheet.
#[derive(Clone, Copy, Debug)]
pub struct Named<'a> {
    /// None for "owner/name".
    pub host: Option<&'a str>,
    pub owner: &'a str,
    pub name: &'a str,
    /// The URL was an SSH one, which cloning keeps.
    pub is_ssh: bool,
}

const NOT_FOUND: &str = "Couldn't find that repository. Check that you're signed in and that the URL or owner/name is spelled correctly.";

impl Api<'_> {
    /// Gives each page of the account's repositories as it comes, and
    /// answers whether that was all of them. With more than a page, they're
    /// asked for by what the account is to them, which GitHub answers
    /// faster.
    pub fn repositories(&self, on_page: &mut dyn FnMut(Vec<Repository>)) -> Result<(), ApiError> {
        let next = self.repository_page("user/repos?per_page=100", on_page)?;
        if next.is_none() {
            return Ok(());
        }
        // One that fails keeps what the others have.
        let mut result = Ok(());
        for affiliation in ["owner", "collaborator", "organization_member"] {
            let mut next = Some(format!("user/repos?affiliation={affiliation}&per_page=100"));
            while let Some(path) = next.take() {
                match self.repository_page(&path, on_page) {
                    Ok(page) => next = page.filter(|p| *p != path),
                    Err(error) => result = Err(error),
                }
            }
        }
        result
    }

    fn repository_page(&self, path: &str, on_page: &mut dyn FnMut(Vec<Repository>)) -> Result<Option<String>, ApiError> {
        let response = self.request(Method::Get, path, None)?;
        // A deleted user's repository can have no owner.
        let page: Vec<serde_json::Value> = parsed(&response)?;
        on_page(page.into_iter().filter(|r| !r["owner"].is_null()).filter_map(|r| serde_json::from_value(r).ok()).collect());
        Ok(next_page(response.link.as_deref()))
    }

    /// None when the account can't see the repository.
    fn clone_info(&self, named: &Named) -> Result<Option<CloneInfo>, ApiError> {
        match self.repository(named.owner, named.name) {
            Ok(found) => {
                let found = found.repository;
                let url = if named.is_ssh && !found.ssh_url.is_empty() { found.ssh_url } else { found.clone_url };
                Ok(Some(CloneInfo { url, default_branch: found.default_branch }))
            }
            Err(ApiError::Status { status: 404, .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// What to clone for what was typed, `named` when it reads as a repository,
/// or for one picked from the list of `chosen`. A URL is cloned as typed
/// where nobody on its server could be asked.
pub fn resolve_clone(transport: &dyn Transport, accounts: &[Account], chosen: Option<&Account>, typed: &str, named: Option<Named>) -> Result<CloneInfo, String> {
    let as_typed = || CloneInfo { url: typed.into(), default_branch: None };
    // GitHub has no page for a wiki's repository.
    let Some(named) = named.filter(|_| !typed.ends_with(".wiki.git")) else { return Ok(as_typed()) };
    let look_up = |endpoint: &str, token: &str| Api { endpoint, token, transport }.clone_info(&named);
    if let Some(account) = chosen {
        return Ok(look_up(&account.endpoint, &account.token).ok().flatten().unwrap_or_else(as_typed));
    }
    let is_there = |account: &&Account| named.host.is_none_or(|host| host.eq_ignore_ascii_case(&account.host()));
    // GitHub.com's accounts first, then others', then nobody.
    let (dot_com, enterprise): (Vec<&Account>, Vec<&Account>) = accounts.iter().filter(is_there).partition(|a| is_dot_com(&a.endpoint));
    let anonymous = named.host.is_none_or(|host| host.eq_ignore_ascii_case("github.com")).then_some((DOT_COM_API, ""));
    let candidates: Vec<(&str, &str)> = dot_com.into_iter().chain(enterprise).map(|a| (a.endpoint.as_str(), a.token.as_str())).chain(anonymous).collect();
    if candidates.is_empty() {
        return Ok(as_typed());
    }
    let mut failure = None;
    let mut was_missing_on_dot_com = false;
    for (endpoint, token) in candidates {
        match look_up(endpoint, token) {
            Ok(Some(info)) => return Ok(info),
            Ok(None) => was_missing_on_dot_com |= is_dot_com(endpoint) && !token.is_empty(),
            // Nobody can see less than an account that could be asked.
            Err(_) if named.host.is_none() && token.is_empty() && was_missing_on_dot_com => {}
            Err(error) => failure = Some(error),
        }
    }
    match (named.host, failure) {
        // The user's own SSH keys may have access.
        (Some(_), Some(_)) => Ok(as_typed()),
        (Some(_), None) if named.is_ssh => Ok(as_typed()),
        (None, Some(error)) => Err(format!("Couldn't look up {}/{} on GitHub. {error}", named.owner, named.name)),
        (_, None) => Err(NOT_FOUND.into()),
    }
}

/// One owner's repositories, by name.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnerGroup {
    pub is_own: bool,
    pub owner: crate::Owner,
    pub repositories: Vec<Repository>,
}

/// The repositories by owner, `login`'s first, that have `filter` in
/// "owner/name".
pub fn group_by_owner(repositories: &[Repository], login: &str, filter: &str) -> Vec<OwnerGroup> {
    let filter = filter.trim().to_lowercase();
    let mut groups: Vec<OwnerGroup> = Vec::new();
    for repository in repositories {
        if !format!("{}/{}", repository.owner.login, repository.name).to_lowercase().contains(&filter) {
            continue;
        }
        match groups.iter_mut().find(|g| g.owner.login == repository.owner.login) {
            Some(group) => group.repositories.push(repository.clone()),
            None => groups.push(OwnerGroup {
                is_own: repository.owner.login.eq_ignore_ascii_case(login),
                owner: repository.owner.clone(),
                repositories: vec![repository.clone()],
            }),
        }
    }
    for group in &mut groups {
        group.repositories.sort_by_key(|r| r.name.to_lowercase());
    }
    groups.sort_by_key(|g| (!g.is_own, g.owner.login.to_lowercase()));
    groups
}
