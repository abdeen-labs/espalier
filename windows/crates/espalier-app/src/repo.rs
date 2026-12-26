// What the window shows of a repository, loaded with the bundled git.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use espalier_core::graph::{is_first_node_of_track, GraphCommit, GraphLayout, GraphOptions};
use espalier_git::{get_commits, get_status, CheckoutTarget, Commit, ExecOptions, GitError, GitRuntime, StatusResult};
use espalier_theme::{BranchColors, ThemeDefinition, TrackPalette};

use crate::simple::{Base, HistoryStyle, Line, LineRequest, Unpushed};

/// A local branch, as the sidebar lists it.
#[derive(Clone, Debug)]
pub struct Branch {
    pub name: String,
    pub is_current: bool,
    /// Commits its upstream lacks, and commits it lacks of its upstream's.
    pub ahead: u32,
    pub behind: u32,
    /// Its upstream was deleted.
    pub is_gone: bool,
    /// The branch's commit.
    pub tip: String,
    /// The upstream's full name, such as `refs/remotes/origin/main`.
    pub upstream: Option<String>,
}

impl Branch {
    /// The full ref, such as `refs/heads/main`.
    pub fn reference(&self) -> String {
        format!("refs/heads/{}", self.name)
    }
}

/// Which branches History shows (HistoryScope).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HistoryScope {
    CurrentBranch,
    #[default]
    LocalBranches,
    AllBranches,
}

impl HistoryScope {
    pub const ALL: [Self; 3] = [Self::CurrentBranch, Self::LocalBranches, Self::AllBranches];

    pub fn title(self) -> &'static str {
        match self {
            Self::CurrentBranch => "Current Branch",
            Self::LocalBranches => "Local Branches",
            Self::AllBranches => "All Branches",
        }
    }
}

/// What a branch pill in a History row is.
#[derive(Clone, Debug, PartialEq)]
pub enum RefKind {
    /// The current branch: a solid pill in the prominent color.
    Current,
    /// Another local branch: a candy pill in its color.
    Local,
    /// A remote branch no local branch here tracks: a fainter candy pill
    /// with a cloud.
    Remote,
}

/// A branch pill in a History row (`RefCapsuleContent`): its name, and the
/// remote it's up to date with when its upstream is on the same commit.
#[derive(Clone, Debug)]
pub struct RowRef {
    pub name: String,
    pub kind: RefKind,
    pub remote: Option<String>,
    pub color: espalier_theme::Dynamic,
}

/// One repository's state for the window.
#[derive(Clone, Debug)]
pub struct RepoSnapshot {
    pub name: String,
    pub status: StatusResult,
    pub commits: Vec<Commit>,
    pub branches: Vec<Branch>,
    /// The remotes' branches that no local branch tracks, and their commits.
    pub remote_branches: Vec<(String, String)>,
    /// The default branch's full ref: local, or the remote's when there's
    /// no local one.
    pub default_ref: Option<String>,
    /// The branches checked out last, newest first.
    pub recent: Vec<String>,
    /// The commits History starts from.
    pub revisions: Vec<String>,
    /// Whether History has every commit it could show.
    pub is_complete: bool,
    /// The simple list's commits; None while History shows the graph.
    pub line: Option<std::sync::Arc<Line>>,
    /// The default branch, and its commit.
    pub base: Option<Base>,
    /// The tags and their commits, newest version first.
    pub tags: Vec<(String, String)>,
    /// The commit each branch's upstream is on, by the branch's name.
    pub upstream_tips: HashMap<String, String>,
    pub worktrees: Vec<espalier_git::Worktree>,
    /// The stash's entries, newest first.
    pub stashes: Vec<espalier_git::StashEntry>,
    /// History's graph: the uncommitted-work row, then a row per commit.
    pub graph: GraphLayout,
    /// The branches' colors, and the graph's tracks'.
    pub branch_colors: BranchColors,
    pub tracks: TrackPalette,
    /// Each shown commit's branch pills, by SHA: the current branch, the
    /// other local branches, then remote branches (refCapsules).
    pub refs: HashMap<String, Vec<RowRef>>,
    /// Commits not pushed yet: the current branch's that its upstream
    /// lacks, or with no upstream, HEAD's on no remote (loadLocalCommitSHAs).
    pub local_commits: std::collections::HashSet<String>,
    /// Each changed file's added and deleted lines.
    pub line_counts: HashMap<String, (u32, u32)>,
    /// Who commits here: git's author name and email.
    pub author: Option<(String, String)>,
    /// The remotes, `origin` first.
    pub remotes: Vec<String>,
    pub pull_rebases: bool,
    /// The user's remotes, and whether a push also goes to each.
    pub push_remotes: Vec<(String, bool)>,
    /// A merge, rebase, cherry-pick or revert git is in the middle of.
    pub in_progress: Option<espalier_git::InProgress>,
    /// The git folder.
    pub git_dir: std::path::PathBuf,
    /// Each conflicted file's conflicts left in its text.
    pub conflict_markers: HashMap<String, usize>,
    /// The conflicted files that can't have markers, such as images.
    pub unmergeable: HashSet<String>,
}

