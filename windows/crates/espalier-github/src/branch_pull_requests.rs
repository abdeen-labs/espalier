//! The open and merged pull requests of branches in many repositories, with
//! the open ones' checks and reviews, in one GraphQL request.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::endpoints::graphql_url;
use crate::http::{parsed, ApiError, Method, Request};
use crate::Api;

const OPEN_PER_HEAD: usize = 20;
const MERGED_PER_HEAD: usize = 5;

/// What to ask about one repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchesQuery {
    pub owner: String,
    pub name: String,
    pub heads: Vec<String>,
    /// Pull requests whose state is wanted, whatever their branch.
    pub numbers: Vec<u64>,
}

/// The branch a pull request is from. The repository is None once a fork is
/// deleted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadBranch {
    pub name: String,
    pub repository: Option<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Pending,
    Success,
    Failure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Review {
    Approved,
    ChangesRequested,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenPullRequest {
    pub number: u64,
    pub title: String,
    /// In seconds since 1970.
    pub updated: i64,
    pub head: HeadBranch,
    pub review: Option<Review>,
    pub checks: Option<CheckState>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergedPullRequest {
    pub number: u64,
    pub head: HeadBranch,
    /// The commit the branch was at when it merged.
    pub commit: String,
    pub base: String,
    pub merged: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullRequestState {
    Open,
    Closed,
    Merged,
}

/// What GitHub says about a repository's branches, in the query's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchesAnswer {
    pub default_branch: Option<String>,
    pub open: Vec<Vec<OpenPullRequest>>,
    pub merged: Vec<Vec<MergedPullRequest>>,
    pub states: HashMap<u64, PullRequestState>,
}

impl Api<'_> {
    /// An answer for each query; None for a repository that's gone, or that
    /// the account can't see.
    pub fn branch_pull_requests(&self, queries: &[BranchesQuery]) -> Result<Vec<Option<BranchesAnswer>>, ApiError> {
        if queries.is_empty() {
            return Ok(Vec::new());
        }
        let data = self.graphql(&document(queries), variables(queries))?;
        Ok(queries.iter().enumerate().map(|(i, query)| data.get(format!("r{i}")).and_then(|value| answer(value, query))).collect())
    }

    /// The data of a GraphQL answer, which may be partial.
    fn graphql(&self, query: &str, variables: Value) -> Result<Value, ApiError> {
        let response = self.transport.send(Request {
            method: Method::Post,
            url: graphql_url(self.endpoint),
            headers: vec![
                ("Accept", "application/vnd.github.v3+json, application/json".into()),
                ("Content-Type", "application/json".into()),
                ("Authorization", format!("Bearer {}", self.token)),
            ],
            body: json!({ "query": query, "variables": variables }).to_string().into_bytes(),
            follows_redirects: true,
        })?;
        let body: Option<Value> = serde_json::from_slice(&response.body).ok();
        let errors = body.as_ref().and_then(|b| b["errors"].as_array());
        let is_limited = errors.is_some_and(|e| e.iter().any(|e| e["type"] == "RATE_LIMITED"))
            || matches!(response.status, 403 | 429) && response.rate_limit_wait.is_some();
        if is_limited {
            return Err(ApiError::RateLimited(response.rate_limit_wait));
        }
        let mut body = match body {
            Some(body) if response.ok() => body,
            _ => parsed::<Value>(&response)?,
        };
        match body["data"].take() {
            data @ Value::Object(_) => Ok(data),
            _ => Err(ApiError::Unreadable),
        }
    }
}

fn document(queries: &[BranchesQuery]) -> String {
    let mut declarations = Vec::new();
    let mut repositories = Vec::new();
    for (i, query) in queries.iter().enumerate() {
        declarations.push(format!("$o{i}:String!,$n{i}:String!"));
        let mut fields = vec!["defaultBranchRef{name}".to_string()];
        for b in 0..query.heads.len() {
            declarations.push(format!("$h{i}_{b}:String!"));
            for (alias, state, first, order, fragment) in [("b", "OPEN", OPEN_PER_HEAD, "CREATED_AT", "pr"), ("m", "MERGED", MERGED_PER_HEAD, "UPDATED_AT", "merged")] {
                fields.push(format!(
                    "{alias}{b}:pullRequests(headRefName:$h{i}_{b},states:{state},first:{first},orderBy:{{field:{order},direction:DESC}}){{nodes{{...{fragment}}}}}"
                ));
            }
        }
        fields.extend(query.numbers.iter().enumerate().map(|(p, number)| format!("p{p}:pullRequest(number:{number}){{state}}")));
        repositories.push(format!("r{i}:repository(owner:$o{i},name:$n{i}){{{}}}", fields.join(" ")));
    }
    let mut document = format!("query({}){{{}}}", declarations.join(","), repositories.join(" "));
    // GitHub refuses a query that defines a fragment it doesn't use.
    if queries.iter().any(|q| !q.heads.is_empty()) {
        document += " fragment pr on PullRequest{number title updatedAt reviewDecision headRefName headRepository{name owner{login}} commits(last:1){nodes{commit{statusCheckRollup{state}}}}} fragment merged on PullRequest{number headRefName headRefOid baseRefName mergedAt headRepository{name owner{login}}}";
    }
    document
}

fn variables(queries: &[BranchesQuery]) -> Value {
    let mut variables = Map::new();
    for (i, query) in queries.iter().enumerate() {
        variables.insert(format!("o{i}"), query.owner.clone().into());
        variables.insert(format!("n{i}"), query.name.clone().into());
        for (b, head) in query.heads.iter().enumerate() {
            variables.insert(format!("h{i}_{b}"), head.clone().into());
        }
    }
    Value::Object(variables)
}

fn answer(value: &Value, query: &BranchesQuery) -> Option<BranchesAnswer> {
    value.as_object()?;
    let nodes = |alias: &str, b: usize| value[format!("{alias}{b}")]["nodes"].as_array().cloned().unwrap_or_default();
    let states = query.numbers.iter().enumerate().filter_map(|(p, number)| {
        let state = match value[format!("p{p}")]["state"].as_str()? {
            "OPEN" => PullRequestState::Open,
            "CLOSED" => PullRequestState::Closed,
            "MERGED" => PullRequestState::Merged,
            _ => return None,
        };
        Some((*number, state))
    });
    Some(BranchesAnswer {
        default_branch: value["defaultBranchRef"]["name"].as_str().map(Into::into),
        open: (0..query.heads.len()).map(|b| nodes("b", b).iter().filter_map(open).collect()).collect(),
        merged: (0..query.heads.len()).map(|b| nodes("m", b).iter().filter_map(merged).collect()).collect(),
        states: states.collect(),
    })
}

fn time(value: &Value) -> Option<i64> {
    value.as_str()?.parse::<jiff::Timestamp>().ok().map(|t| t.as_second())
}

fn head(node: &Value) -> HeadBranch {
    let repository = &node["headRepository"];
    let repository = repository["owner"]["login"].as_str().zip(repository["name"].as_str());
    HeadBranch { name: node["headRefName"].as_str().unwrap_or_default().into(), repository: repository.map(|(o, n)| (o.into(), n.into())) }
}

fn open(node: &Value) -> Option<OpenPullRequest> {
    let rollup = node["commits"]["nodes"].as_array().and_then(|c| c.last()).and_then(|c| c["commit"]["statusCheckRollup"]["state"].as_str());
    Some(OpenPullRequest {
        number: node["number"].as_u64()?,
        title: node["title"].as_str()?.into(),
        updated: time(&node["updatedAt"]).unwrap_or(0),
        head: head(node),
        review: match node["reviewDecision"].as_str() {
            Some("APPROVED") => Some(Review::Approved),
            Some("CHANGES_REQUESTED") => Some(Review::ChangesRequested),
            _ => None,
        },
        checks: match rollup {
            Some("PENDING" | "EXPECTED") => Some(CheckState::Pending),
            Some("SUCCESS") => Some(CheckState::Success),
            Some("FAILURE" | "ERROR") => Some(CheckState::Failure),
            _ => None,
        },
    })
}

fn merged(node: &Value) -> Option<MergedPullRequest> {
    Some(MergedPullRequest {
        number: node["number"].as_u64()?,
        head: head(node),
        commit: node["headRefOid"].as_str().filter(|oid| !oid.is_empty())?.into(),
        base: node["baseRefName"].as_str().unwrap_or_default().into(),
        merged: time(&node["mergedAt"]),
    })
}

/// How long to wait after `failures` failed requests in a row, or after
/// GitHub asked for `asked`.
pub fn backoff(failures: u32, asked: Option<Duration>) -> Duration {
    const FIRST: Duration = Duration::from_secs(2 * 60);
    const LONGEST: Duration = Duration::from_secs(60 * 60);
    match asked {
        Some(asked) => asked.clamp(Duration::from_secs(60), LONGEST),
        None => (FIRST * (1 << failures.saturating_sub(1).min(10))).min(LONGEST),
    }
}
