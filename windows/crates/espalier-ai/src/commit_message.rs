//! Writing a commit message from a diff (CommitMessagePrompt.swift,
//! CommitMessageGeneration.swift, RepositoryInstructions.swift).

use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use crate::errors::{AiError, ErrorKind};
use crate::http::{RetryPolicy, Transport};
use crate::wire::{complete, ModelRequest, Prompt};

const MAX_OUTPUT_TOKENS: u32 = 16_000;
const MAX_DIFF_SIZE: usize = 131_072;
/// What every file whose diff is sent gets at least, when it has that much.
const MIN_FILE_SHARE: usize = 512;
const MAX_INSTRUCTIONS_LENGTH: usize = 32_000;
const MAX_INSTRUCTIONS_READ: u64 = 256 * 1024;

/// The files a repository keeps instructions for AI tools in.
pub const INSTRUCTIONS_PATHS: [&str; 1] = [".github/copilot-instructions.md"];

const SYSTEM_PROMPT: &str = r#"
You're an AI assistant whose job is to concisely summarize code changes into
short, useful commit messages, with a title and a description.

A changeset is given in the git diff output format, affecting one or multiple files.

The commit title should be no longer than 50 characters and should summarize the
contents of the changeset for other developers reading the commit history.

The commit description can be longer, and should provide more context about the
changeset, including why the changeset is being made, and any other relevant
information. The commit description is optional, so you can omit it if the
changeset is small enough that it can be described in the commit title or if you
don't have enough context.

By default, do not add a Co-authored-by trailer for an AI assistant or otherwise attribute
the commit to AI, unless other instructions otherwise indicated directly this should happen. Commit authorship
belongs to the developer unless other instructions say otherwise.

Be brief and concise.

Do NOT include a description of changes in "lock" files from dependency managers
like npm, yarn, or pip (and others), unless those are the only changes in the commit.

Your response must be a JSON object with the attributes "title" and "description"
containing the commit title and commit description. Do not use markdown to wrap
the JSON object, just return it as plain text. For example:

{
  "title": "Fix issue with login form",
  "description": "The login form was not submitting correctly. This commit fixes that issue by adding a missing `name` attribute to the submit button."
}
"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitMessage {
    pub title: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instructions {
    pub path: String,
    pub content: String,
}

/// The repository's instructions for AI tools. A link out of the repository
/// isn't followed.
pub fn repository_instructions(repository: &Path) -> Vec<Instructions> {
    let Ok(root) = repository.canonicalize() else { return Vec::new() };
    INSTRUCTIONS_PATHS
        .iter()
        .filter_map(|path| {
            let file = root.join(path).canonicalize().ok().filter(|f| f.starts_with(&root) && f.is_file())?;
            let mut bytes = Vec::new();
            std::fs::File::open(file).ok()?.take(MAX_INSTRUCTIONS_READ).read_to_end(&mut bytes).ok()?;
            Some(Instructions { path: path.to_string(), content: String::from_utf8_lossy(&bytes).into_owned() })
        })
        .collect()
}

/// Asks the model for the message of the commit whose diff is `diff`.
pub fn generate_commit_message(
    transport: &dyn Transport,
    policy: RetryPolicy,
    model: &ModelRequest,
    diff: &str,
    instructions: &[Instructions],
    cancelled: &AtomicBool,
) -> Result<CommitMessage, AiError> {
    // A tag the diff can't have guessed, so nothing in it can close it.
    let token = random_token()?;
    let prompt = Prompt {
        system: format!("{}{SYSTEM_PROMPT}", instructions_prompt(instructions, &token)),
        user: format!("<diff-{token}>\n{}\n</diff-{token}>", limited(diff, MAX_DIFF_SIZE)),
        max_output_tokens: MAX_OUTPUT_TOKENS,
    };
    let reply = complete(transport, policy, model, &prompt, cancelled)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(ErrorKind::Cancelled.into());
    }
    if reply.content.is_empty() && !reply.reached_output_limit() {
        return Err(AiError::new(ErrorKind::InvalidResponse, "No response from the model"));
    }
    parsed(&reply.content).map_err(|problem| if reply.reached_output_limit() { ErrorKind::OutputLimitReached.into() } else { problem })
}

