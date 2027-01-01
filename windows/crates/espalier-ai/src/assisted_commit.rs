//! Planning commits: the model groups the selected changes' units into
//! commits and writes their messages. Its answer is one JSON object that
//! owns every unit once, or an error, never a guess at what it meant
//! (AssistedCommitPlanning.swift).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{json, Map, Value};

use crate::commit_message::{instructions_prompt, random_token, Instructions};
use crate::errors::{AiError, ErrorKind};
use crate::http::{RetryPolicy, Transport};
use crate::wire::{complete, ModelRequest, Prompt};

const SYSTEM_PROMPT: &str = include_str!("assisted_prompt.md");
const GROUPING: &str = include_str!("assisted_grouping.md");
const MAX_PROMPT: usize = 4 * 1024 * 1024;
const MAX_ANSWER: usize = 1024 * 1024;
const MAX_OUTPUT_TOKENS: u32 = 16_000;

/// A selected change the model puts in a commit: a hunk, or a whole file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeUnit {
    pub id: String,
    pub is_atomic: bool,
    pub path: String,
    pub old_path: Option<String>,
    /// "added", "modified", "deleted", "renamed", or "copied".
    pub change: String,
    /// None for a file that's binary or too large.
    pub diff: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanningMode {
    Plan,
    SingleCommit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitGroup {
    pub title: String,
    pub description: Option<String>,
    pub units: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanAnswer {
    Plan(Vec<CommitGroup>),
    /// A message for all of it as one commit.
    UncertainBoundaries { title: String, description: Option<String> },
    Unsafe(String),
}

/// Asks the model for a plan of the commits `units` become.
#[allow(clippy::too_many_arguments)]
pub fn plan_commits(
    transport: &dyn Transport,
    policy: RetryPolicy,
    model: &ModelRequest,
    snapshot: &str,
    units: &[ChangeUnit],
    mode: PlanningMode,
    instructions: &[Instructions],
    cancelled: &AtomicBool,
) -> Result<PlanAnswer, AiError> {
    if units.is_empty() {
        return Err(AiError::new(ErrorKind::BadRequest, "An empty commit doesn't need a model."));
    }
    let token = random_token()?;
    let (grouping, closing) = match mode {
        PlanningMode::Plan => (GROUPING.trim_end(), "Give the complete plan in this turn. Espalier checks every commit's tree before it makes any of them."),
        PlanningMode::SingleCommit => (
            "This turn describes the whole selection as one commit; it doesn't partition it. Describe all of the selected units together.",
            "This turn MUST give a fresh message for ALL of the selected changes as ONE commit. Don't split them. No earlier message or error is provided.",
        ),
    };
    let system = SYSTEM_PROMPT.replace("{GROUPING}", grouping).replace("{CLOSING}", closing).replace("{TOKEN}", &token);
    let changes: Vec<Value> = units
        .iter()
        .map(|unit| {
            let mut change = json!({ "id": unit.id, "kind": if unit.is_atomic { "atomic" } else { "text-hunk" }, "path": unit.path });
            if let Some(old) = &unit.old_path {
                change["oldPath"] = json!(old);
            }
            match &unit.diff {
                Some(diff) => change["diff"] = json!(diff),
                None => change["status"] = json!(unit.change),
            }
            change
        })
        .collect();
    let user = format!("<diff-{token}>\n{}\n</diff-{token}>", json!({ "snapshotId": snapshot, "changes": changes }));
    if user.len() > MAX_PROMPT {
        return Err(AiError::new(ErrorKind::RequestTooLarge, "The selected changes are too large to plan as commits. Select fewer changes, or commit them manually."));
    }
    let prompt = Prompt { system: format!("{}{system}", instructions_prompt(instructions, &token)), user, max_output_tokens: MAX_OUTPUT_TOKENS };
    let reply = complete(transport, policy, model, &prompt, cancelled)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(ErrorKind::Cancelled.into());
    }
    let answer = if reply.content.is_empty() { invalid("The model didn't respond.") } else { parsed(&reply.content, snapshot, units, mode) };
    // Cut off, not malformed.
    answer.map_err(|problem| if reply.reached_output_limit() { ErrorKind::OutputLimitReached.into() } else { problem })
}

fn invalid<T>(message: impl Into<String>) -> Result<T, AiError> {
    Err(AiError::new(ErrorKind::InvalidResponse, message))
}

/// The answer, bare or in one code block with nothing around it.
fn strict_json(content: &str) -> Option<Value> {
    let content = content.trim();
    let Some(fenced) = content.strip_prefix("```") else { return serde_json::from_str(content).ok() };
    let inner = fenced.strip_suffix("```")?;
    let body = match inner.split_once('\n') {
        Some((info, body)) if info.trim().is_empty() || info.trim().eq_ignore_ascii_case("json") => body,
        Some(_) => return None,
        None => inner,
    };
    if body.contains("```") { None } else { serde_json::from_str(body.trim()).ok() }
}

fn fields<'a>(value: &'a Value, allowed: &[&str]) -> Result<&'a Map<String, Value>, AiError> {
    let Some(object) = value.as_object() else { return invalid("The model's plan isn't a JSON object.") };
    match object.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) => invalid(format!("The model's plan has a field it shouldn't (“{key}”).")),
        None => Ok(object),
    }
}

