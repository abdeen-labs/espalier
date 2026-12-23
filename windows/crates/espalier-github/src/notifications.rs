//! What's worth a notification on the user's pull requests: checks that
//! failed on their commit, a review, or a comment (NotificationsPoller).
//! The first look at a pull request only notes what's there.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Deserialize;

use crate::accounts::Account;
use crate::api::{or_default, Api, Owner, PullRequest};
use crate::checks::{is_failure, CheckStatus};
use crate::http::ApiError;
use crate::remotes::encode_component;

const BODY_LENGTH: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Verdict {
    Approved,
    ChangesRequested,
    Commented,
    /// Pending, dismissed, or one added since.
    #[serde(other)]
    Other,
}

/// A review of, or a comment on, a pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestEvent {
    pub author: String,
    pub avatar_url: String,
    pub verdict: Verdict,
    /// "approved", "requested changes on", "reviewed" or "commented on".
    pub verb: &'static str,
    /// In seconds since 1970.
    pub at: Option<i64>,
    pub body: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub body: String,
    pub number: u64,
    /// None for checks that failed.
    pub event: Option<PullRequestEvent>,
}

#[derive(Deserialize)]
struct State {
    state: String,
    updated_at: String,
}

#[derive(Clone, Deserialize)]
struct RawReview {
    id: u64,
    #[serde(default, deserialize_with = "or_default")]
    user: Owner,
    #[serde(default, deserialize_with = "or_default")]
    body: String,
    #[serde(default)]
    html_url: String,
    submitted_at: Option<String>,
    state: Verdict,
}

#[derive(Clone, Deserialize)]
struct RawComment {
    id: u64,
    #[serde(default, deserialize_with = "or_default")]
    user: Owner,
    #[serde(default, deserialize_with = "or_default")]
    body: String,
    #[serde(default)]
    html_url: String,
    created_at: String,
}

fn seconds(text: &str) -> Option<i64> {
    text.parse::<jiff::Timestamp>().ok().map(|t| t.as_second())
}

/// The first characters, counting an emoji's variation selector with it.
fn shortened(text: &str) -> String {
    let is_selector = |c: char| ('\u{fe00}'..='\u{fe0f}').contains(&c);
    let mut kept = 0;
    for (ix, c) in text.char_indices() {
        if !is_selector(c) {
            if kept == BODY_LENGTH {
                return format!("{}\u{2026}", &text[..ix]);
            }
            kept += 1;
        }
    }
    text.to_string()
}

#[derive(Default)]
struct Watch {
    updated_at: String,
    reviews: HashSet<u64>,
    issue_comments: HashSet<u64>,
    review_comments: HashSet<u64>,
}

/// What was seen of the pull requests of one repository.
#[derive(Default)]
pub struct Watcher {
    watches: HashMap<u64, Watch>,
    has_checks: HashSet<u64>,
    /// The check runs that were seen, or came with a notification.
    seen_runs: HashSet<u64>,
    /// Commits that aren't the user's, or aren't here.
    others_commits: HashSet<String>,
}

