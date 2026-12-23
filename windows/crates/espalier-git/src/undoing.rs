// Undoing the last squash, reorder, cherry-pick or revert (MultiCommitUndo),
// cherry-picking onto another branch or a new one (CherryPickOperation), and
// the commits a detached HEAD would leave behind.

use std::path::Path;

use crate::branch_edits::delete_branch;
use crate::branching::{checkout_target, create_branch_only, CheckoutTarget};
use crate::merging::{git_dir, in_progress, OperationResult};
use crate::rewriting::cherry_pick;
use crate::status::{get_status, StatusResult};
use crate::{ExecOptions, GitError, GitRuntime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoableKind {
    Squash,
    Reorder,
    CherryPick,
    Revert,
}

impl UndoableKind {
    pub fn title(self) -> &'static str {
        match self {
            UndoableKind::Squash => "Squash",
            UndoableKind::Reorder => "Reorder",
            UndoableKind::CherryPick => "Cherry-pick",
            UndoableKind::Revert => "Revert",
        }
    }
}

/// An operation as it began: enough to go back, once it's done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartedOperation {
    pub kind: UndoableKind,
    /// The branch it changes, and that branch's tip before.
    pub branch: String,
    pub undo_sha: String,
    /// The commits squashed (with the one squashed into), moved or copied.
    pub commit_count: usize,
    /// A cherry-pick made the branch, so undoing deletes it.
    pub created_branch: bool,
    /// The branch a cherry-pick began on, and goes back to.
    pub source_branch: Option<String>,
}

/// A finished operation that can be undone while its branch is checked out
/// at `result_tip` with no changes at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationUndo {
    pub operation: StartedOperation,
    pub result_tip: String,
}

/// Whether an undo can be offered in a status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoOffer {
    Offered,
    /// Not while there are changes.
    Held,
    /// The branch moved on: never again.
    Expired,
}

/// How an operation ended, and its undo when it's done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Undoable {
    pub result: OperationResult,
    pub operation: StartedOperation,
    pub undo: Option<OperationUndo>,
}

fn commits(count: usize) -> &'static str {
    if count == 1 { "commit" } else { "commits" }
}

impl OperationUndo {
    pub fn offer(&self, status: &StatusResult) -> UndoOffer {
        let is_there = status.current_branch.as_ref() == Some(&self.operation.branch) && status.current_tip.as_ref() == Some(&self.result_tip);
        match (is_there, status.files.is_empty()) {
            (false, _) => UndoOffer::Expired,
            (true, false) => UndoOffer::Held,
            (true, true) => UndoOffer::Offered,
        }
    }

    /// What's said once it's undone; nothing for a branch a cherry-pick made.
    pub fn undone_message(&self) -> Option<String> {
        let StartedOperation { kind, commit_count: n, branch, created_branch, .. } = &self.operation;
        Some(match kind {
            UndoableKind::Squash => format!("Squash of {n} {} undone.", commits(*n)),
            UndoableKind::Reorder => format!("Reorder of {n} {} undone.", commits(*n)),
            UndoableKind::CherryPick if *created_branch => return None,
            UndoableKind::CherryPick => format!("Cherry-pick undone. Removed the {n} copied {} from {branch}.", commits(*n)),
            UndoableKind::Revert => "Revert undone.".into(),
        })
    }
}

fn status_of(runtime: &GitRuntime, path: &Path) -> Result<StatusResult, GitError> {
    get_status(runtime, path, true)?.ok_or_else(|| GitError::Parse("Not a repository.".into()))
}

/// Finishes `operation`, offering its undo when it's done.
fn finished(runtime: &GitRuntime, path: &Path, operation: StartedOperation, result: OperationResult, opts: &ExecOptions) -> Undoable {
    let undo = (result == OperationResult::Completed)
        .then(|| runtime.git(&["rev-parse", "--verify", "HEAD"], path, "resolveHead", opts).ok())
        .flatten()
        .map(|o| OperationUndo { operation: operation.clone(), result_tip: o.stdout_text().trim().to_string() });
    Undoable { result, operation, undo }
}

/// Runs a squash, reorder or revert of the current branch.
pub fn run_undoable(
    runtime: &GitRuntime,
    path: &Path,
    kind: UndoableKind,
    commit_count: usize,
    opts: &ExecOptions,
    run: impl FnOnce() -> Result<OperationResult, GitError>,
) -> Result<(OperationResult, Option<Undoable>), GitError> {
    let status = status_of(runtime, path)?;
    let result = run()?;
    let (Some(branch), Some(undo_sha)) = (status.current_branch, status.current_tip) else { return Ok((result, None)) };
    let operation = StartedOperation { kind, branch, undo_sha, commit_count, created_branch: false, source_branch: None };
    let done = finished(runtime, path, operation, result, opts);
    Ok((done.result.clone(), Some(done)))
}

/// Continues `operation` with `run`, once its conflicts are resolved.
pub fn continue_undoable(
    runtime: &GitRuntime,
    path: &Path,
    operation: StartedOperation,
    opts: &ExecOptions,
    run: impl FnOnce() -> Result<OperationResult, GitError>,
) -> Result<Undoable, GitError> {
    let result = run()?;
    Ok(finished(runtime, path, operation, result, opts))
}

