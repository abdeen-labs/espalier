//! The API's calls, for one account.

use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::accounts::Account;
use crate::checks::{Check, CheckRuns, CombinedChecks, Jobs, RefStatus, WorkflowRuns};
use crate::http::{absolute, next_page, parsed, ApiError, Method, Request, Response, Transport};
use crate::remotes::encode_component;

pub struct Api<'a> {
    pub endpoint: &'a str,
    pub token: &'a str,
    pub transport: &'a dyn Transport,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Owner {
    pub login: String,
    #[serde(default)]
    pub avatar_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Repository {
    pub name: String,
    pub owner: Owner,
    pub html_url: String,
    pub clone_url: String,
    #[serde(default, rename = "private")]
    pub is_private: bool,
    #[serde(default, rename = "fork")]
    pub is_fork: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub ssh_url: String,
    #[serde(default)]
    pub default_branch: Option<String>,
}

/// What the account can do with a repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct Permissions {
    #[serde(default)]
    pub admin: bool,
    #[serde(default)]
    pub push: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct FullRepository {
    #[serde(flatten)]
    pub repository: Repository,
    /// The repository a fork was made from.
    pub parent: Option<Repository>,
    /// None when GitHub doesn't say.
    #[serde(default)]
    pub permissions: Option<Permissions>,
}

impl FullRepository {
    /// Whether the account can push. It can as far as is known.
    pub fn is_writable(&self) -> bool {
        self.permissions.is_none_or(|p| p.admin || p.push)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct PullRequestRef {
    #[serde(rename = "ref")]
    pub name: String,
    pub sha: String,
    /// None once a fork is deleted.
    pub repo: Option<Repository>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub created_at: String,
    #[serde(default, deserialize_with = "or_default")]
    pub user: Owner,
    pub head: PullRequestRef,
    pub base: PullRequestRef,
    #[serde(default, deserialize_with = "or_default")]
    pub body: String,
    #[serde(default, deserialize_with = "or_default")]
    pub draft: bool,
}

/// GitHub sends null for a deleted user, and for an empty description.
pub(crate) fn or_default<'de, D: serde::Deserializer<'de>, T: Default + Deserialize<'de>>(value: D) -> Result<T, D::Error> {
    Ok(Option::deserialize(value)?.unwrap_or_default())
}

impl PullRequest {
    /// When it was opened, in seconds since 1970.
    pub fn created(&self) -> i64 {
        self.created_at.parse::<jiff::Timestamp>().map_or(0, |t| t.as_second())
    }

    /// The ref GitHub keeps its head commit under.
    pub fn commit_ref(&self) -> String {
        format!("refs/pull/{}/head", self.number)
    }

    /// "octo:topic" for a fork's branch, else the branch.
    pub fn head_label(&self) -> String {
        match (&self.head.repo, &self.base.repo) {
            (Some(head), Some(base)) if head.owner.login != base.owner.login || head.name != base.name => {
                format!("{}:{}", head.owner.login, self.head.name)
            }
            _ => self.head.name.clone(),
        }
    }
}

const CHECKS_ACCEPT: &str = "application/vnd.github.antiope-preview+json";

impl Api<'_> {
    pub(crate) fn request(&self, method: Method, path: &str, accept: Option<&str>) -> Result<Response, ApiError> {
        self.request_with(method, path, accept, Vec::new())
    }

    pub(crate) fn request_with(&self, method: Method, path: &str, accept: Option<&str>, body: Vec<u8>) -> Result<Response, ApiError> {
        let accept = accept.unwrap_or("application/vnd.github.v3+json, application/json");
        let mut headers = vec![("Accept", accept.to_string()), ("Content-Type", "application/json".into())];
        if !self.token.is_empty() {
            headers.push(("Authorization", format!("Bearer {}", self.token)));
        }
        Ok(self.transport.send(Request { method, url: absolute(self.endpoint, path), headers, body, follows_redirects: true })?)
    }

    pub(crate) fn get<T: DeserializeOwned>(&self, path: &str, accept: Option<&str>) -> Result<T, ApiError> {
        parsed(&self.request(Method::Get, path, accept)?)
    }

    /// Every page of a list.
    pub(crate) fn pages<T: DeserializeOwned>(&self, path: &str, accept: Option<&str>) -> Result<Vec<T>, ApiError> {
        let mut pages = Vec::new();
        let mut next = Some(path.to_string());
        while let Some(path) = next {
            let response = self.request(Method::Get, &path, accept)?;
            pages.push(parsed(&response)?);
            next = next_page(response.link.as_deref()).filter(|n| *n != path);
        }
        Ok(pages)
    }

