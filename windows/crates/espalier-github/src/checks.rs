//! A commit's checks: statuses and check runs as one list, what they come
//! to together, and how they're described.

use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Queued,
    Requested,
    Pending,
    Waiting,
    Completed,
    #[serde(other)]
    InProgress,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(from = "String")]
pub enum CheckConclusion {
    ActionRequired,
    Cancelled,
    TimedOut,
    Failure,
    Neutral,
    Success,
    Skipped,
    Stale,
    /// One added since: its own name.
    Other(String),
}

impl From<String> for CheckConclusion {
    fn from(name: String) -> Self {
        match name.as_str() {
            "action_required" => Self::ActionRequired,
            "cancelled" | "canceled" => Self::Cancelled,
            "timed_out" => Self::TimedOut,
            "failure" => Self::Failure,
            "neutral" => Self::Neutral,
            "success" => Self::Success,
            "skipped" => Self::Skipped,
            "stale" => Self::Stale,
            _ => Self::Other(name),
        }
    }
}

impl CheckConclusion {
    fn adjective(&self) -> &str {
        match self {
            Self::ActionRequired => "Action required",
            Self::Cancelled => "Canceled",
            Self::TimedOut => "Timed out",
            Self::Failure => "Failed",
            Self::Neutral => "Neutral",
            Self::Success => "Successful",
            Self::Skipped => "Skipped",
            Self::Stale => "Marked as stale",
            Self::Other(name) => name,
        }
    }
}

fn adjective(status: CheckStatus, conclusion: Option<&CheckConclusion>) -> &str {
    match (conclusion, status) {
        (Some(conclusion), _) => conclusion.adjective(),
        (None, CheckStatus::Queued | CheckStatus::Requested | CheckStatus::Pending) => "Queued",
        (None, CheckStatus::Waiting) => "Waiting",
        (None, _) => "In progress",
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Step {
    pub name: String,
    pub number: u64,
    pub status: CheckStatus,
    pub conclusion: Option<CheckConclusion>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkflowRun {
    pub id: u64,
    pub name: Option<String>,
    #[serde(default)]
    pub event: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub id: u64,
    pub name: String,
    pub description: String,
    pub status: CheckStatus,
    pub conclusion: Option<CheckConclusion>,
    pub app: String,
    pub url: Option<String>,
    pub suite: Option<u64>,
    pub steps: Option<Vec<Step>>,
    pub workflow: Option<WorkflowRun>,
}

/// How a check looks: its color and shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    Success,
    Failure,
    Pending,
    Neutral,
}

impl Tone {
    pub fn of(status: CheckStatus, conclusion: Option<&CheckConclusion>) -> Self {
        match conclusion {
            None if status == CheckStatus::Completed => Self::Neutral,
            None => Self::Pending,
            Some(CheckConclusion::Success) => Self::Success,
            Some(CheckConclusion::Failure | CheckConclusion::TimedOut | CheckConclusion::ActionRequired) => Self::Failure,
            Some(_) => Self::Neutral,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Passed,
    Failed,
    Running,
    Unfinished,
}

fn outcome(check: &Check) -> Outcome {
    use CheckConclusion as C;
    match &check.conclusion {
        None => Outcome::Running,
        Some(C::Success | C::Skipped | C::Neutral) => Outcome::Passed,
        Some(C::Failure | C::TimedOut | C::ActionRequired) => Outcome::Failed,
        Some(_) => Outcome::Unfinished,
    }
}

pub fn is_failure(check: &Check) -> bool {
    outcome(check) == Outcome::Failed
}

fn combined(checks: &[Check]) -> Option<Outcome> {
    [Outcome::Failed, Outcome::Running, Outcome::Unfinished, Outcome::Passed].into_iter().find(|o| checks.iter().any(|c| outcome(c) == *o))
}

/// A commit's checks, of which there's at least one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CombinedChecks {
    pub checks: Vec<Check>,
    pub tone: Tone,
    adjective: String,
}

impl CombinedChecks {
    pub fn of(checks: Vec<Check>) -> Option<Self> {
        let (tone, adjective) = match combined(&checks)? {
            Outcome::Failed => (Tone::Failure, "Failed"),
            Outcome::Passed => (Tone::Success, "Successful"),
            Outcome::Running => {
                let running = checks.iter().filter(|c| c.conclusion.is_none()).map(|c| adjective(c.status, None));
                let rank = |a: &&str| ["Queued", "Waiting", "In progress"].iter().position(|r| r == a);
                (Tone::Pending, running.max_by_key(rank).unwrap_or("In progress"))
            }
            Outcome::Unfinished => {
                let all_stale = checks.iter().filter(|c| outcome(c) == Outcome::Unfinished).all(|c| c.conclusion == Some(CheckConclusion::Stale));
                (Tone::Neutral, if all_stale { "Marked as stale" } else { "Canceled" })
            }
        };
        let adjective = adjective.to_string();
        Some(Self { checks, tone, adjective })
    }

    /// "Checks: Successful".
    pub fn tooltip(&self) -> String {
        format!("Checks: {}", self.adjective)
    }
}

pub fn checks_title(checks: &[Check]) -> &'static str {
    match combined(checks) {
        None => "No checks",
        Some(Outcome::Failed) if checks.iter().all(is_failure) => "All checks have failed",
        Some(Outcome::Failed | Outcome::Unfinished) => "Some checks were not successful",
        Some(Outcome::Running) => "Some checks haven't completed yet",
        Some(Outcome::Passed) => "All checks have passed",
    }
}

/// "2 successful, 1 failed, and 1 skipped checks", for checks or steps.
pub fn checks_summary<'a>(states: impl Iterator<Item = (CheckStatus, Option<&'a CheckConclusion>)>, noun: &str) -> String {
    let mut counts: Vec<(String, usize)> = Vec::new();
    let mut total = 0;
    for (status, conclusion) in states {
        total += 1;
        let adjective = adjective(status, conclusion).to_lowercase();
        match counts.iter_mut().find(|(a, _)| *a == adjective) {
            Some((_, count)) => *count += 1,
            None => counts.push((adjective, 1)),
        }
    }
    let parts: Vec<String> = counts.into_iter().map(|(adjective, count)| format!("{count} {adjective}")).collect();
    let sentence = match parts.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [most @ .., last] => format!("{}, and {last}", most.join(", ")),
    };
    format!("{sentence} {noun}{}", if total > 1 { "s" } else { "" })
}