impl Watcher {
    /// Looks at each pull request, and answers what's new. `author_email`
    /// is a commit's, when it's in the repository. A pull request that
    /// can't be read is looked at again next time.
    pub fn look(
        &mut self,
        api: &Api,
        (owner, name): (&str, &str),
        account: &Account,
        watched: &[PullRequest],
        author_email: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<Notification> {
        let is_watched = |number: &u64| watched.iter().any(|p| p.number == *number);
        self.watches.retain(|number, _| is_watched(number));
        self.has_checks.retain(is_watched);
        let repo = format!("repos/{}/{}", encode_component(owner), encode_component(name));
        let mut found = Vec::new();
        for pull in watched {
            let Ok(response) = api.request(crate::http::Method::Get, &format!("{repo}/pulls/{}", pull.number), None) else { continue };
            let (Ok(now), Ok(fresh)) = (crate::http::parsed::<State>(&response), crate::http::parsed::<PullRequest>(&response)) else { continue };
            if now.state != "open" {
                continue;
            }
            if pull.user.login.eq_ignore_ascii_case(&account.login) {
                // What can't be read now is asked for again from the same point.
                found.extend(self.reviews_and_comments(api, &repo, account, pull, now.updated_at).unwrap_or_default());
            }
            found.extend(self.checks(api, (owner, name), account, pull, &fresh.head.sha, author_email));
        }
        found
    }

    fn reviews_and_comments(&mut self, api: &Api, repo: &str, account: &Account, pull: &PullRequest, updated_at: String) -> Result<Vec<Notification>, ApiError> {
        let number = pull.number;
        let before = self.watches.get(&number);
        if before.is_some_and(|w| w.updated_at == updated_at) {
            return Ok(Vec::new());
        }
        // GitHub's own time, so this computer's clock doesn't matter.
        let since = before.map_or(&updated_at, |w| &w.updated_at).clone();
        let reviews: Vec<RawReview> = api.pages::<Vec<_>>(&format!("{repo}/pulls/{number}/reviews?per_page=100"), None)?.into_iter().flatten().collect();
        let comments = |kind: &str| -> Result<Vec<RawComment>, ApiError> {
            let path = format!("{repo}/{kind}/{number}/comments?per_page=100&since={}", encode_component(&since));
            Ok(api.pages::<Vec<_>>(&path, None)?.into_iter().flatten().collect())
        };
        let (issue_comments, review_comments) = (comments("issues")?, comments("pulls")?);

        let is_first = before.is_none();
        let watch = self.watches.entry(number).or_default();
        let is_other = |user: &Owner| !user.login.eq_ignore_ascii_case(&account.login);
        let new_reviews: Vec<&RawReview> =
            reviews.iter().filter(|r| !watch.reviews.contains(&r.id) && r.state != Verdict::Other && is_other(&r.user)).collect();
        let since = seconds(&since);
        let is_new = |c: &&RawComment, seen: &HashSet<u64>| !seen.contains(&c.id) && is_other(&c.user) && seconds(&c.created_at).is_none_or(|at| Some(at) >= since);
        let mut new_comments: Vec<&RawComment> = issue_comments.iter().filter(|c| is_new(c, &watch.issue_comments)).collect();
        // A review's line comments come with its notification.
        if new_reviews.is_empty() {
            new_comments.extend(review_comments.iter().filter(|c| is_new(c, &watch.review_comments)));
        }

        let mut found = Vec::new();
        if !is_first {
            let body = |text: &str| format!("{} #{number}\n{}", pull.title, shortened(text));
            for review in new_reviews {
                let verb = match review.state {
                    Verdict::Approved => "approved",
                    Verdict::ChangesRequested => "requested changes on",
                    _ => "reviewed",
                };
                found.push(Notification {
                    title: format!("@{} {verb} your pull request", review.user.login),
                    body: body(&review.body),
                    number,
                    event: Some(PullRequestEvent {
                        author: review.user.login.clone(),
                        avatar_url: review.user.avatar_url.clone(),
                        verdict: review.state,
                        verb,
                        at: review.submitted_at.as_deref().and_then(seconds),
                        body: review.body.clone(),
                        url: review.html_url.clone(),
                    }),
                });
            }
            if let Some(comment) = new_comments.into_iter().max_by_key(|c| (seconds(&c.created_at), c.id)) {
                found.push(Notification {
                    title: format!("@{} commented on your pull request", comment.user.login),
                    body: body(&comment.body),
                    number,
                    event: Some(PullRequestEvent {
                        author: comment.user.login.clone(),
                        avatar_url: comment.user.avatar_url.clone(),
                        verdict: Verdict::Commented,
                        verb: "commented on",
                        at: seconds(&comment.created_at),
                        body: comment.body.clone(),
                        url: comment.html_url.clone(),
                    }),
                });
            }
        }
        watch.updated_at = updated_at;
        watch.reviews.extend(reviews.iter().map(|r| r.id));
        watch.issue_comments.extend(issue_comments.iter().map(|c| c.id));
        watch.review_comments.extend(review_comments.iter().map(|c| c.id));
        Ok(found)
    }

    fn checks(
        &mut self,
        api: &Api,
        (owner, name): (&str, &str),
        account: &Account,
        pull: &PullRequest,
        head: &str,
        author_email: &dyn Fn(&str) -> Option<String>,
    ) -> Option<Notification> {
        let checks = api.checks(owner, name, &pull.commit_ref(), false).ok()??.checks;
        let mut suites: BTreeMap<u64, Vec<_>> = BTreeMap::new();
        for check in &checks {
            if let Some(suite) = check.suite {
                suites.entry(suite).or_default().push(check);
            }
        }
        suites.retain(|_, runs| runs.iter().all(|c| c.status == CheckStatus::Completed));
        if self.has_checks.insert(pull.number) {
            self.seen_runs.extend(suites.values().flatten().map(|c| c.id));
            return None;
        }
        let has_news = suites.values().any(|runs| runs.iter().any(|c| is_failure(c)) && runs.iter().any(|c| !self.seen_runs.contains(&c.id)));
        if !has_news || self.others_commits.contains(head) {
            return None;
        }
        let is_own = author_email(head).is_some_and(|email| account.emails.iter().any(|e| e.eq_ignore_ascii_case(&email)));
        if !is_own {
            self.others_commits.insert(head.to_string());
            return None;
        }
        // The rest of the checks that ran with these say nothing more.
        self.seen_runs.extend(checks.iter().map(|c| c.id));
        let failed = checks.iter().filter(|c| is_failure(c)).count();
        let noun = if failed == 1 { "check" } else { "checks" };
        let short: String = head.chars().take(7).collect();
        Some(Notification {
            title: "Pull request checks failed".into(),
            body: format!("{} #{} ({short})\n{failed} {noun} failed.", pull.title, pull.number),
            number: pull.number,
            event: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_body_is_cut_between_characters() {
        assert_eq!(shortened(&"é".repeat(50)), "é".repeat(50));
        assert_eq!(shortened(&"é".repeat(51)), format!("{}…", "é".repeat(50)));
        // A selector stays with its character, and counts with it.
        let hearts = "\u{2764}\u{fe0f}".repeat(50);
        assert_eq!(shortened(&hearts), hearts);
        assert_eq!(shortened(&format!("{hearts}x")), format!("{hearts}…"));
    }
}
