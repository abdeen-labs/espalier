// The sidebar's branches in their groups (BranchesSectionContent): the
// default branch, then the ones checked out lately, with no label; then the
// other local branches in folders by their slashes, and the remotes'
// branches that no local branch tracks.

use std::collections::BTreeMap;

use crate::repo::{Branch, RepoSnapshot};
use crate::sidebar::natural_cmp;

/// How many recent branches lead the list.
const RECENT_LIMIT: usize = 5;

/// How a branch compares with its upstream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tracking {
    /// A remote's branch: nothing to compare.
    None,
    AheadBehind(u32, u32),
    NotPublished,
    UpstreamGone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The full ref, such as `refs/heads/main`.
    pub reference: String,
    pub name: String,
    /// What the row says: the name without its folders.
    pub title: String,
    pub is_current: bool,
    pub is_remote: bool,
    pub tracking: Tracking,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    /// A folder: its path within its group, its name, and what's in it.
    Folder { id: String, name: String, children: Vec<Node> },
    Branch(Row),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Content {
    pub leading: Vec<Row>,
    pub other: Vec<Node>,
    /// Each remote with its branches.
    pub remotes: Vec<(String, Vec<Node>)>,
}

pub fn count(nodes: &[Node]) -> usize {
    nodes.iter().map(|n| if let Node::Folder { children, .. } = n { count(children) } else { 1 }).sum()
}

impl Content {
    pub fn remote_count(&self) -> usize {
        self.remotes.iter().map(|(_, nodes)| count(nodes)).sum()
    }

    pub fn branch_count(&self) -> usize {
        self.leading.len() + count(&self.other) + self.remote_count()
    }

    pub fn of(s: &RepoSnapshot, filter: &str) -> Self {
        Self::new(&s.branches, &s.remote_branches, &s.recent, s.default_ref.as_deref(), &s.remotes, filter)
    }

    fn new(
        branches: &[Branch],
        remote_branches: &[(String, String)],
        recent: &[String],
        default_ref: Option<&str>,
        remotes: &[String],
        filter: &str,
    ) -> Self {
        let local = |b: &Branch| Row {
            reference: b.reference(),
            name: b.name.clone(),
            title: b.name.clone(),
            is_current: b.is_current,
            is_remote: false,
            tracking: match (&b.upstream, b.is_gone) {
                (None, _) => Tracking::NotPublished,
                (_, true) => Tracking::UpstreamGone,
                _ => Tracking::AheadBehind(b.ahead, b.behind),
            },
        };
        let remote = |name: &str| Row {
            reference: format!("refs/remotes/{name}"),
            name: name.to_string(),
            title: name.to_string(),
            is_current: false,
            is_remote: true,
            tracking: Tracking::None,
        };
        // Grouped first and filtered after, so a branch the filter leaves
        // out of its group shows in no other.
        let mut leading: Vec<Row> = Vec::new();
        if let Some(reference) = default_ref {
            leading.extend(branches.iter().find(|b| b.reference() == reference).map(local).or_else(|| {
                let name = reference.strip_prefix("refs/remotes/")?;
                remote_branches.iter().find(|(n, _)| n == name).map(|(n, _)| remote(n))
            }));
        }
        let mut recents: Vec<Row> = recent
            .iter()
            .filter_map(|name| branches.iter().find(|b| &b.name == name))
            .map(local)
            .filter(|r| leading.iter().all(|l| l.reference != r.reference))
            .take(RECENT_LIMIT)
            .collect();
        // The current branch is always one of these.
        if let Some(current) = branches.iter().find(|b| b.is_current).map(local) {
            if leading.iter().chain(&recents).all(|r| r.reference != current.reference) {
                recents.insert(0, current);
            }
        }
        leading.extend(recents);

        let filter = filter.to_lowercase();
        let matches = |name: &str| filter.is_empty() || name.to_lowercase().contains(&filter);
        let is_leading = |reference: &str| leading.iter().any(|r| r.reference == reference);
        let others = branches.iter().map(local).filter(|r| matches(&r.name) && !is_leading(&r.reference)).map(|r| (r.name.clone(), r)).collect();
        let mut by_remote: BTreeMap<String, Vec<(String, Row)>> = BTreeMap::new();
        for (name, _) in remote_branches {
            let row = remote(name);
            if matches(name) && !is_leading(&row.reference) {
                let (remote, path) = espalier_git::split_upstream(name, remotes);
                by_remote.entry(remote).or_default().push((path, row));
            }
        }
        let mut remotes: Vec<_> = by_remote.into_iter().map(|(name, rows)| (name.clone(), tree(rows, &format!("remote/{name}")))).collect();
        remotes.sort_by(|a, b| natural_cmp(&a.0, &b.0));
        Self { other: tree(others, "other"), remotes, leading: leading.into_iter().filter(|r| matches(&r.name)).collect() }
    }
}