fn milliseconds(started: Option<&str>, completed: Option<&str>) -> Option<i64> {
    let at = |t: &str| t.parse::<jiff::Timestamp>().ok().map(|t| t.as_millisecond());
    Some(at(completed?)? - at(started?)?)
}

fn precise(milliseconds: i64) -> String {
    let mut left = milliseconds.abs();
    let mut parts = Vec::new();
    for (unit, size) in [("d", 86_400_000), ("h", 3_600_000), ("m", 60_000), ("s", 1000)] {
        if !parts.is_empty() || left >= size || unit == "s" {
            parts.push(format!("{}{unit}", left / size));
            left %= size;
        }
    }
    parts.join(" ")
}

/// "1m 4s", or nothing for a step that hasn't finished.
pub fn duration_text(started: Option<&str>, completed: Option<&str>) -> String {
    milliseconds(started, completed).map(precise).unwrap_or_default()
}

fn description(status: CheckStatus, conclusion: Option<&CheckConclusion>, duration: Option<i64>) -> String {
    let Some(conclusion) = conclusion.filter(|_| status == CheckStatus::Completed) else { return adjective(status, None).into() };
    let adjective = conclusion.adjective();
    match (conclusion, duration) {
        (CheckConclusion::ActionRequired | CheckConclusion::Skipped | CheckConclusion::Stale, _) => adjective.into(),
        (_, Some(duration)) if duration > 0 => {
            let preposition = if *conclusion == CheckConclusion::Success { "in" } else { "after" };
            format!("{adjective} {preposition} {}", precise(duration))
        }
        _ => adjective.into(),
    }
}