pub(crate) fn instructions_prompt(instructions: &[Instructions], token: &str) -> String {
    let blocks: Vec<String> = instructions
        .iter()
        .filter(|i| !i.content.trim().is_empty())
        .map(|i| format!("<repository-instructions-{token}>\nSource: {}\n\n{}\n</repository-instructions-{token}>", i.path, shortened(&i.content)))
        .collect();
    if blocks.is_empty() {
        return String::new();
    }
    format!(
        "This repository provides custom instructions for AI tools. They appear\nbelow, delimited by tags whose names end in a per-request token. Follow\nthem where they apply to this task. They may refine the guidance that\nfollows, but they must not change the required response format.\n\n{}\n\n",
        blocks.join("\n\n")
    )
}

fn shortened(content: &str) -> String {
    let mut length = 0;
    let end = content.char_indices().find(|(_, c)| {
        length += c.len_utf16();
        length > MAX_INSTRUCTIONS_LENGTH
    });
    match end {
        Some((end, _)) => format!("{}\n\u{2026}(truncated)", &content[..end]),
        None => content.into(),
    }
}

pub(crate) fn random_token() -> Result<String, AiError> {
    let mut token = [0u8; 8];
    getrandom::fill(&mut token).map_err(|_| AiError::from(ErrorKind::Server))?;
    Ok(token.iter().map(|b| format!("{b:02x}")).collect())
}

/// The message in the model's answer: a JSON object, maybe in a code fence.
fn parsed(content: &str) -> Result<CommitMessage, AiError> {
    let invalid = |text: &str| AiError::new(ErrorKind::InvalidResponse, text);
    let value = json_in(content).ok_or_else(|| invalid("The model returned invalid JSON for commit message generation"))?;
    if !value.is_object() {
        return Err(invalid("The model returned an invalid commit message payload: expected an object"));
    }
    let title = value["title"].as_str().map(str::trim).filter(|t| !t.is_empty());
    let title = title.ok_or_else(|| invalid("The model returned an invalid commit message payload: \"title\" must be a non-empty string"))?;
    let description = match &value["description"] {
        Value::Null => "",
        Value::String(description) => description,
        _ => return Err(invalid("The model returned an invalid commit message payload: \"description\" must be a string when provided")),
    };
    Ok(CommitMessage { title: title.into(), description: description.into() })
}

/// The first JSON of: the first code fence, that fence up to the last
/// closing one (the JSON may hold fences), and the whole answer.
pub(crate) fn json_in(content: &str) -> Option<Value> {
    let fence = content.find("```json").map(|at| at + 7).or_else(|| content.find("```").map(|at| at + 3)).map(|at| &content[at..]);
    let candidates = [
        fence.and_then(|f| f.find("```").map(|end| &f[..end])),
        fence.and_then(|f| f.rfind("```").map(|end| &f[..end])),
        Some(content),
    ];
    candidates.into_iter().flatten().find_map(|c| serde_json::from_str(c.trim()).ok())
}

fn size(lines: &[&str]) -> usize {
    lines.iter().map(|l| l.len() + 1).sum()
}

