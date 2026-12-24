// Cherry-picking, reverting, resetting, and rewriting the current branch's
// history: squashing commits into one, and moving commits. Ported from
// GitKit's GitCherryPick, GitRevert, GitReset, GitSquash, GitReorder and the
// interactive rebase they run (GitRebase's rebaseInteractive).

use std::path::Path;

use crate::merging::{begin_operation, git_dir, in_progress, stopped_on_conflicts, InProgress, OperationResult};
use crate::{ExecOptions, GitError, GitRuntime};

fn sequencer_options(base: &ExecOptions) -> ExecOptions {
    let mut options = base.clone();
    options.env.insert("GIT_EDITOR".into(), Some(":".into()));
    options.env.insert("GIT_SEQUENCE_EDITOR".into(), None);
    options.env.insert("GIT_ADVICE".into(), None);
    options.success_exit_codes = vec![0, 1];
    options
}

fn failed(name: &str, out: &crate::GitOutput) -> GitError {
    GitError::Failed { name: name.into(), exit_code: out.exit_code, stderr: format!("{}{}", out.stdout_text(), out.stderr_text()) }
}

/// What git is in the middle of after a sequencer command: conflicts when
/// it stopped, done otherwise.
fn sequencer_result(runtime: &GitRuntime, path: &Path, name: &str, out: crate::GitOutput, base: &ExecOptions) -> Result<OperationResult, GitError> {
    if out.exit_code == 0 {
        return Ok(OperationResult::Completed);
    }
    if in_progress(&git_dir(runtime, path, base)?).is_some() && stopped_on_conflicts(runtime, path, &out, base)? {
        return Ok(OperationResult::Conflicts);
    }
    Err(failed(name, &out))
}

fn is_merge(runtime: &GitRuntime, path: &Path, sha: &str, base: &ExecOptions) -> Result<bool, GitError> {
    let out = runtime.git(&["rev-list", "--parents", "-n", "1", sha, "--"], path, "getParents", base)?;
    Ok(out.stdout_text().split_whitespace().count() > 2)
}