#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    rows: Vec<Row>,
}

/// Puts rows in folders by their paths' slashes: folders first, then
/// branches, each in the order names sort.
fn tree(rows: Vec<(String, Row)>, scope: &str) -> Vec<Node> {
    let mut root = Folder::default();
    for (path, mut row) in rows {
        let mut folder = &mut root;
        let mut rest = path.as_str();
        while let Some((name, after)) = rest.split_once('/').filter(|(a, b)| !a.is_empty() && !b.is_empty()) {
            folder = folder.folders.entry(name.to_string()).or_default();
            rest = after;
        }
        row.title = rest.to_string();
        folder.rows.push(row);
    }
    nodes(root, scope)
}

fn nodes(folder: Folder, path: &str) -> Vec<Node> {
    let mut folders: Vec<_> = folder.folders.into_iter().collect();
    folders.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    let mut rows = folder.rows;
    rows.sort_by(|a, b| natural_cmp(&a.title, &b.title));
    folders
        .into_iter()
        .map(|(name, child)| {
            let id = format!("{path}/{name}");
            Node::Folder { children: nodes(child, &id), id, name }
        })
        .chain(rows.into_iter().map(Node::Branch))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str) -> Branch {
        Branch { name: name.into(), is_current: false, ahead: 0, behind: 0, is_gone: false, tip: String::new(), upstream: None }
    }

    fn show(nodes: &[Node]) -> String {
        let each = |n: &Node| match n {
            Node::Folder { name, children, .. } => format!("{name}[{}]", show(children)),
            Node::Branch(row) => row.title.clone(),
        };
        nodes.iter().map(each).collect::<Vec<_>>().join(" ")
    }

    fn leading(content: &Content) -> Vec<&str> {
        content.leading.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn groups_each_branch_once() {
        let mut branches: Vec<Branch> = ["main", "fix/b10", "fix/b2", "fix/deep/x", "lone", "a", "b", "c", "d", "e"].map(branch).into();
        branches[4].is_current = true;
        let remote = [("origin/new/y", ""), ("team/a/z", "")].map(|(a, b)| (a.to_string(), b.to_string()));
        let recent = ["main", "a", "deleted", "b", "c", "d", "e", "fix/b2"].map(String::from);
        let remotes = ["origin".to_string(), "team/a".to_string()];
        let content = Content::new(&branches, &remote, &recent, Some("refs/heads/main"), &remotes, "");
        // Five recents, and the current branch however long ago it was left.
        assert_eq!(leading(&content), ["main", "lone", "a", "b", "c", "d", "e"]);
        assert_eq!(show(&content.other), "fix[deep[x] b2 b10]");
        // A remote's name can hold a slash.
        assert_eq!(content.remotes.iter().map(|(n, b)| (n.as_str(), show(b))).collect::<Vec<_>>(), [("origin", "new[y]".into()), ("team/a", "z".into())]);
        assert_eq!(content.branch_count(), 12);
    }

    #[test]
    fn filtering_moves_nothing_between_groups() {
        let branches = ["main", "fix/main-menu", "other"].map(branch);
        let content = Content::new(&branches, &[], &["other".into()], Some("refs/heads/main"), &[], "MENU");
        assert!(content.leading.is_empty());
        assert_eq!(show(&content.other), "fix[main-menu]");
    }
}
