//! Conflicts resolved by a model: its answers checked against what was
//! asked and put in the files' places (ConflictResolution.swift,
//! ConflictResolver.swift).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::Value;

use crate::commit_message::{instructions_prompt, json_in, random_token, Instructions};
use crate::conflict_chunks::chunks;
use crate::conflict_context::{find_blocks, has_opening_or_closing_marker, prompt, sanitized, split_lines};
use crate::conflict_context::{ConflictCommit, ConflictContext, ConflictFile, ConflictPullRequest, MAX_CONTENT_SIZE};
use crate::errors::{AiError, ErrorKind};
use crate::http::{RetryPolicy, Transport};
use crate::wire::{complete, ModelRequest, Prompt};

const SYSTEM_PROMPT: &str = include_str!("conflict_prompt.md");
const MAX_OUTPUT_TOKENS: u32 = 64_000;
const MOST_FILES: usize = 20;
/// Past 100 files, smaller requests get better answers.
const MOST_FILES_OF_MANY: usize = 15;
const MOST_REQUESTS_AT_ONCE: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// The whole file, resolved.
    Text(String),
    /// Of a file one side deleted.
    Keep,
    Delete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileResolution {
    pub path: String,
    pub resolution: Resolution,
    pub reasoning: String,
}

/// What a request's answer says about the files it resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub markdown: String,
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reference {
    PullRequest(ConflictPullRequest),
    Commit(ConflictCommit),
}

/// What came of asking about a context's files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConflictOutcome {
    pub resolutions: Vec<FileResolution>,
    pub summaries: Vec<Summary>,
    pub references: Vec<Reference>,
    /// The files not sent, and why.
    pub skipped: Vec<(String, String)>,
    pub failed: Vec<(String, AiError)>,
    /// Files never sent, after an error every request would get.
    pub not_attempted: Vec<String>,
}

impl ConflictOutcome {
    /// This outcome with what a retry of some of its files gave.
    pub fn merged(mut self, retry: Self) -> Self {
        let retried: Vec<&String> =
            retry.resolutions.iter().map(|r| &r.path).chain(retry.failed.iter().map(|f| &f.0)).chain(&retry.not_attempted).collect();
        self.resolutions.retain(|r| !retried.contains(&&r.path));
        self.failed.retain(|f| !retried.contains(&&f.0));
        self.not_attempted.retain(|p| !retried.contains(&p));
        self.resolutions.extend(retry.resolutions);
        self.failed.extend(retry.failed);
        self.not_attempted.extend(retry.not_attempted);
        self.summaries.extend(retry.summaries);
        for reference in retry.references {
            if !self.references.contains(&reference) {
                self.references.push(reference);
            }
        }
        self
    }
}

// MARK: Reading an answer

type Hunks = Result<Answer, String>;

#[derive(Clone, Debug)]
enum Answer {
    Action(Resolution),
    Hunks(Vec<String>),
}

struct Parsed {
    /// Each file's path, answer, and reasoning.
    files: Vec<(String, Hunks, String)>,
    summary: Option<String>,
    /// Pull requests' numbers and commits' SHAs.
    references: Vec<(bool, String)>,
}

fn parsed(content: &str) -> Result<Parsed, String> {
    const INVALID: &str = "The model returned an invalid conflict resolution payload:";
    let value = json_in(content).ok_or("The model returned invalid JSON for conflict resolution generation")?;
    if !value.is_object() {
        return Err(format!("{INVALID} expected an object"));
    }
    let resolutions = value["resolutions"].as_array().ok_or_else(|| format!("{INVALID} \"resolutions\" must be an array"))?;
    if resolutions.is_empty() {
        return Err(format!("{INVALID} \"resolutions\" must not be empty"));
    }
    let references = value["references"].as_array().into_iter().flatten().filter_map(|entry| {
        let id = entry["id"].as_str()?.trim();
        let id = id.strip_prefix('#').unwrap_or(id);
        let is_pull_request = match entry["type"].as_str()? {
            "pullRequest" if (1..=9).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()) => true,
            "commit" if (4..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit()) => false,
            _ => return None,
        };
        Some((is_pull_request, id.to_lowercase()))
    });
    let files = resolutions.iter().filter_map(|entry| {
        let path = entry["path"].as_str().filter(|p| !p.trim().is_empty())?;
        let answer = match entry["action"].as_str() {
            Some("keep") => Ok(Answer::Action(Resolution::Keep)),
            Some("delete") => Ok(Answer::Action(Resolution::Delete)),
            _ => hunks(&entry["hunks"], path).map(Answer::Hunks).map_err(|problem| format!("{INVALID} {problem}")),
        };
        Some((path.to_string(), answer, entry["reasoning"].as_str().unwrap_or_default().to_string()))
    });
    Ok(Parsed {
        files: files.collect(),
        summary: value["summary"].as_str().filter(|s| !s.trim().is_empty()).map(str::to_string),
        references: references.collect(),
    })
}

