//! Creating a pull request (`POST /repos/{owner}/{repo}/pulls`), and what
//! GitHub's refusals mean.

use serde::Deserialize;

use crate::api::{Api, PullRequest};
use crate::http::{parsed, ApiError, Method, TransportError};
use crate::remotes::encode_component;

/// A pull request to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPullRequest {
    pub title: String,
    pub body: String,
    /// The branch on GitHub, with its owner when it's on a fork.
    pub head: String,
    pub base: String,
    pub is_draft: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Refusal {
    message: Option<String>,
    errors: Vec<serde_json::Value>,
}

/// What the user is told when GitHub refuses.
fn refusal(status: u16, body: &[u8], repository: &str, new: &NewPullRequest) -> String {
    let (head, base) = (&new.head, &new.base);
    if status == 404 {
        return format!("GitHub can't find {repository}, or your account can't open pull requests in it.");
    }
    let refusal: Refusal = serde_json::from_slice(body).unwrap_or_default();
    let text = |value: Option<&str>| value.filter(|m| !m.is_empty()).map(String::from);
    let reasons: Vec<String> = refusal.errors.iter().filter_map(|e| text(e.as_str().or_else(|| e.get("message")?.as_str()))).collect();
    let summary = text(refusal.message.as_deref());
    if status != 422 {
        return summary.unwrap_or_else(|| format!("GitHub answered with an error ({status})."));
    }
    let mentions = |phrase: &str| summary.iter().chain(&reasons).any(|m| m.to_lowercase().contains(phrase));
    let names = |field: &str| refusal.errors.iter().any(|e| e.get("field").and_then(|f| f.as_str()) == Some(field));
    if mentions("a pull request already exists") {
        format!("There's already an open pull request for {head}.")
    } else if mentions("no commits between") {
        format!("{base} already has every commit on {head}.")
    } else if mentions("draft pull requests are not supported") {
        format!("{repository} doesn't allow draft pull requests.")
    } else if names("base") {
        format!("{base} isn't a branch on {repository}.")
    } else if names("head") {
        format!("{head} isn't on GitHub.")
    } else if names("title") && reasons.is_empty() {
        "Enter a title for the pull request.".into()
    } else if !reasons.is_empty() {
        reasons.join(" ")
    } else {
        summary.unwrap_or_else(|| "Validation Failed".into())
    }
}

/// Why a secret may be pushed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BypassReason {
    FalsePositive,
    UsedInTests,
    WillFixLater,
}

impl BypassReason {
    fn name(self) -> &'static str {
        match self {
            BypassReason::FalsePositive => "false_positive",
            BypassReason::UsedInTests => "used_in_tests",
            BypassReason::WillFixLater => "will_fix_later",
        }
    }
}

impl Api<'_> {
    /// Lets a secret GitHub found be pushed, for the reason the user gave.
    /// The error is for the user, and ends with the page to try it on.
    pub fn bypass_push_protection(&self, owner: &str, name: &str, reason: BypassReason, id: &str, page: &str) -> Result<(), String> {
        let path = format!("repos/{}/{}/secret-scanning/push-protection-bypasses", encode_component(owner), encode_component(name));
        let body = serde_json::json!({ "reason": reason.name(), "placeholder_id": id });
        let response = self.request_with(Method::Post, &path, None, body.to_string().into_bytes());
        if response.is_ok_and(|r| r.ok()) {
            return Ok(());
        }
        Err(format!(
            "Couldn't create the push protection bypass.\n\nRepository: {owner}/{name}\nReason: {}\nPlaceholder ID: {id}\n\nTry again at: {page}",
            reason.name()
        ))
    }

    /// Opens a pull request in `owner/name`. The error is for the user.
    pub fn create_pull_request(&self, owner: &str, name: &str, new: &NewPullRequest) -> Result<PullRequest, String> {
        let body = serde_json::json!({ "title": new.title, "body": new.body, "head": new.head, "base": new.base, "draft": new.is_draft });
        let path = format!("repos/{}/{}/pulls", encode_component(owner), encode_component(name));
        let response = self.request_with(Method::Post, &path, None, body.to_string().into_bytes()).map_err(|error| match error {
            ApiError::Transport(TransportError::Untrusted) => error.to_string(),
            _ => "GitHub couldn't be reached.".into(),
        })?;
        if !response.ok() {
            return Err(refusal(response.status, &response.body, &format!("{owner}/{name}"), new));
        }
        parsed(&response).map_err(|_| "GitHub's answer couldn't be read. The pull request may have been created.".into())
    }
}
