//! Git's commit-graph file (GitCommitGraph.swift). Without it, every page
//! of the history in topological order walks the whole history.

use std::path::Path;

use crate::{ExecOptions, GitError, GitRuntime};

/// Writes a commit-graph of every reachable commit when the repository's
/// objects have none, as `git maintenance` does. It changes no commits, refs
/// or files. Whether it wrote one.
pub fn write_commit_graph_if_missing(runtime: &GitRuntime, path: &Path, base: &ExecOptions) -> Result<bool, GitError> {
    let output = runtime.git(&["rev-parse", "--git-path", "objects/info"], path, "hasCommitGraph", base)?;
    // A linked worktree shares its main repository's objects.
    let info = path.join(output.stdout_text().trim());
    if info.join("commit-graph").exists() || info.join("commit-graphs").join("commit-graph-chain").exists() {
        return Ok(false);
    }
    runtime.git(&["commit-graph", "write", "--reachable", "--split", "--no-progress"], path, "writeCommitGraph", base)?;
    Ok(true)
}