fn hunks(value: &Value, path: &str) -> Result<Vec<String>, String> {
    let hunks = value.as_array().ok_or_else(|| format!("\"hunks\" of file \"{path}\" must be an array"))?;
    if hunks.is_empty() {
        return Err(format!("\"hunks\" of file \"{path}\" must not be empty"));
    }
    hunks
        .iter()
        .enumerate()
        .map(|(j, hunk)| {
            let content = hunk["resolvedContent"].as_str().ok_or_else(|| format!("\"resolvedContent\" at hunk {j} of file \"{path}\" must be a string"))?;
            let lines = split_lines(content);
            let is_opening = |l: &&str| l.strip_prefix("<<<<<<<").is_some_and(|rest| rest.starts_with(char::is_whitespace));
            if lines.iter().any(is_opening) && lines.contains(&"=======") {
                return Err(format!("hunk {j} of file \"{path}\" still contains conflict markers"));
            }
            Ok(content.to_string())
        })
        .collect()
}

/// A path as models tend to write it back.
fn path_key(path: &str) -> String {
    let path = sanitized(path).trim().replace('\\', "/");
    let mut parts = path.split('/').enumerate().filter(|(i, part)| *i == 0 || !part.is_empty()).map(|(_, p)| p).collect::<Vec<_>>();
    if parts.len() > 1 && parts[0] == "." {
        parts.remove(0);
    }
    parts.join("/")
}

/// The files the answer resolves, and why it doesn't resolve the others.
fn checked(answer: &Parsed, files: &[ConflictFile]) -> (Vec<FileResolution>, Vec<(String, String)>) {
    let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
    for (ix, file) in files.iter().enumerate() {
        by_key.entry(path_key(&file.path)).or_default().push(ix);
    }
    let file_of = |path: &str| {
        files.iter().position(|f| f.path == path).or_else(|| match by_key.get(&path_key(path)).map(Vec::as_slice) {
            Some([ix]) => Some(*ix),
            _ => None,
        })
    };
    let mut answers = vec![Vec::new(); files.len()];
    for (path, answer, reasoning) in &answer.files {
        if let Some(ix) = file_of(path) {
            answers[ix].push((answer, reasoning));
        }
    }
    let (mut resolutions, mut unresolved) = (Vec::new(), Vec::new());
    for (file, answers) in files.iter().zip(answers) {
        let path = &file.path;
        let resolution = match answers[..] {
            [] => Err(format!("The model did not return a resolution for \"{path}\"")),
            [(answer, reasoning)] => answer.clone().and_then(|a| resolution(file, a)).map(|r| (r, reasoning)),
            _ => Err(format!("The model returned more than one resolution for \"{path}\"")),
        };
        match resolution {
            Ok((resolution, reasoning)) => resolutions.push(FileResolution { path: path.clone(), resolution, reasoning: reasoning.clone() }),
            Err(problem) => unresolved.push((path.clone(), problem)),
        }
    }
    (resolutions, unresolved)
}

fn resolution(file: &ConflictFile, answer: Answer) -> Result<Resolution, String> {
    let path = &file.path;
    let hunks = match answer {
        Answer::Action(action) if file.deleted_by.is_some() => return Ok(action),
        Answer::Action(_) => return Err(format!("The model returned an action for \"{path}\", which is not a delete-vs-modify conflict")),
        Answer::Hunks(hunks) => hunks,
    };
    if hunks.len() != file.hunks.len() {
        return Err(format!("The model returned {} hunk(s) for \"{path}\" but expected {}", hunks.len(), file.hunks.len()));
    }
    let Some(text) = &file.text else {
        return Err(format!("Cannot reassemble resolution for \"{path}\": original file content is unavailable"));
    };
    let resolved = reassembled(text, &hunks);
    if has_opening_or_closing_marker(&resolved) {
        return Err(format!("The resolved content of \"{path}\" still contains conflict markers"));
    }
    Ok(Resolution::Text(resolved))
}