/// How many commits History loads at a time.
pub const HISTORY_PAGE: usize = 1_000;
/// How many unpushed commits are looked for.
const LOCAL_COMMIT_LIMIT: usize = 100;

/// What History needs of the repository.
#[derive(Clone, Debug)]
pub struct HistoryRequest {
    pub scope: HistoryScope,
    pub style: HistoryStyle,
    /// The branch the simple list shows instead of the current one.
    pub branch: Option<String>,
    pub limit: usize,
}

impl RepoSnapshot {
    /// The entries the app stashed on the current branch, newest first.
    pub fn current_stashes(&self) -> impl Iterator<Item = &espalier_git::StashEntry> {
        let current = self.status.current_branch.as_deref();
        self.stashes.iter().filter(move |e| e.branch.is_some() && e.branch.as_deref() == current)
    }

    pub fn load(runtime: &GitRuntime, path: &Path, theme: &ThemeDefinition, request: &HistoryRequest) -> Result<Self, GitError> {
        let (scope, limit) = (request.scope, request.limit);
        // Starting git is slow on Windows, so what doesn't depend on another
        // answer is asked for at once, in two rounds.
        let options = &ExecOptions::default();
        let first = std::thread::scope(|scope| {
            let status = scope.spawn(|| get_status(runtime, path, true));
            let refs = scope.spawn(|| {
                let format = "--format=%(refname:short)%00%(HEAD)%00%(upstream:track,nobracket)%00%(objectname)%00%(upstream)";
                runtime.git(&["for-each-ref", format, "refs/heads"], path, "getBranches", options)
            });
            let tags = scope.spawn(|| {
                runtime.git(&["for-each-ref", "--format=%(refname:strip=2)%00%(objectname)%00%(*objectname)", "refs/tags"], path, "getTags", options)
            });
            let remote_tips = scope.spawn(|| ref_tips(runtime, path, "refs/remotes"));
            let remote_head = scope.spawn(|| git_line(runtime, path, &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"]));
            let default_setting = scope.spawn(|| git_line(runtime, path, &["config", "--get", "init.defaultBranch"]));
            let recent = scope.spawn(|| espalier_git::recent_branch_names(runtime, path, 6, options));
            let ident = scope.spawn(|| runtime.git(&["var", "GIT_AUTHOR_IDENT"], path, "getAuthorIdentity", options));
            let remotes = scope.spawn(|| espalier_git::get_remotes(runtime, path, options));
            let stashes = scope.spawn(|| espalier_git::get_stashes(runtime, path, options));
            let git_dir = scope.spawn(|| espalier_git::git_dir(runtime, path, options));
            let worktrees = scope.spawn(|| espalier_git::list_worktrees(runtime, path, options));
            let rebases = scope.spawn(|| espalier_git::pull_rebases(runtime, path, options));
            let push_remotes = scope.spawn(|| espalier_git::push_remotes(runtime, path, options).unwrap_or_default());
            (
                join(status),
                (join(refs), join(tags), join(remote_tips), join(remote_head), join(default_setting), join(recent)),
                (join(ident), join(remotes), join(stashes), join(git_dir), join(worktrees), (join(rebases), join(push_remotes))),
            )
        });
        let (status, (refs, tags, remote_tips, remote_head, default_setting, recent), (ident, remotes, stashes, git_dir, worktrees, (pull_rebases, push_remotes))) = first;
        let status = status?.ok_or_else(|| GitError::Parse(format!("{} isn't a git repository", path.display())))?;
        let (refs, tags, remote_tips, recent) = (refs?, tags?, remote_tips?, recent?);
        let (remotes, stashes, git_dir, worktrees) = (remotes?, stashes?, git_dir?, worktrees?);
        let branches: Vec<Branch> = refs
            .stdout_text()
            .lines()
            .filter_map(|line| {
                let mut parts = line.split('\0');
                let name = parts.next()?.to_string();
                let is_current = parts.next() == Some("*");
                // "ahead 1, behind 2", or "gone".
                let track = parts.next().unwrap_or("");
                let part = |label| track.split(", ").find_map(|p| p.strip_prefix(label)).and_then(|n| n.parse().ok()).unwrap_or(0);
                let (ahead, behind, is_gone) = (part("ahead "), part("behind "), track == "gone");
                let tip = parts.next()?.to_string();
                let upstream = parts.next().filter(|u| !u.is_empty()).map(Into::into);
                Some(Branch { name, is_current, ahead, behind, is_gone, tip, upstream })
            })
            .collect();

        // An annotated tag's commit is what it points at.
        let mut tags: Vec<(String, String)> = tags
            .stdout_text()
            .lines()
            .filter_map(|line| {
                let mut parts = line.split('\0');
                let (name, object, peeled) = (parts.next()?, parts.next()?, parts.next().unwrap_or(""));
                Some((name.to_string(), if peeled.is_empty() { object } else { peeled }.to_string()))
            })
            .collect();
        tags.sort_by(|a, b| crate::sidebar::natural_cmp(&b.0, &a.0));

        // HEAD, then for Local Branches every local branch and its upstream,
        // or for All Branches every branch and tag (HistorySource.revisions),
        // in topological order.
        let upstream_tips: HashMap<String, String> = branches
            .iter()
            .filter_map(|b| Some((b.name.clone(), remote_tips.get(b.upstream.as_ref()?)?.clone())))
            .collect();
        let head = status.current_tip.clone();
        let mut revisions: Vec<String> = Vec::new();
        let mut add = |sha: &str| {
            if !revisions.iter().any(|r| r == sha) {
                revisions.push(sha.to_string());
            }
        };
        if let Some(head) = &head {
            add(head);
        }
        for branch in branches.iter().filter(|_| scope != HistoryScope::CurrentBranch) {
            add(&branch.tip);
            if let Some(tip) = branch.upstream.as_ref().and_then(|u| remote_tips.get(u)) {
                add(tip);
            }
        }
        if scope == HistoryScope::AllBranches {
            let mut tips: Vec<_> = remote_tips.iter().collect();
            tips.sort();
            tips.into_iter().map(|(_, sha)| sha).chain(tags.iter().map(|(_, sha)| sha)).for_each(|sha| add(sha));
        }
        let mut args: Vec<&str> = vec!["--topo-order"];
        args.extend(revisions.iter().map(String::as_str));
        // The default branch: origin's HEAD, else init.defaultBranch, else
        // main (findDefaultBranch); a local branch of that name, else the
        // remote one.
        let remote_head = remote_head.and_then(|r| r.strip_prefix("origin/").map(Into::into));
        let default_name = remote_head
            .clone()
            .or(default_setting)
            .unwrap_or_else(|| "main".into());
        let local_default = branches.iter().find(|b| b.name == default_name);
        let default_tip = match local_default {
            Some(b) => Some(b.tip.clone()),
            None => remote_head.as_ref().and_then(|h| remote_tips.get(&format!("refs/remotes/origin/{h}")).cloned()),
        };
        let default_branch = local_default.map(|b| b.name.clone());
        let default_ref = local_default
            .map(Branch::reference)
            .or_else(|| remote_head.as_ref().map(|h| format!("refs/remotes/origin/{h}")).filter(|r| remote_tips.contains_key(r)));
        let mut remote_branches: Vec<(String, String)> = remote_tips
            .iter()
            .filter(|(full, _)| !full.ends_with("/HEAD") && branches.iter().all(|b| b.upstream.as_ref() != Some(full)))
            .map(|(full, sha)| (full.trim_start_matches("refs/remotes/").to_string(), sha.clone()))
            .collect();
        remote_branches.sort();

        let current = status.current_branch.clone();
        let current_upstream = branches.iter().find(|b| b.is_current).and_then(|b| b.upstream.clone());
        let base = default_tip.clone().map(|tip| match local_default {
            Some(b) => Base { name: b.name.clone(), is_remote: false, tip },
            None => Base { name: format!("origin/{default_name}"), is_remote: true, tip },
        });
        // A shown branch that's gone gives way to the current one.
        let shown = request.branch.clone().filter(|r| match r.strip_prefix("refs/remotes/") {
            Some(name) => remote_branches.iter().any(|(n, _)| n == name),
            None => branches.iter().any(|b| b.reference() == *r),
        });
        let refs_of = RefTips { branches: &branches, remote_branches: &remote_branches, upstream_tips: &upstream_tips, has_remotes: !remotes.is_empty() };
        let line_request = (request.style == HistoryStyle::Simple).then(|| refs_of.line_request(shown, &status, base.clone(), limit));
        let (commits, line_counts, local, merge_base, line) = std::thread::scope(|scope| {
            let line = line_request.map(|request| scope.spawn(|| Line::load(runtime, path, request)));
            let commits = scope.spawn(|| if revisions.is_empty() { Ok(Vec::new()) } else { get_commits(runtime, path, None, Some(limit), None, &args) });
            let line_counts = scope.spawn(|| espalier_git::get_line_counts(runtime, path, &status.files, status.current_tip.is_some(), options));
            let local = scope.spawn(|| match (&current, &current_upstream, &head) {
                (_, _, None) => Ok(Vec::new()),
                (Some(branch), Some(upstream), _) => {
                    get_commits(runtime, path, Some(&format!("{upstream}..refs/heads/{branch}")), Some(LOCAL_COMMIT_LIMIT), None, &[])
                }
                _ => get_commits(runtime, path, Some("HEAD"), Some(LOCAL_COMMIT_LIMIT), None, &["--not", "--remotes"]),
            });
            let merge_base = match (&head, &default_tip) {
                (Some(head), Some(tip)) if !revisions.contains(tip) => git_line(runtime, path, &["merge-base", head, tip]),
                _ => None,
            };
            (join(commits), join(line_counts), join(local), merge_base, line.map(join))
        });
        let commits = commits?;
        let line = line.transpose()?.map(std::sync::Arc::new);
        let line_counts = line_counts.unwrap_or_default();
        let local_commits = local?.into_iter().map(|c| c.sha).collect();

        // The trunk: the default branch's commit when the history shows it,
        // else its merge base with HEAD, else HEAD (resolveTrunkTip).
        let trunk_tip = match (&head, &default_tip) {
            (None, tip) => tip.clone().filter(|t| revisions.contains(t)),
            (Some(_), Some(tip)) if revisions.contains(tip) => Some(tip.clone()),
            (Some(head), _) => merge_base.or(Some(head.clone())),
        };
        let graph = GraphLayout::new(
            &commits.iter().map(|c| GraphCommit { sha: c.sha.clone(), parent_shas: c.parent_shas.clone() }).collect::<Vec<_>>(),
            &GraphOptions {
                trunk_tip,
                includes_uncommitted_work: true,
                head_sha: head.clone(),
                is_complete: commits.len() < limit,
                ..Default::default()
            },
        );

        let names: Vec<String> = branches.iter().map(|b| b.name.clone()).collect();
        let branch_colors = BranchColors::new(theme, &names, current.as_deref(), default_branch.as_deref());
        let tracks = track_palette(&graph, &commits, &branches, head.as_deref(), current.as_deref(), &branch_colors);

        let refs = row_refs(&branches, &remote_tips, &remotes, current.as_deref(), &branch_colors);

        // "Name <email> 1700000000 +0000"
        let ident = ident.ok().map(|o| o.stdout_text());
        let author = ident.as_deref().and_then(|line| {
            let (name, rest) = line.split_once(" <")?;
            let (email, _) = rest.split_once('>')?;
            Some((name.trim().to_string(), email.to_string()))
        });


        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let in_progress = espalier_git::in_progress(&git_dir);
        let unmergeable = if status.files.iter().any(espalier_git::is_conflicted) {
            espalier_git::unmergeable_files(runtime, path, &ExecOptions::default())?
        } else {
            Default::default()
        };
        let conflict_markers = status
            .files
            .iter()
            .filter(|f| espalier_git::is_conflicted(f))
            .map(|f| {
                let text = std::fs::read(path.join(&f.path)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
                (f.path.clone(), espalier_git::conflict_marker_count(&text))
            })
            .collect();
        Ok(Self {
            name,
            status,
            is_complete: commits.len() < limit,
            line,
            base,
            commits,
            branches,
            remote_branches,
            default_ref,
            recent,
            revisions,
            tags,
            upstream_tips,
            worktrees,
            stashes,
            graph,
            branch_colors,
            tracks,
            refs,
            local_commits,
            line_counts,
            author,
            remotes,
            pull_rebases,
            push_remotes,
            in_progress,
            git_dir,
            conflict_markers,
            unmergeable,
        })
    }

    /// What to read for the simple list of the current branch, or of the
    /// other one `branch` names.
    pub fn line_request(&self, branch: Option<String>, limit: usize) -> LineRequest {
        let tips = RefTips {
            branches: &self.branches,
            remote_branches: &self.remote_branches,
            upstream_tips: &self.upstream_tips,
            has_remotes: !self.remotes.is_empty(),
        };
        tips.line_request(branch, &self.status, self.base.clone(), limit)
    }

    /// The graph of a comparison's commits, and its tracks' colors.
    pub fn comparison_graph(&self, commits: &[Commit]) -> (GraphLayout, TrackPalette) {
        let graph = GraphLayout::new(
            &commits.iter().map(|c| GraphCommit { sha: c.sha.clone(), parent_shas: c.parent_shas.clone() }).collect::<Vec<_>>(),
            &GraphOptions { trunk_tip: commits.first().map(|c| c.sha.clone()), is_complete: true, ..Default::default() },
        );
        let (head, current) = (self.status.current_tip.as_deref(), self.status.current_branch.as_deref());
        let tracks = track_palette(&graph, commits, &self.branches, head, current, &self.branch_colors);
        (graph, tracks)
    }

    /// What checking out a branch by its full ref means: a local one, or a
    /// new local one that tracks the remote's.
    pub fn checkout_target(&self, reference: &str) -> Option<CheckoutTarget> {
        let (name, _) = self.branch_at(reference)?;
        Some(if reference.starts_with("refs/remotes/") {
            CheckoutTarget::Remote { remote_name: name.to_string(), name: espalier_git::split_upstream(name, &self.remotes).1 }
        } else {
            CheckoutTarget::Local(name.to_string())
        })
    }

    /// A branch's name and commit, by its full ref.
    pub fn branch_at(&self, reference: &str) -> Option<(&str, &str)> {
        match reference.strip_prefix("refs/remotes/") {
            Some(name) => self.remote_branches.iter().find(|(n, _)| n == name).map(|(n, sha)| (n.as_str(), sha.as_str())),
            None => self.branches.iter().find(|b| b.reference() == reference).map(|b| (b.name.as_str(), b.tip.as_str())),
        }
    }

    /// A local branch's color.
    pub fn branch_color(&self, name: &str) -> Option<espalier_theme::Dynamic> {
        self.branch_colors.color_for_branch(name)
    }

    /// A remote branch's color.
    pub fn remote_branch_color(&self, name: &str) -> espalier_theme::Dynamic {
        self.branch_colors.color_for_remote_branch(name, &self.remotes)
    }
}

struct RefTips<'a> {
    branches: &'a [Branch],
    remote_branches: &'a [(String, String)],
    upstream_tips: &'a HashMap<String, String>,
    has_remotes: bool,
}

impl RefTips<'_> {
    fn line_request(&self, branch: Option<String>, status: &StatusResult, base: Option<Base>, limit: usize) -> LineRequest {
        let remote = branch.as_deref().and_then(|r| r.strip_prefix("refs/remotes/"));
        let local = match &branch {
            Some(reference) => reference.strip_prefix("refs/heads/"),
            None => status.current_branch.as_deref(),
        };
        let head = match (&branch, remote) {
            (None, _) => status.current_tip.clone(),
            (Some(_), Some(name)) => self.remote_branches.iter().find(|(n, _)| n == name).map(|(_, tip)| tip.clone()),
            (Some(_), None) => self.branches.iter().find(|b| Some(b.name.as_str()) == local).map(|b| b.tip.clone()),
        };
        let name = remote.or(local);
        let unpushed = match local.filter(|_| self.has_remotes) {
            None => Unpushed::Never,
            Some(name) => self.upstream_tips.get(name).map_or(Unpushed::Remotes, |tip| Unpushed::Upstream(tip.clone())),
        };
        // On the default branch itself, or a detached HEAD, there's none.
        let base = base.filter(|b| name.is_some_and(|n| n != b.name));
        LineRequest { branch, head, base, unpushed, limit }
    }
}

/// The branch pills of each commit: the current branch first, then the
/// other local branches by name, each naming its remote when its upstream is
/// on the same commit; then the remote branches no pill took.
fn row_refs(
    branches: &[Branch],
    remote_tips: &HashMap<String, String>,
    remotes: &[String],
    current: Option<&str>,
    colors: &BranchColors,
) -> HashMap<String, Vec<RowRef>> {
    let mut by_sha: HashMap<String, Vec<RowRef>> = HashMap::new();
    let mut consumed: std::collections::HashSet<&str> = Default::default();
    let mut sorted: Vec<&Branch> = branches.iter().collect();
    sorted.sort_by_key(|b| (Some(b.name.as_str()) != current, b.name.clone()));
    for branch in sorted {
        let upstream = branch.upstream.as_deref().filter(|u| remote_tips.get(*u) == Some(&branch.tip));
        let remote = upstream.map(|u| {
            consumed.insert(u);
            let short = u.trim_start_matches("refs/remotes/");
            remotes
                .iter()
                .find(|r| short.starts_with(&format!("{r}/")))
                .cloned()
                .unwrap_or_else(|| short.split('/').next().unwrap_or(short).to_string())
        });
        let is_current = Some(branch.name.as_str()) == current;
        by_sha.entry(branch.tip.clone()).or_default().push(RowRef {
            name: branch.name.clone(),
            kind: if is_current { RefKind::Current } else { RefKind::Local },
            remote,
            color: colors.color_for_branch(&branch.name).unwrap_or(colors.trunk()),
        });
    }
    let mut remote_refs: Vec<(&String, &String)> = remote_tips.iter().collect();
    remote_refs.sort();
    for (full, sha) in remote_refs {
        let name = full.trim_start_matches("refs/remotes/");
        // A remote's HEAD names its default branch; it isn't a branch.
        if consumed.contains(full.as_str()) || name.ends_with("/HEAD") {
            continue;
        }
        by_sha.entry(sha.clone()).or_default().push(RowRef {
            name: name.to_string(),
            kind: RefKind::Remote,
            remote: None,
            color: colors.color_for_remote_branch(name, remotes),
        });
    }
    by_sha
}

/// The colors of the graph's tracks (GraphPresentation.palette): the current
/// branch's track in the accent, and each track a local branch starts in
/// that branch's color.
fn track_palette(
    graph: &GraphLayout,
    commits: &[Commit],
    branches: &[Branch],
    head: Option<&str>,
    current: Option<&str>,
    colors: &BranchColors,
) -> TrackPalette {
    let row_of = |sha: &str| commits.iter().position(|c| c.sha == sha).map(|i| graph.row_for_commit(i));
    // A detached HEAD has no current branch's track.
    let current_track = current.and(head).and_then(row_of).map(|r| graph.rows[r].track);
    let mut track_branches: HashMap<usize, String> = HashMap::new();
    let mut sorted: Vec<&Branch> = branches.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    for branch in sorted {
        if Some(branch.name.as_str()) == current {
            continue;
        }
        let Some(row) = row_of(&branch.tip) else { continue };
        let track = graph.rows[row].track;
        if graph.rows[row].is_uncommitted_work || Some(track) == current_track || track_branches.contains_key(&track) {
            continue;
        }
        // A branch whose commit continues a line doesn't start it.
        if is_first_node_of_track(row, graph) {
            track_branches.insert(track, branch.name.clone());
        }
    }
    TrackPalette::new(colors, current_track, &track_branches)
}

/// The commits of the refs under `prefix`, by full name.
fn ref_tips(runtime: &GitRuntime, path: &Path, prefix: &str) -> Result<HashMap<String, String>, GitError> {
    let output = runtime.git(&["for-each-ref", "--format=%(refname)%00%(objectname)", prefix], path, "getRefTips", &ExecOptions::default())?;
    Ok(output
        .stdout_text()
        .lines()
        .filter_map(|line| line.split_once('\0').map(|(r, o)| (r.to_string(), o.to_string())))
        .collect())
}

/// A thread's result; its panic, if it had one, goes on here.
fn join<T>(handle: std::thread::ScopedJoinHandle<'_, T>) -> T {
    handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// The first line git prints, when it succeeds and prints one.
fn git_line(runtime: &GitRuntime, path: &Path, args: &[&str]) -> Option<String> {
    let output = runtime
        .git(args, path, "readValue", &ExecOptions { success_exit_codes: vec![0, 1, 128], ..Default::default() })
        .ok()?;
    if output.exit_code != 0 {
        return None;
    }
    output.stdout_text().lines().next().map(str::trim).filter(|l| !l.is_empty()).map(Into::into)
}