fn message(object: &Map<String, Value>) -> Result<(String, Option<String>), AiError> {
    let title = object.get("title").and_then(Value::as_str).filter(|t| !t.trim().is_empty() && !t.contains(['\r', '\n', '\0', '\u{85}', '\u{2028}', '\u{2029}']));
    let Some(title) = title else { return invalid("Every commit in the model's plan needs a title of one line.") };
    match object.get("description") {
        None | Some(Value::Null) => Ok((title.into(), None)),
        Some(Value::String(text)) if text.contains('\0') => invalid("A commit description in the model's plan contains NUL."),
        Some(Value::String(text)) => Ok((title.into(), Some(text.clone()))),
        Some(_) => invalid("A commit description in the model's plan isn't text."),
    }
}

fn parsed(content: &str, snapshot: &str, units: &[ChangeUnit], mode: PlanningMode) -> Result<PlanAnswer, AiError> {
    if content.len() > MAX_ANSWER {
        return invalid("The model's response is too long.");
    }
    let Some(value) = strict_json(content) else { return invalid("The model didn't return a plan as JSON.") };
    let object = fields(&value, &["kind", "snapshotId", "commits", "title", "description", "reason"])?;
    let text = |name: &str| object.get(name).and_then(Value::as_str);
    if text("snapshotId") != Some(snapshot) {
        return invalid("The model's plan is for other changes.");
    }
    match text("kind") {
        Some("unsafe") => {
            fields(&value, &["kind", "snapshotId", "reason"])?;
            match text("reason").filter(|r| !r.trim().is_empty() && !r.contains('\0')) {
                Some(reason) => Ok(PlanAnswer::Unsafe(reason.into())),
                None => invalid("The model declined without saying why."),
            }
        }
        Some("uncertain-boundaries") => {
            let (title, description) = message(fields(&value, &["kind", "snapshotId", "title", "description"])?)?;
            Ok(PlanAnswer::UncertainBoundaries { title, description })
        }
        Some("plan") => {
            let object = fields(&value, &["kind", "snapshotId", "commits"])?;
            let groups = object.get("commits").and_then(Value::as_array).filter(|g| !g.is_empty() && g.len() <= units.len());
            let Some(groups) = groups else { return invalid("The model's plan has no commits, or more commits than changes.") };
            if mode == PlanningMode::SingleCommit && groups.len() != 1 {
                return invalid("The model split the changes when asked for one commit.");
            }
            let mut left: HashSet<&str> = units.iter().map(|u| u.id.as_str()).collect();
            let mut commits = Vec::new();
            for group in groups {
                let group = fields(group, &["title", "description", "changeIds"])?;
                let (title, description) = message(group)?;
                let ids = group.get("changeIds").and_then(Value::as_array).filter(|ids| !ids.is_empty());
                let Some(ids) = ids else { return invalid("A commit in the model's plan has no changes.") };
                let owned: Option<Vec<String>> = ids.iter().map(|id| id.as_str().filter(|id| left.remove(id)).map(String::from)).collect();
                let Some(owned) = owned else { return invalid("The model's plan names a change that isn't selected, or names one twice.") };
                commits.push(CommitGroup { title, description, units: owned });
            }
            if !left.is_empty() {
                return invalid("The model's plan leaves out some of the selected changes.");
            }
            Ok(PlanAnswer::Plan(commits))
        }
        _ => invalid("The model returned something other than a plan."),
    }
}