/// `text` with each conflict replaced by its resolution. Everything else
/// keeps its bytes, and the new lines take the line ending above them.
fn reassembled(text: &str, resolutions: &[String]) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let ending = |ix: usize| match lines[ix] {
        l if l.ends_with("\r\n") => "\r\n",
        l if l.ends_with('\n') => "\n",
        _ => "",
    };
    let bare = split_lines(text);
    let mut result = String::new();
    let mut next = 0;
    for (block, resolved) in find_blocks(&bare).iter().zip(resolutions) {
        result.extend(lines[next..block.start].iter().copied());
        if !resolved.is_empty() {
            let mut new = split_lines(resolved);
            if new.len() > 1 && new.last() == Some(&"") {
                new.pop();
            }
            for (ix, line) in new.iter().enumerate() {
                result.push_str(line);
                if ix + 1 < new.len() || !ending(block.end).is_empty() {
                    result.push_str(ending(block.start.saturating_sub(1)));
                }
            }
        }
        next = block.end + 1;
    }
    result.extend(lines[next..].iter().copied());
    result
}

// MARK: References

/// The commits and pull requests the answers cite that were in the context,
/// or else the first that says something.
fn references(cited: &[(bool, String)], context: &ConflictContext) -> Vec<Reference> {
    let commits = || context.our_commits.iter().chain(&context.their_commits);
    let pull_request = |number: u64| context.pull_requests.iter().find(|p| p.number == number).cloned().map(Reference::PullRequest);
    let mut found: Vec<Reference> = Vec::new();
    for (is_pull_request, id) in cited {
        let reference = if *is_pull_request {
            id.parse().ok().and_then(pull_request)
        } else {
            let mut matches = commits().filter(|c| c.sha.to_lowercase() == *id || (id.len() >= 7 && c.sha.to_lowercase().starts_with(id)));
            let first = matches.next();
            // A prefix of two commits says neither.
            first.filter(|f| matches.all(|c| c.sha == f.sha)).map(|commit| {
                let merged = commit.summary.trim_end().strip_suffix(')').and_then(|s| s.rsplit_once("(#")).and_then(|(_, n)| n.parse().ok());
                merged.and_then(pull_request).unwrap_or_else(|| Reference::Commit(commit.clone()))
            })
        };
        if let Some(reference) = reference.filter(|r| !found.contains(r)) {
            found.push(reference);
        }
    }
    if !found.is_empty() {
        return found;
    }
    if let Some(pr) = context.pull_requests.first() {
        return vec![Reference::PullRequest(pr.clone())];
    }
    let says_something = |c: &&ConflictCommit| {
        let summary = c.summary.trim().to_lowercase();
        let is_word = |word: &str| summary.strip_prefix(word).is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'));
        !summary.is_empty() && !["merge ", "fixup!", "squash!"].iter().any(|p| summary.starts_with(p)) && !is_word("wip") && !is_word("amend")
    };
    let theirs_first = || context.their_commits.iter().chain(&context.our_commits);
    theirs_first().find(says_something).or_else(|| theirs_first().next()).cloned().map(Reference::Commit).into_iter().collect()
}

// MARK: Asking

struct Asking<'a> {
    transport: &'a dyn Transport,
    policy: RetryPolicy,
    model: &'a ModelRequest,
    context: &'a ConflictContext,
    system: String,
    cancelled: &'a AtomicBool,
}

#[derive(Default)]
struct Asked {
    outcome: ConflictOutcome,
    cited: Vec<(bool, String)>,
    /// No other request is worth sending.
    halts: bool,
}

impl Asked {
    fn add(&mut self, other: Self) {
        self.outcome.resolutions.extend(other.outcome.resolutions);
        self.outcome.summaries.extend(other.outcome.summaries);
        self.outcome.failed.extend(other.outcome.failed);
        self.outcome.not_attempted.extend(other.outcome.not_attempted);
        self.cited.extend(other.cited);
        self.halts |= other.halts;
    }
}

enum Problem {
    Provider(AiError),
    /// The model answered, but not with what was asked.
    Answer(String),
}

