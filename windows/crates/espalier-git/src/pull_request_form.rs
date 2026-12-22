//! What a new pull request's form starts with: the branches it can merge
//! into, and its title and description as GitHub's own form seeds them.

use std::path::Path;

use crate::log::{get_commits, Commit};
use crate::runner::{ExecOptions, GitRuntime};
use crate::GitError;

const TEMPLATE_FOLDERS: [&str; 3] = [".github", "", "docs"];
const TEMPLATE_NAME: &str = "pull_request_template.md";
const MAXIMUM_TEMPLATE_BYTES: usize = 64 * 1024;

/// A remote's branches, without its name, and their commits.
pub fn branches_on_remote(runtime: &GitRuntime, path: &Path, remote: &str, base: &ExecOptions) -> Result<Vec<(String, String)>, GitError> {
    let prefix = format!("refs/remotes/{remote}/");
    let out = runtime.git(&["for-each-ref", "--format=%(refname)%00%(objectname)%00%(symref)", &prefix], path, "getRemoteBranches", base)?;
    let text = out.stdout_text();
    let branches = text.lines().filter_map(|line| {
        let mut fields = line.split('\0');
        let (name, sha, symref) = (fields.next()?.strip_prefix(&prefix)?, fields.next()?, fields.next()?);
        symref.is_empty().then(|| (name.to_string(), sha.to_string()))
    });
    Ok(branches.collect())
}

/// The title and description a pull request starts with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullRequestSeed {
    pub title: String,
    pub body: String,
}

/// The only commit's message, else the branch's name; and the repository's
/// template before the commit's description. `head` and `base` are commits;
/// the template is read at `template_at`.
pub fn pull_request_seed(
    runtime: &GitRuntime,
    path: &Path,
    branch: &str,
    head: &str,
    base: Option<&str>,
    template_at: &str,
    options: &ExecOptions,
) -> PullRequestSeed {
    let range = base.map(|base| format!("{base}..{head}"));
    let commits = range.and_then(|range| get_commits(runtime, path, Some(&range), Some(2), None, &[]).ok()).unwrap_or_default();
    let only: Option<&Commit> = commits.first().filter(|_| commits.len() == 1);
    let template = template(runtime, path, template_at, options).filter(|t| !t.trim().is_empty());
    PullRequestSeed {
        title: only.map_or_else(|| title_of_branch(branch), |c| c.summary.clone()),
        body: template.or_else(|| only.map(|c| c.body.trim().to_string())).unwrap_or_default(),
    }
}

/// "fix-the-tides" as "Fix the tides".
fn title_of_branch(name: &str) -> String {
    let spaced = name.replace(['-', '_'], " ");
    let mut letters = spaced.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

struct TreeEntry {
    mode: String,
    kind: String,
    object: String,
    name: String,
}

fn tree(runtime: &GitRuntime, path: &Path, treeish: &str, options: &ExecOptions) -> Option<Vec<TreeEntry>> {
    let out = runtime.git(&["ls-tree", "-z", treeish], path, "listPullRequestTemplateTree", options).ok()?;
    let text = out.stdout_text();
    let entries = text.split('\0').filter_map(|record| {
        let (about, name) = record.split_once('\t')?;
        let mut fields = about.split(' ').map(String::from);
        Some(TreeEntry { mode: fields.next()?, kind: fields.next()?, object: fields.next()?, name: name.into() })
    });
    Some(entries.collect())
}

fn template(runtime: &GitRuntime, path: &Path, commit: &str, options: &ExecOptions) -> Option<String> {
    let find = |entries: Vec<TreeEntry>, kind: &str, name: &str| {
        // A link's text is a path, not a template.
        entries.into_iter().find(|e| e.kind == kind && e.mode != "120000" && e.name.eq_ignore_ascii_case(name))
    };
    let file = TEMPLATE_FOLDERS.iter().find_map(|folder| {
        let mut entries = tree(runtime, path, commit, options)?;
        if !folder.is_empty() {
            entries = tree(runtime, path, &find(entries, "tree", folder)?.object, options)?;
        }
        find(entries, "blob", TEMPLATE_NAME)
    })?;
    let mut text = runtime.git(&["cat-file", "blob", &file.object], path, "getPullRequestTemplate", options).ok()?.stdout;
    text.truncate(MAXIMUM_TEMPLATE_BYTES);
    Some(String::from_utf8_lossy(&text).replace("\r\n", "\n"))
}
