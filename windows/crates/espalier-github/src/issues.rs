//! A repository's open issues, for completing `#` in a commit message.
//! Ported from EspalierCore's AutocompleteStores.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::api::Api;
use crate::http::ApiError;
use crate::remotes::encode_component;
use crate::users::MAXIMUM_MATCHES;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Issue {
    pub number: i64,
    pub title: String,
    pub state: String,
    pub updated_at: String,
}

/// The open issues seen so far, by number.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenIssues(BTreeMap<i64, Issue>);

impl OpenIssues {
    /// When the newest change here was made: later reads ask only for what
    /// changed since. GitHub's timestamps sort as text.
    pub fn latest(&self) -> Option<&str> {
        self.0.values().map(|i| i.updated_at.as_str()).max()
    }

    /// Takes in what was read: open issues are kept, closed ones go.
    pub fn update(&mut self, issues: Vec<Issue>) {
        for issue in issues {
            if issue.state == "open" {
                self.0.insert(issue.number, issue);
            } else {
                self.0.remove(&issue.number);
            }
        }
    }

    /// The issues whose number or title has `query`, the earliest matches
    /// first; without one, the newest.
    pub fn matching(&self, query: &str) -> Vec<&Issue> {
        if query.is_empty() {
            return self.0.values().rev().take(MAXIMUM_MATCHES).collect();
        }
        let query = query.to_lowercase();
        let mut hits: Vec<(usize, &Issue)> =
            self.0.values().filter_map(|i| format!("{} {}", i.number, i.title).trim().to_lowercase().find(&query).map(|at| (at, i))).collect();
        hits.sort_by(|a, b| (a.0, &a.1.title).cmp(&(b.0, &b.1.title)));
        hits.into_iter().take(MAXIMUM_MATCHES).map(|(_, i)| i).collect()
    }
}

impl Api<'_> {
    /// The open issues, or every issue that changed at or after `since`.
    pub fn issues(&self, owner: &str, name: &str, since: Option<&str>) -> Result<Vec<Issue>, ApiError> {
        let query = match since {
            Some(since) => format!("state=all&since={}", encode_component(since)),
            None => "state=open".into(),
        };
        let path = format!("repos/{}/{}/issues?{query}&per_page=100", encode_component(owner), encode_component(name));
        Ok(self.pages::<Vec<Issue>>(&path, None)?.into_iter().flatten().collect())
    }
}