pub struct CheckGroup<'a> {
    /// None when every check is in no workflow.
    pub name: Option<String>,
    pub checks: Vec<&'a Check>,
}

/// The checks by workflow, in name order with the others last. Workflows
/// name their event when there's more than one.
pub fn group_checks(checks: &[Check]) -> Vec<CheckGroup<'_>> {
    let event = |c: &Check| c.workflow.as_ref().map(|w| w.event.trim().to_string()).filter(|e| !e.is_empty());
    let mut events: Vec<String> = checks.iter().filter_map(event).collect();
    events.sort();
    events.dedup();
    let mut groups: Vec<(String, Vec<&Check>)> = Vec::new();
    for check in checks {
        let mut name = check.workflow.as_ref().and_then(|w| w.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Other".into());
        if let (true, Some(event)) = (events.len() > 1, event(check)) {
            name = format!("{name} ({event})");
        }
        if name == "Other" && check.app == "GitHub Code Scanning" {
            name = "Code scanning results".into();
        }
        match groups.iter_mut().find(|(n, _)| *n == name) {
            Some((_, group)) => group.push(check),
            None => groups.push((name, vec![check])),
        }
    }
    groups.sort_by_key(|(name, _)| (name == "Other", name.to_lowercase()));
    let is_alone = groups.len() == 1 && groups[0].0 == "Other";
    groups
        .into_iter()
        .map(|(name, mut checks)| {
            checks.sort_by_key(|c| c.name.to_lowercase());
            CheckGroup { name: (!is_alone).then_some(name), checks }
        })
        .collect()
}

// MARK: The API's own shapes

#[derive(Deserialize)]
pub(crate) struct RefStatus {
    #[serde(default)]
    pub statuses: Vec<StatusItem>,
}

#[derive(Deserialize)]
pub(crate) struct StatusItem {
    id: u64,
    state: String,
    target_url: Option<String>,
    context: String,
}

impl From<StatusItem> for Check {
    fn from(item: StatusItem) -> Self {
        let (status, conclusion) = match item.state.as_str() {
            "success" => (CheckStatus::Completed, Some(CheckConclusion::Success)),
            "pending" => (CheckStatus::InProgress, None),
            _ => (CheckStatus::Completed, Some(CheckConclusion::Failure)),
        };
        Self {
            id: item.id,
            name: item.context,
            description: description(status, conclusion.as_ref(), None),
            status,
            conclusion,
            app: String::new(),
            url: item.target_url.filter(|u| !u.is_empty()),
            suite: None,
            steps: None,
            workflow: None,
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct CheckRuns {
    #[serde(default)]
    pub check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
struct Named {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct Suite {
    id: u64,
}

#[derive(Deserialize)]
pub(crate) struct CheckRun {
    pub id: u64,
    name: String,
    status: CheckStatus,
    conclusion: Option<CheckConclusion>,
    started_at: Option<String>,
    completed_at: Option<String>,
    html_url: Option<String>,
    app: Option<Named>,
    check_suite: Option<Suite>,
}

impl From<CheckRun> for Check {
    fn from(run: CheckRun) -> Self {
        let duration = milliseconds(run.started_at.as_deref(), run.completed_at.as_deref());
        Self {
            id: run.id,
            name: run.name,
            description: description(run.status, run.conclusion.as_ref(), duration),
            status: run.status,
            conclusion: run.conclusion,
            app: run.app.map(|a| a.name).unwrap_or_default(),
            url: run.html_url,
            suite: run.check_suite.map(|s| s.id),
            steps: None,
            workflow: None,
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct WorkflowRuns {
    #[serde(default)]
    pub workflow_runs: Vec<WorkflowRun>,
}

#[derive(Deserialize)]
pub(crate) struct Jobs {
    #[serde(default)]
    pub jobs: Vec<Job>,
}

#[derive(Deserialize)]
pub(crate) struct Job {
    pub id: u64,
    pub html_url: String,
    #[serde(default)]
    pub steps: Vec<Step>,
}