impl Asking<'_> {
    fn answer(&self, files: &[ConflictFile]) -> Result<Parsed, Problem> {
        let prompt = Prompt { system: self.system.clone(), user: prompt(self.context, files), max_output_tokens: MAX_OUTPUT_TOKENS };
        let reply = complete(self.transport, self.policy, self.model, &prompt, self.cancelled).map_err(Problem::Provider)?;
        if reply.content.is_empty() && !reply.reached_output_limit() {
            return Err(Problem::Provider(AiError::new(ErrorKind::InvalidResponse, "No response from the model")));
        }
        parsed(&reply.content).map_err(|problem| {
            if reply.reached_output_limit() { Problem::Provider(ErrorKind::OutputLimitReached.into()) } else { Problem::Answer(problem) }
        })
    }

    /// Asks about files that fit in one request. An answer that can't be
    /// used is asked for once more, and a request too large is halved.
    fn ask(&self, files: &[ConflictFile], may_retry: bool) -> Result<Asked, AiError> {
        let is_cancelled = || self.cancelled.load(Ordering::Relaxed);
        if is_cancelled() {
            return Err(ErrorKind::Cancelled.into());
        }
        let error = match self.answer(files) {
            _ if is_cancelled() => return Err(ErrorKind::Cancelled.into()),
            Ok(answer) => {
                let (resolutions, unresolved) = checked(&answer, files);
                let mut asked = Asked::default();
                if !resolutions.is_empty() {
                    let paths = resolutions.iter().map(|r| r.path.clone()).collect();
                    asked.outcome.summaries.extend(answer.summary.map(|markdown| Summary { markdown, paths }));
                    asked.outcome.resolutions = resolutions;
                    asked.cited = answer.references;
                }
                if may_retry && !unresolved.is_empty() {
                    let again: Vec<ConflictFile> = files.iter().filter(|f| unresolved.iter().any(|(path, _)| *path == f.path)).cloned().collect();
                    asked.add(self.ask(&again, false)?);
                } else {
                    asked.outcome.failed = unresolved.into_iter().map(|(path, problem)| (path, AiError::new(ErrorKind::InvalidResponse, problem))).collect();
                }
                return Ok(asked);
            }
            Err(Problem::Answer(_)) if may_retry => return self.ask(files, false),
            Err(Problem::Answer(problem)) => AiError::new(ErrorKind::InvalidResponse, problem),
            Err(Problem::Provider(error)) => error,
        };
        if files.len() > 1 && matches!(error.kind, ErrorKind::RequestTooLarge | ErrorKind::OutputLimitReached) {
            let (first, second) = halves(files);
            let mut asked = self.ask(first, may_retry)?;
            if asked.halts {
                asked.outcome.not_attempted.extend(second.iter().map(|f| f.path.clone()));
            } else {
                asked.add(self.ask(second, may_retry)?);
            }
            return Ok(asked);
        }
        let halts = error.affects_all_requests();
        let failed = files.iter().map(|f| (f.path.clone(), error.clone())).collect();
        Ok(Asked { outcome: ConflictOutcome { failed, ..Default::default() }, halts, ..Default::default() })
    }
}

/// Two parts, about as much content in each.
fn halves(files: &[ConflictFile]) -> (&[ConflictFile], &[ConflictFile]) {
    let half = files.iter().map(ConflictFile::size).sum::<usize>() / 2;
    let mut size = files[0].size();
    let mut at = 1;
    while at < files.len() - 1 && size + files[at].size() <= half {
        size += files[at].size();
        at += 1;
    }
    files.split_at(at)
}