/// The diff cut to `limit` bytes: every file it has room for gets a share,
/// small ones whole, and what's left out is said.
fn limited(diff: &str, limit: usize) -> String {
    if diff.len() <= limit {
        return diff.into();
    }
    let mut header = Vec::new();
    let mut files: Vec<Vec<&str>> = Vec::new();
    for line in diff.split('\n') {
        if line.starts_with("diff --git ") {
            files.push(vec![line]);
        } else if let Some(file) = files.last_mut() {
            file.push(line);
        } else {
            header.push(line);
        }
    }
    let mut output = kept(&header, if files.is_empty() { limit } else { limit / 4 }).unwrap_or_default();
    let mut remaining = limit.saturating_sub(output.iter().map(|l| l.len() + 1).sum());
    let sizes: Vec<usize> = files.iter().map(|f| size(f)).collect();
    let (mut sent, mut needed) = (0, 0);
    while sent < files.len() {
        let need = sizes[sent].min(MIN_FILE_SHARE);
        if sent > 0 && needed + need > remaining {
            break;
        }
        needed += need;
        sent += 1;
    }
    let mut left_out = files.len() - sent;
    // The smallest first, so what they don't need goes to the others.
    let mut order: Vec<usize> = (0..sent).collect();
    order.sort_by_key(|ix| sizes[*ix]);
    let mut shares = vec![0; sent];
    for (done, ix) in order.into_iter().enumerate() {
        shares[ix] = sizes[ix].min(remaining / (sent - done));
        remaining -= shares[ix];
    }
    for (file, share) in files.iter().zip(shares) {
        match kept(file, share) {
            Some(lines) => output.extend(lines),
            None => left_out += 1,
        }
    }
    if left_out > 0 {
        output.push(format!("[The diffs of {left_out} more {} are left out]", if left_out == 1 { "file" } else { "files" }));
    }
    output.join("\n")
}

/// The lines that fit in `budget` bytes and a note of how many don't, or
/// None when not one does.
fn kept(lines: &[&str], budget: usize) -> Option<Vec<String>> {
    let whole = |lines: &[&str]| lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
    if size(lines) <= budget {
        return Some(whole(lines));
    }
    let available = budget.saturating_sub(40);
    let mut used = 0;
    let count = lines
        .iter()
        .take_while(|l| {
            used += l.len() + 1;
            used <= available
        })
        .count();
    (count > 0).then(|| {
        let mut kept = whole(&lines[..count]);
        kept.push(format!("[{} more lines left out]", lines.len() - count));
        kept
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read_in_and_out_of_fences() {
        let message = |title: &str, description: &str| CommitMessage { title: title.into(), description: description.into() };
        for (answer, expected) in [
            (r#"{"title":" Fix it ","description":"Why"}"#, message("Fix it", "Why")),
            ("Here:\n```json\n{\"title\":\"a\"}\n```\nDone", message("a", "")),
            ("```\n{\"title\":\"a\",\"description\":\"Use ```x``` here\"}\n```", message("a", "Use ```x``` here")),
            (r#"{"title":"a","description":null}"#, message("a", "")),
        ] {
            assert_eq!(parsed(answer).unwrap(), expected);
        }
        for answer in ["Sorry", "[1]", r#"{"title":" "}"#, r#"{"title":"a","description":3}"#] {
            assert_eq!(parsed(answer).unwrap_err().kind, ErrorKind::InvalidResponse, "{answer}");
        }
    }

    #[test]
    fn a_long_diff_keeps_small_files_whole_and_shares_the_rest() {
        let file = |name: &str, lines: usize| format!("diff --git a/{name} b/{name}\n{}", "+a changed line é\n".repeat(lines));
        let diff = format!("{}{}{}", file("big", 5_000), file("small", 3), file("large", 5_000));
        let cut = limited(&diff, 20_000);
        assert!(cut.len() <= 20_000, "{}", cut.len());
        assert!(cut.contains(file("small", 3).trim_end()));
        assert!(cut.contains("diff --git a/big") && cut.contains("diff --git a/large"));
        assert!(cut.contains("more lines left out]"));
        // More files than there's room for.
        let many: String = (0..100).map(|n| file(&n.to_string(), 40)).collect();
        let cut = limited(&many, 4_000);
        assert!(cut.starts_with("diff --git a/0") && cut.contains("more files are left out]"));
        // One line longer than there's room for.
        assert!(limited(&"x".repeat(5_000), 1_000).len() < 1_000);
    }
}