/// Where a cherry-pick copies commits to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CherryPickTarget {
    Branch(CheckoutTarget),
    /// A new branch, at `start` or HEAD.
    NewBranch { name: String, start: Option<String> },
}

/// Copies `shas`, oldest first, onto `target`, which is checked out. When
/// git won't, goes back to the branch it began on. Uncommitted changes are
/// refused: they'd be carried along, or in the way.
pub fn cherry_pick_onto(runtime: &GitRuntime, path: &Path, shas: &[String], target: &CherryPickTarget, opts: &ExecOptions) -> Result<Undoable, GitError> {
    if let Some(operation) = in_progress(&git_dir(runtime, path, opts)?) {
        return Err(GitError::Parse(format!("Finish or abort the {} first.", operation.name().to_lowercase())));
    }
    if shas.is_empty() {
        return Err(GitError::Parse("Unable to cherry-pick. No commits provided.".into()));
    }
    let status = status_of(runtime, path)?;
    if !status.files.is_empty() {
        return Err(GitError::Parse("Can't cherry-pick while your branch has uncommitted changes.".into()));
    }
    let source_branch = status.current_branch.clone();
    let checkout = match target {
        CherryPickTarget::Branch(target) => target.clone(),
        CherryPickTarget::NewBranch { name, start } => {
            create_branch_only(runtime, path, name, start.as_deref().unwrap_or("HEAD"), opts)?;
            CheckoutTarget::Local(name.clone())
        }
    };
    if !matches!(&checkout, CheckoutTarget::Local(name) if source_branch.as_ref() == Some(name)) {
        checkout_target(runtime, path, &checkout, opts)?;
    }
    let now = status_of(runtime, path)?;
    let (Some(branch), Some(undo_sha)) = (now.current_branch, now.current_tip) else {
        return Err(GitError::Parse("Failed to check out the target branch.".into()));
    };
    let operation = StartedOperation {
        kind: UndoableKind::CherryPick,
        branch,
        undo_sha,
        commit_count: shas.len(),
        created_branch: matches!(target, CherryPickTarget::NewBranch { .. }),
        source_branch,
    };
    match cherry_pick(runtime, path, shas, opts) {
        Ok(result) => Ok(finished(runtime, path, operation, result, opts)),
        Err(error) => {
            go_back(runtime, path, &operation, opts);
            Err(error)
        }
    }
}

/// Checks out the branch a cherry-pick began on. Failing is no reason to
/// report what came before as failed.
pub fn go_back(runtime: &GitRuntime, path: &Path, operation: &StartedOperation, opts: &ExecOptions) {
    if let Some(source) = operation.source_branch.as_ref().filter(|s| **s != operation.branch) {
        let _ = checkout_target(runtime, path, &CheckoutTarget::Local(source.clone()), opts);
    }
}

/// Undoes a finished operation: resets its branch to where it was, or for a
/// cherry-pick to a new branch deletes that branch, going to `leave_for`
/// when it didn't begin on one. Everything is checked again on a fresh
/// status, untracked files included, since a hard reset can overwrite those.
pub fn undo_operation(runtime: &GitRuntime, path: &Path, undo: &OperationUndo, leave_for: Option<&CheckoutTarget>, opts: &ExecOptions) -> Result<(), GitError> {
    let operation = &undo.operation;
    let name = operation.kind.title().to_lowercase();
    if in_progress(&git_dir(runtime, path, opts)?).is_some() {
        return Err(GitError::Parse(format!("The {name} can no longer be undone: another operation is in progress.")));
    }
    match undo.offer(&status_of(runtime, path)?) {
        UndoOffer::Offered => {}
        UndoOffer::Held => return Err(GitError::Parse(format!("Can't undo the {name} while your branch has uncommitted changes."))),
        UndoOffer::Expired => return Err(GitError::Parse(format!("The {name} can no longer be undone because {} has changed.", operation.branch))),
    }
    if operation.created_branch {
        let source = operation.source_branch.clone().map(CheckoutTarget::Local);
        let Some(target) = source.as_ref().or(leave_for) else {
            return Err(GitError::Parse("You can't delete a repository's only branch.".into()));
        };
        return delete_branch(runtime, path, &operation.branch, Some(target), None, opts);
    }
    runtime.git(&["reset", "-q", "--hard", &operation.undo_sha, "--"], path, "reset", opts)?;
    go_back(runtime, path, operation, opts);
    Ok(())
}

/// How many commits leaving a detached HEAD at `head` for `target` would
/// leave behind: those no branch, tag, remote branch, or `target` has.
pub fn commits_left_behind(runtime: &GitRuntime, path: &Path, head: &str, target: &str, opts: &ExecOptions) -> usize {
    runtime
        .git(&["rev-list", "--count", head, "--not", target, "--branches", "--tags", "--remotes"], path, "countCommitsLeftBehind", opts)
        .ok()
        .and_then(|o| o.stdout_text().trim().parse().ok())
        .unwrap_or(0)
}