fn has_index_changes(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<bool, GitError> {
    let mut options = base.clone();
    options.success_exit_codes = vec![0, 1];
    Ok(runtime.git(&["diff-index", "--cached", "--quiet", "HEAD", "--"], path, "getIndexChanges", &options)?.exit_code == 1)
}

/// Applies `shas`' changes, oldest first, as new commits on the current
/// branch; a merge commit's changes are taken against its first parent.
/// Empty commits are kept. Stops on conflicts.
pub fn cherry_pick(runtime: &GitRuntime, path: &Path, shas: &[String], base: &ExecOptions) -> Result<OperationResult, GitError> {
    let mut args = vec!["cherry-pick".to_string()];
    args.extend(shas.iter().cloned());
    args.extend(["--empty=keep".to_string(), "-m".to_string(), "1".to_string()]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    begin_operation(runtime, path, "cherry-pick", base, || {
        let out = runtime.git(&refs, path, "cherryPick", &sequencer_options(base))?;
        sequencer_result(runtime, path, "cherryPick", out, base)
    })
}

/// Commits a new commit that undoes `sha`'s changes (a merge's, against
/// its first parent). Stops on conflicts.
pub fn revert(runtime: &GitRuntime, path: &Path, sha: &str, base: &ExecOptions) -> Result<OperationResult, GitError> {
    let mut args = vec!["revert", "--no-edit"];
    if is_merge(runtime, path, sha, base)? {
        args.extend(["-m", "1"]);
    }
    args.extend(["--end-of-options", sha]);
    begin_operation(runtime, path, "revert", base, || {
        let out = runtime.git(&args, path, "revert", &sequencer_options(base))?;
        sequencer_result(runtime, path, "revert", out, base)
    })
}

/// Continues a cherry-pick or revert once its conflicts are resolved; a
/// commit left with no changes is committed empty, so it still shows.
pub fn continue_sequencer(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<OperationResult, GitError> {
    let dir = git_dir(runtime, path, base)?;
    let command = match in_progress(&dir) {
        Some(InProgress::CherryPick) => "cherry-pick",
        Some(InProgress::Revert) => "revert",
        _ => return Err(GitError::Parse("There's no cherry-pick or revert to continue.".into())),
    };
    crate::merging::stage_tracked(runtime, path, base)?;
    let options = sequencer_options(base);
    if !has_index_changes(runtime, path, base)? {
        let out = runtime.git(&["commit", "--allow-empty", "--no-edit"], path, "commitEmpty", &options)?;
        if out.exit_code != 0 {
            return Err(failed("commitEmpty", &out));
        }
        if !dir.join("sequencer").join("todo").exists() {
            // Committing finished the only commit: git's done.
            let _ = runtime.git(&[command, "--quit"], path, "quitSequencer", base);
            return Ok(OperationResult::Completed);
        }
    }
    let out = runtime.git(&[command, "--continue"], path, "continueSequencer", &options)?;
    sequencer_result(runtime, path, "continueSequencer", out, base)
}

pub fn abort_sequencer(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<(), GitError> {
    let command = match in_progress(&git_dir(runtime, path, base)?) {
        Some(InProgress::Revert) => "revert",
        _ => "cherry-pick",
    };
    runtime.git(&[command, "--abort"], path, "abortSequencer", base).map(|_| ())
}

/// Moves the current branch to `sha`, keeping the changes of the commits
/// after it in the working copy.
pub fn reset_to(runtime: &GitRuntime, path: &Path, sha: &str, base: &ExecOptions) -> Result<(), GitError> {
    runtime.git(&["reset", "-q", sha, "--"], path, "reset", base).map(|_| ())
}

/// Switches to `sha` without a branch.
pub fn checkout_commit(runtime: &GitRuntime, path: &Path, sha: &str, base: &ExecOptions) -> Result<(), GitError> {
    runtime.git(&["checkout", "-q", "--detach", sha, "--"], path, "checkoutCommit", base)?;
    crate::branching::update_submodules(runtime, path, base)
}

/// A commit of the current branch's line, oldest first.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LineCommit {
    sha: String,
    summary: String,
    parents: usize,
}

/// The current branch's commits after `base` (or all of them), oldest
/// first, following first parents.
fn line_since(runtime: &GitRuntime, path: &Path, base_sha: Option<&str>, opts: &ExecOptions) -> Result<Vec<LineCommit>, GitError> {
    let range = base_sha.map(|b| format!("{b}..HEAD")).unwrap_or_else(|| "HEAD".into());
    let out = runtime.git(&["log", "--first-parent", "--reverse", "--format=%H%x00%P%x00%s", &range, "--"], path, "getLine", opts)?;
    Ok(out
        .stdout_text()
        .lines()
        .filter_map(|l| {
            let mut parts = l.split('\0');
            let sha = parts.next()?.to_string();
            let parents = parts.next()?.split_whitespace().count();
            Some(LineCommit { sha, summary: parts.next().unwrap_or("").to_string(), parents })
        })
        .collect())
}

/// Where on the line the oldest of `shas` is: the rewrite replays from
/// there, on the commit before it (or from the root).
fn rewrite_start(line: &[LineCommit], shas: &[&str]) -> Result<usize, GitError> {
    line.iter().position(|c| shas.contains(&c.sha.as_str())).ok_or_else(|| GitError::Parse("Those commits aren't on the current branch.".into()))
}

/// Runs an interactive rebase from `base` (or the root) with `todo` as its
/// list. Stops on conflicts, which Continue Rebase takes up; anything else
/// that stops it (a hook, signing, changes that cancel out) aborts it.
fn run_todo(runtime: &GitRuntime, path: &Path, base_sha: Option<&str>, todo: &str, name: &str, opts: &ExecOptions) -> Result<OperationResult, GitError> {
    let dir = tempfile::tempdir().map_err(|e| GitError::Parse(e.to_string()))?;
    let todo_path = dir.path().join("todo");
    std::fs::write(&todo_path, todo).map_err(|e| GitError::Parse(e.to_string()))?;
    // Git runs the editor with the shell, giving it the todo's path: the
    // command replaces that file with ours.
    let quoted = todo_path.display().to_string().replace('\\', "/").replace('\'', "'\\''");
    let editor = format!("sequence.editor=cat '{quoted}' >");
    let mut args = vec!["-c", &editor, "rebase", "-i", "--empty=keep"];
    let base_args: Vec<String> = match base_sha {
        Some(b) => vec!["--".into(), b.to_string()],
        None => vec!["--root".into()],
    };
    args.extend(base_args.iter().map(String::as_str));
    begin_operation(runtime, path, "rebase", opts, || {
        let out = runtime.git(&args, path, name, &sequencer_options(opts))?;
        sequencer_result(runtime, path, name, out, opts)
    })
}

fn refuse_merges(commits: &[LineCommit], verb: &str) -> Result<(), GitError> {
    if commits.iter().any(|c| c.parents > 1) {
        return Err(GitError::Parse(format!("Commits can't be {verb} across a merge commit.")));
    }
    Ok(())
}

/// A commit holding `message` (on HEAD's tree), for `fixup -C` to take
/// its message from.
fn message_commit(runtime: &GitRuntime, path: &Path, message: &str, opts: &ExecOptions) -> Result<String, GitError> {
    let mut stdin = opts.clone();
    stdin.stdin = Some(message.as_bytes().to_vec());
    let cleaned = runtime.git(&["stripspace"], path, "squashMessage", &stdin)?;
    let mut commit = opts.clone();
    commit.stdin = Some(cleaned.stdout);
    let out = runtime.git(&["commit-tree", "--no-gpg-sign", "-p", "HEAD", "-F", "-", "HEAD^{tree}"], path, "squashMessageCommit", &commit)?;
    Ok(out.stdout_text().trim().to_string())
}

/// The messages of `shas`, in that order, blank lines between.
pub fn combined_message(runtime: &GitRuntime, path: &Path, shas: &[String], opts: &ExecOptions) -> Result<String, GitError> {
    let mut args = vec!["log", "--no-walk=unsorted", "-z", "--format=%B", "--end-of-options"];
    args.extend(shas.iter().map(String::as_str));
    args.push("--");
    let out = runtime.git(&args, path, "squashMessages", opts)?;
    let text = out.stdout_text();
    Ok(text.split('\0').take(shas.len()).map(|m| m.trim_end()).collect::<Vec<_>>().join("\n\n"))
}

/// Squashes `shas` into `onto`: one commit where `onto` was, with all
/// their changes, replayed in the order they were made whichever is
/// squashed into which, and `message` (theirs combined when empty). Every
/// commit must be on the current branch's line after its last merge.
pub fn squash(runtime: &GitRuntime, path: &Path, shas: &[String], onto: &str, message: &str, opts: &ExecOptions) -> Result<OperationResult, GitError> {
    let line = line_since(runtime, path, None, opts)?;
    let mut involved: Vec<&str> = shas.iter().map(String::as_str).collect();
    if involved.contains(&onto) {
        return Err(GitError::Parse("A commit can't be squashed into itself.".into()));
    }
    involved.push(onto);
    let first = rewrite_start(&line, &involved)?;
    for sha in &involved {
        if !line.iter().any(|c| c.sha == *sha) {
            return Err(GitError::Parse("Those commits aren't on the current branch.".into()));
        }
    }
    let replayed = &line[first..];
    refuse_merges(replayed, "squashed")?;
    let base = first.checked_sub(1).map(|i| line[i].sha.clone());
    let squashed: Vec<LineCommit> = replayed.iter().filter(|c| involved.contains(&c.sha.as_str())).cloned().collect();
    let message = if message.trim().is_empty() {
        combined_message(runtime, path, &squashed.iter().map(|c| c.sha.clone()).collect::<Vec<_>>(), opts)?
    } else {
        message.to_string()
    };
    let message_sha = message_commit(runtime, path, &message, opts)?;
    let mut todo = String::new();
    for commit in replayed {
        if shas.contains(&commit.sha) {
            continue;
        }
        if commit.sha == onto {
            for (j, s) in squashed.iter().enumerate() {
                todo.push_str(&format!("{} {} {}\n", if j == 0 { "pick" } else { "fixup" }, s.sha, s.summary));
            }
            todo.push_str(&format!("fixup -C {message_sha}\n"));
            continue;
        }
        todo.push_str(&format!("pick {} {}\n", commit.sha, commit.summary));
    }
    run_todo(runtime, path, base.as_deref(), &todo, "squash", opts)
}

/// Moves `shas`, kept in their order, to just below the commit `before` in
/// History's list (newest first), or to the top when `before` is None.
pub fn reorder(runtime: &GitRuntime, path: &Path, shas: &[String], before: Option<&str>, opts: &ExecOptions) -> Result<OperationResult, GitError> {
    let line = line_since(runtime, path, None, opts)?;
    let mut involved: Vec<&str> = shas.iter().map(String::as_str).collect();
    if let Some(before) = before {
        if involved.contains(&before) {
            return Err(GitError::Parse("Commits can't be moved next to themselves.".into()));
        }
        involved.push(before);
    }
    for sha in &involved {
        if !line.iter().any(|c| c.sha == *sha) {
            return Err(GitError::Parse("Those commits aren't on the current branch.".into()));
        }
    }
    let first = rewrite_start(&line, &involved)?;
    let replayed = &line[first..];
    refuse_merges(replayed, "reordered")?;
    let base = first.checked_sub(1).map(|i| line[i].sha.clone());
    let moved: Vec<&LineCommit> = replayed.iter().filter(|c| shas.contains(&c.sha)).collect();
    let rest: Vec<&LineCommit> = replayed.iter().filter(|c| !shas.contains(&c.sha)).collect();
    // The list shows newest first, so "below `before`" is just before it in
    // history (older).
    let mut order: Vec<&LineCommit> = Vec::new();
    match before {
        Some(before) => {
            for commit in rest {
                if commit.sha == before {
                    order.extend(moved.iter().copied());
                }
                order.push(commit);
            }
        }
        None => {
            order.extend(rest);
            order.extend(moved.iter().copied());
        }
    }
    if order.iter().map(|c| &c.sha).eq(replayed.iter().map(|c| &c.sha)) {
        return Ok(OperationResult::AlreadyUpToDate);
    }
    let todo: String = order.iter().map(|c| format!("pick {} {}\n", c.sha, c.summary)).collect();
    run_todo(runtime, path, base.as_deref(), &todo, "reorder", opts)
}