    /// The account the token is for. Its emails stay as they were when they
    /// can't be read.
    pub fn account(&self, previous_emails: &[String]) -> Result<Account, ApiError> {
        #[derive(Deserialize)]
        struct User {
            login: String,
            id: i64,
            name: Option<String>,
            #[serde(default)]
            avatar_url: String,
            plan: Option<Plan>,
        }
        #[derive(Deserialize)]
        struct Plan {
            name: String,
        }
        #[derive(Deserialize)]
        struct Email {
            email: String,
            #[serde(default)]
            primary: bool,
            #[serde(default)]
            verified: Option<bool>,
            /// Older Enterprise servers have none, and hide no email.
            visibility: Option<String>,
        }
        let user: User = self.get("user", None)?;
        let emails = self.get::<Vec<Email>>("user/emails", None).map(|mut emails| {
            emails.sort_by_key(|e| !e.primary);
            let shows = emails.first().is_some_and(|e| e.primary && e.verified != Some(false) && e.visibility.as_deref().is_none_or(|v| v == "public"));
            let emails: Vec<String> = emails.into_iter().filter(|e| e.verified != Some(false)).map(|e| e.email).collect();
            (emails, shows)
        });
        let (emails, shows_email) = emails.unwrap_or_else(|_| (previous_emails.to_vec(), false));
        Ok(Account {
            name: user.name.filter(|n| !n.is_empty()).unwrap_or_else(|| user.login.clone()),
            login: user.login,
            endpoint: self.endpoint.into(),
            token: self.token.into(),
            emails,
            shows_email,
            avatar_url: user.avatar_url,
            id: user.id,
            plan: user.plan.map(|p| p.name),
            client_id: None,
            token_expires_at: None,
        })
    }

    pub fn repository(&self, owner: &str, name: &str) -> Result<FullRepository, ApiError> {
        self.get(&format!("repos/{}/{}", encode_component(owner), encode_component(name)), None)
    }

    /// The open pull requests, newest first.
    pub fn open_pull_requests(&self, owner: &str, name: &str) -> Result<Vec<PullRequest>, ApiError> {
        let path = format!("repos/{}/{}/pulls?state=open&per_page=100", encode_component(owner), encode_component(name));
        let mut all: Vec<PullRequest> = self.pages::<Vec<PullRequest>>(&path, None)?.into_iter().flatten().collect();
        all.sort_by_key(|p| std::cmp::Reverse(p.number));
        // One opened while the pages loaded moves another onto the next.
        all.dedup_by_key(|p| p.number);
        Ok(all)
    }

    pub fn pull_request(&self, owner: &str, name: &str, number: u64) -> Result<PullRequest, ApiError> {
        self.get(&format!("repos/{}/{}/pulls/{number}", encode_component(owner), encode_component(name)), None)
    }

    /// A ref's checks, or None when it has none. With `details`, each
    /// Actions check has its workflow and steps too, which take more calls.
    pub fn checks(&self, owner: &str, name: &str, reference: &str, details: bool) -> Result<Option<CombinedChecks>, ApiError> {
        let repo = format!("repos/{}/{}", encode_component(owner), encode_component(name));
        let commit = format!("{repo}/commits/{}", encode_component(reference));
        let statuses = self.pages::<RefStatus>(&format!("{commit}/status?per_page=100"), None)?;
        let runs = self.pages::<CheckRuns>(&format!("{commit}/check-runs?per_page=100"), Some(CHECKS_ACCEPT))?;
        let mut checks: Vec<Check> = statuses.into_iter().flat_map(|p| p.statuses).map(Check::from).collect();
        let mut seen = std::collections::HashSet::new();
        checks.extend(runs.into_iter().flat_map(|p| p.check_runs).filter(|run| seen.insert(run.id)).map(Check::from));
        if details {
            self.add_steps(&repo, &mut checks);
        }
        Ok(CombinedChecks::of(checks))
    }

    /// Finds each check's workflow run and steps. What can't be loaded is
    /// left out.
    fn add_steps(&self, repo: &str, checks: &mut [Check]) {
        let mut workflows = std::collections::HashMap::new();
        let mut jobs = std::collections::HashMap::new();
        for check in checks {
            let Some(suite) = check.suite else { continue };
            let workflow = workflows.entry(suite).or_insert_with(|| {
                let path = format!("{repo}/actions/runs?event=pull_request&check_suite_id={suite}");
                self.get::<WorkflowRuns>(&path, Some(CHECKS_ACCEPT)).ok().and_then(|runs| runs.workflow_runs.into_iter().next())
            });
            let Some(workflow) = workflow.clone() else { continue };
            let jobs: &Option<Jobs> = jobs
                .entry(workflow.id)
                .or_insert_with(|| self.get(&format!("{repo}/actions/runs/{}/jobs?per_page=100", workflow.id), Some(CHECKS_ACCEPT)).ok());
            check.workflow = Some(workflow);
            if let Some(job) = jobs.iter().flat_map(|j| &j.jobs).find(|j| j.id == check.id) {
                check.url = Some(job.html_url.clone());
                check.steps = Some(job.steps.clone());
            }
        }
    }

    /// Runs a check suite's checks again.
    pub fn rerun_suite(&self, owner: &str, name: &str, suite: u64) -> Result<(), ApiError> {
        self.post(&format!("repos/{}/{}/check-suites/{suite}/rerequest", encode_component(owner), encode_component(name)))
    }

    /// Runs a workflow run's failed jobs again.
    pub fn rerun_failed_jobs(&self, owner: &str, name: &str, run: u64) -> Result<(), ApiError> {
        self.post(&format!("repos/{}/{}/actions/runs/{run}/rerun-failed-jobs", encode_component(owner), encode_component(name)))
    }

    pub fn rerun_job(&self, owner: &str, name: &str, job: u64) -> Result<(), ApiError> {
        self.post(&format!("repos/{}/{}/actions/jobs/{job}/rerun", encode_component(owner), encode_component(name)))
    }

    fn post(&self, path: &str) -> Result<(), ApiError> {
        let response = self.request(Method::Post, path, None)?;
        if response.ok() { Ok(()) } else { parsed::<serde_json::Value>(&response).map(|_| ()) }
    }
}