/// Asks the model to resolve the context's files, telling `progress` how
/// many are done, of how many. An error only when no file was resolved.
pub fn resolve_conflicts(
    transport: &dyn Transport,
    policy: RetryPolicy,
    model: &ModelRequest,
    context: &ConflictContext,
    instructions: &[Instructions],
    cancelled: &AtomicBool,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<ConflictOutcome, AiError> {
    let (skipped, files): (Vec<_>, Vec<_>) = context.files.iter().cloned().partition(|f| f.skipped.is_some());
    let skipped = skipped.into_iter().map(|f| (f.path, f.skipped.unwrap_or_default())).collect();
    if files.is_empty() {
        return Ok(ConflictOutcome { skipped, references: references(&[], context), ..Default::default() });
    }
    let total = files.len();
    progress(0, total);
    let system = format!("{}{SYSTEM_PROMPT}", instructions_prompt(instructions, &random_token()?));
    let asking = Asking { transport, policy, model, context, system, cancelled };
    let done = AtomicUsize::new(0);
    let mut all = Asked::default();
    let requests = chunks(files, if total > 100 { MOST_FILES_OF_MANY } else { MOST_FILES }, MAX_CONTENT_SIZE);
    for batch in requests.chunks(MOST_REQUESTS_AT_ONCE) {
        if all.halts {
            all.outcome.not_attempted.extend(batch.iter().flatten().map(|f| f.path.clone()));
            continue;
        }
        let answers: Vec<Result<Asked, AiError>> = std::thread::scope(|scope| {
            let threads: Vec<_> = batch
                .iter()
                .map(|files| {
                    scope.spawn(|| {
                        let asked = asking.ask(files, true)?;
                        let resolved = asked.outcome.resolutions.len();
                        progress(done.fetch_add(resolved, Ordering::Relaxed) + resolved, total);
                        Ok(asked)
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap_or_else(|_| Err(ErrorKind::Server.into()))).collect()
        });
        for answer in answers {
            all.add(answer?);
        }
    }
    if all.outcome.resolutions.is_empty() {
        if let Some((_, error)) = all.outcome.failed.first() {
            return Err(error.clone());
        }
    }
    Ok(ConflictOutcome { skipped, references: references(&all.cited, context), ..all.outcome })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::conflict_context::{ConflictContents, ConflictSide};
    use crate::http::{TransportError, WireRequest, WireResponse};
    use crate::providers::{ProviderKind, WireApi};
    use crate::wire::Credential;

    /// Answers each request in turn with a status and the model's text.
    struct Script(Mutex<Vec<(u16, String)>>, Mutex<Vec<String>>);

    impl Transport for Script {
        fn send(&self, request: &WireRequest, _: Duration) -> Result<WireResponse, TransportError> {
            self.1.lock().unwrap().push(String::from_utf8(request.body.clone()).unwrap());
            let (status, text) = self.0.lock().unwrap().remove(0);
            let body = if status == 200 {
                json!({"content": [{"type": "text", "text": text}], "stop_reason": "end_turn"})
            } else {
                json!({"error": {"message": text}})
            };
            Ok(WireResponse { status, headers: Vec::new(), body: body.to_string().into_bytes() })
        }
    }

    fn run(context: &ConflictContext, answers: Vec<(u16, String)>) -> (Result<ConflictOutcome, AiError>, Vec<String>) {
        let script = Script(Mutex::new(answers), Mutex::default());
        let model = ModelRequest {
            model: "m".into(),
            kind: ProviderKind::Anthropic,
            base_url: "https://example.com".into(),
            wire_api: WireApi::default(),
            azure_api_version: None,
            credential: Credential::None,
            effort: None,
            timeout: Duration::from_secs(5),
        };
        let policy = RetryPolicy { retries: 0, ..Default::default() };
        let outcome = resolve_conflicts(&script, policy, &model, context, &[], &AtomicBool::new(false), &|_, _| {});
        (outcome, script.1.into_inner().unwrap())
    }

    fn conflicted(path: &str) -> ConflictFile {
        ConflictFile::new(path, ConflictContents::Text("top\n<<<<<<< a\nours\n=======\ntheirs\n>>>>>>> b\nend\n".into()))
    }

    fn context(files: Vec<ConflictFile>) -> ConflictContext {
        ConflictContext { ours: "a".into(), theirs: "b".into(), files, ..Default::default() }
    }

    fn answer(path: &str, resolved: &str) -> Value {
        json!({"path": path, "hunks": [{"resolvedContent": resolved}], "reasoning": "why"})
    }

    fn reply(resolutions: &[Value]) -> (u16, String) {
        (200, json!({"summary": "### Resolution\nDone", "resolutions": resolutions}).to_string())
    }

    fn resolved(outcome: &ConflictOutcome) -> Vec<(&str, &Resolution)> {
        outcome.resolutions.iter().map(|r| (r.path.as_str(), &r.resolution)).collect()
    }

    #[test]
    fn a_resolution_replaces_only_the_conflict() {
        let one = |text: &str, with: &str| reassembled(text, &[with.into()]);
        let crlf = "a\r\n<<<<<<< a\r\nx\r\n=======\r\ny\r\n>>>>>>> b\r\nz";
        assert_eq!(one(crlf, "x\ny\n"), "a\r\nx\r\ny\r\nz");
        assert_eq!(one(crlf, ""), "a\r\nz");
        // The file's last line has no ending, and the first is a marker.
        assert_eq!(one("<<<<<<< a\nx\n=======\ny\n>>>>>>> b", "x\ny"), "x\ny");
        // A blank line is a line.
        assert_eq!(one("a\n<<<<<<< a\nx\n=======\ny\n>>>>>>> b\nz\n", "\n"), "a\n\nz\n");
        // Lines end differently in one file.
        assert_eq!(one("a\nb\r\n<<<<<<< a\nx\n=======\ny\n>>>>>>> b\nc\n", "x"), "a\nb\r\nx\r\nc\n");
    }

    #[test]
    fn unusable_answers_are_asked_for_once_more_file_by_file() {
        let deleted = ConflictFile::new("gone.txt", ConflictContents::DeletedBy(ConflictSide::Ours));
        let files = context(vec![conflicted("src/a.rs"), conflicted("b.rs"), conflicted("c.rs"), deleted]);
        let first = reply(&[
            answer("./src\\a.rs", "both"),
            answer("b.rs", "<<<<<<< a\nx\n=======\ny\n>>>>>>> b"),
            answer("c.rs", "1"),
            answer("c.rs", "2"),
            json!({"path": "gone.txt", "action": "keep"}),
            answer("unasked.rs", "x"),
        ]);
        // An action is only for a deleted file.
        let second = reply(&[answer("b.rs", "x"), json!({"path": "c.rs", "action": "delete"})]);
        let (outcome, sent) = run(&files, vec![first, second]);
        let outcome = outcome.unwrap();
        let text = |t: &str| Resolution::Text(format!("top\n{t}\nend\n"));
        assert_eq!(resolved(&outcome), [("src/a.rs", &text("both")), ("gone.txt", &Resolution::Keep), ("b.rs", &text("x"))]);
        assert_eq!(outcome.failed.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["c.rs"]);
        assert_eq!(sent.len(), 2);
        assert!(!sent[1].contains("src/a.rs") && sent[1].contains("c.rs"));
        // A retry's results take the failed file's place.
        let (retry, _) = run(&files.restricted(&["c.rs".into()]), vec![reply(&[answer("c.rs", "3")])]);
        let merged = outcome.merged(retry.unwrap());
        assert!(merged.failed.is_empty() && merged.resolutions.len() == 4);
    }

    #[test]
    fn a_marker_left_in_the_file_is_not_a_resolution() {
        let bad = || reply(&[answer("a.rs", ">>>>>>> b")]);
        let (outcome, _) = run(&context(vec![conflicted("a.rs")]), vec![bad(), bad()]);
        assert!(outcome.unwrap_err().message.contains("still contains conflict markers"));
    }

    #[test]
    fn requests_too_large_are_halved_and_refused_ones_stop_the_rest() {
        let files = context(vec![conflicted("a.rs"), conflicted("b.rs")]);
        let (outcome, sent) = run(&files, vec![(413, "big".into()), reply(&[answer("a.rs", "x")]), (401, "no".into())]);
        let outcome = outcome.unwrap();
        assert_eq!((outcome.resolutions.len(), outcome.failed.len(), sent.len()), (1, 1, 3));
        let (outcome, sent) = run(&files, vec![(413, "big".into()), (401, "no".into())]);
        assert_eq!((outcome.unwrap_err().kind, sent.len()), (ErrorKind::Authentication, 2));
    }

    #[test]
    fn citations_are_of_what_was_sent() {
        let commit = |sha: &str, summary: &str| ConflictCommit { sha: sha.into(), short_sha: sha[..7].into(), summary: summary.into(), is_on_remote: true };
        let pr = ConflictPullRequest { number: 7, title: "Tides".into(), body: String::new() };
        let (wip, squash, twin) = (commit("abcdef0123", "WIP"), commit("1234567890", "Draw tides (#7)"), commit("abcdef0999", "Fix"));
        let mut context = context(Vec::new());
        context.our_commits = vec![wip.clone(), squash];
        context.their_commits = vec![twin.clone()];
        context.pull_requests = vec![pr.clone()];
        let cited = |ids: &[&str]| ids.iter().map(|id| (false, id.to_string())).collect::<Vec<_>>();
        assert_eq!(references(&cited(&["1234567"]), &context), [Reference::PullRequest(pr)]);
        context.pull_requests.clear();
        assert_eq!(references(&cited(&["abcdef01", "abcdef0"]), &context), [Reference::Commit(wip)]);
        assert_eq!(references(&cited(&["fffffff"]), &context), [Reference::Commit(twin)]);
    }
}
