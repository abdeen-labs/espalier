//! Creating a repository to publish to, for the account or one of its
//! organizations (API.createRepository, API.fetchOrgs).

use serde::Deserialize;

use crate::api::{Api, Repository};
use crate::http::{parsed, ApiError, Method};
use crate::remotes::encode_component;

/// A repository to make on GitHub.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewRepository {
    pub name: String,
    pub description: String,
    pub is_private: bool,
    /// The organization it belongs to; None for the account's own.
    pub organization: Option<String>,
}

impl Api<'_> {
    /// The organizations the account can see, by name; empty when they
    /// can't be read.
    pub fn organizations(&self) -> Vec<String> {
        #[derive(Deserialize)]
        struct Organization {
            login: String,
        }
        let pages = self.pages::<Vec<Organization>>("user/orgs?per_page=100", None).unwrap_or_default();
        let mut logins: Vec<String> = pages.into_iter().flatten().map(|o| o.login).collect();
        logins.sort_by_key(|l| l.to_lowercase());
        logins
    }

    /// Makes a repository. The error is for the user.
    pub fn create_repository(&self, new: &NewRepository) -> Result<Repository, String> {
        let path = new.organization.as_ref().map_or("user/repos".into(), |o| format!("orgs/{}/repos", encode_component(o)));
        let body = serde_json::json!({ "name": new.name, "description": new.description, "private": new.is_private });
        let created = self.request_with(Method::Post, &path, None, body.to_string().into_bytes()).and_then(|response| parsed(&response));
        created.map_err(|error| match (error, &new.organization) {
            (ApiError::Status { message, .. }, Some(organization)) => format!("Couldn't create the repository in {organization}. {message}"),
            (ApiError::Status { message, .. }, None) => message,
            (ApiError::Unreadable, _) => "GitHub's answer couldn't be read. The repository may have been created.".into(),
            _ => "Couldn't publish the repository. Check your internet connection and try again.".into(),
        })
    }
}
