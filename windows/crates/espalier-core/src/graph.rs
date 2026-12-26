// The lane layout for the History graph, ported from EspalierCore's
// CommitGraphLayout.swift. Its rules:
//
// 1. The trunk (the first-parent chain from `GraphOptions::trunk_tip`) is
//    always lane 0 and track 0, drawn straight. Lane 0 is reserved for it
//    even above the trunk's tip, so the trunk never moves sideways.
// 2. Every other line of development takes the lowest free lane to the
//    trunk's right when it starts, keeps it while it's active, and gives it
//    back when it ends.
// 3. A node sits in a lane that waits for it (the leftmost if several do)
//    or, when no line reaches it, in the lowest free lane.
// 4. A first-parent edge stays in its child's lane down to the parent's row
//    and bends into the parent there (a fork).
// 5. A merge edge bends toward its lane in one step, at the merge's row: it
//    joins the line already waiting for that parent (the trunk's lane when
//    the parent is the trunk's next commit), or takes a new lane.
// 6. Tracks identify lines of development, so colors stay with a branch
//    while lanes are reused: the trunk is 0, every new line gets the next
//    number, and a node continues the track of the line it sits on.
// 7. Uncommitted work is an optional first row whose only parent is HEAD.
// 8. An edge whose parent is more than `long_edge_threshold` rows below is
//    drawn as two stubs that take no lane (the trunk's own edges never are).
// 9. Both stubs of an edge carry one track, so a branch keeps its color
//    across a stub.
// 10. Bad input never crashes and never drops an edge: a parent shown above
//    its child gets an `Unrouted` edge; a SHA shown twice is a separate node.
//
// The Mac lays out page by page as history loads; this lays out a loaded
// history at once, which the Mac's builder guarantees gives the same rows.

use std::collections::HashMap;

/// A commit as the graph sees it, in display order (children before their
/// parents, as `git log --topo-order` lists them).
#[derive(Clone, Debug)]
pub struct GraphCommit {
    pub sha: String,
    pub parent_shas: Vec<String>,
}

/// What the layout needs beyond the commits.
#[derive(Clone, Debug)]
pub struct GraphOptions {
    /// The trunk's tip, whose first-parent chain runs straight down lane 0.
    pub trunk_tip: Option<String>,
    /// Whether the first row is a node for uncommitted work.
    pub includes_uncommitted_work: bool,
    /// The commit uncommitted work builds on (HEAD).
    pub head_sha: Option<String>,
    /// An edge longer than this many rows is drawn as two stubs.
    pub long_edge_threshold: usize,
    /// Whether every commit of the history is given: a parent that isn't is
    /// then far (a stub), else its line runs to the end.
    pub is_complete: bool,
}

impl Default for GraphOptions {
    fn default() -> Self {
        Self {
            trunk_tip: None,
            includes_uncommitted_work: false,
            head_sha: None,
            long_edge_threshold: 30,
            is_complete: true,
        }
    }
}

/// What a segment of a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeKind {
    /// A line passing straight through the row in `lane`.
    Passing,
    /// A line from `lane` at the top of the row ending at the node, bending
    /// into it when `lane` isn't the node's.
    Incoming,
    /// A line from the node to `lane` at the bottom of the row.
    Outgoing,
    /// An edge to a parent shown above this row; `parent_row` names it.
    Unrouted,
    /// The parent's end of a long edge, from the child at `child_row`.
    IncomingStub,
    /// The child's end of a long edge, toward `parent_row`.
    OutgoingStub,
}

/// One segment in a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphEdge {
    pub kind: EdgeKind,
    /// The lane at the row's edge where the segment starts or ends; the
    /// node's lane for `Unrouted` and stubs.
    pub lane: usize,
    /// The line of development (0 is the trunk).
    pub track: usize,
    /// Which of the child's parents the edge leads to (0 is the first).
    pub parent_index: usize,
    pub parent_row: Option<usize>,
    pub child_row: Option<usize>,
}

impl GraphEdge {
    fn new(kind: EdgeKind, lane: usize, track: usize) -> Self {
        Self { kind, lane, track, parent_index: 0, parent_row: None, child_row: None }
    }
}

/// One row: a node and the segments drawn in its band.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow {
    pub lane: usize,
    pub track: usize,
    pub is_uncommitted_work: bool,
    pub edges: Vec<GraphEdge>,
}

/// The laid-out graph.
#[derive(Clone, Debug, Default)]
pub struct GraphLayout {
    pub rows: Vec<GraphRow>,
    /// The most lanes any row uses: the graph's width.
    pub lane_count: usize,
    pub has_uncommitted_work_row: bool,
}

impl GraphLayout {
    /// The row of the commit at `index` in the commits laid out.
    pub fn row_for_commit(&self, index: usize) -> usize {
        index + usize::from(self.has_uncommitted_work_row)
    }

    /// Lays out `commits` in display order.
    pub fn new(commits: &[GraphCommit], options: &GraphOptions) -> Self {
        let mut nodes = Nodes::default();
        let mut lanes = LaneState::new(if options.trunk_tip.is_some() { 1 } else { 0 });
        if let Some(tip) = &options.trunk_tip {
            let tip = nodes.node(tip);
            lanes.targets = vec![Some(tip)];
            lanes.tracks = vec![0];
            lanes.visible = vec![false];
            lanes.trunk_next = Some(tip);
            lanes.lane_count = 1;
        }

        // Every row's node and parents, in order.
        let mut queue: Vec<(usize, Vec<usize>)> = Vec::new();
        if options.includes_uncommitted_work {
            let work = nodes.fresh();
            let mut parents = Vec::new();
            if let Some(head) = &options.head_sha {
                parents.push(nodes.node(head));
                if options.trunk_tip.as_ref() == Some(head) {
                    // Uncommitted work on the trunk's tip tops the trunk.
                    lanes.targets[0] = Some(work);
                    lanes.trunk_next = Some(work);
                }
            }
            queue.push((work, parents));
        }
        for commit in commits {
            let mut node = nodes.node(&commit.sha);
            if queue.iter().any(|(n, _)| *n == node) {
                // The same SHA shown twice: the second one is a node of its own.
                node = nodes.fresh();
            }
            let parents = commit.parent_shas.iter().map(|p| nodes.node(p)).collect();
            queue.push((node, parents));
        }
        let mut node_rows = vec![None; nodes.count];
        for (row, (node, _)) in queue.iter().enumerate() {
            node_rows[*node] = Some(row);
        }

        let lookahead = Lookahead {
            node_rows: &node_rows,
            received: queue.len(),
            threshold: options.long_edge_threshold,
            is_complete: options.is_complete,
        };
        let mut layout = GraphLayout { has_uncommitted_work_row: options.includes_uncommitted_work, ..Default::default() };
        for (row, (node, parents)) in queue.iter().enumerate() {
            let is_work = options.includes_uncommitted_work && row == 0;
            let placed = lanes.place(row, *node, parents, is_work, &lookahead);
            layout.rows.push(placed);
        }
        layout.lane_count = lanes.lane_count;
        layout
    }
}

#[derive(Default)]
struct Nodes {
    ids: HashMap<String, usize>,
    count: usize,
}

impl Nodes {
    fn node(&mut self, sha: &str) -> usize {
        if let Some(id) = self.ids.get(sha) {
            return *id;
        }
        let id = self.fresh();
        self.ids.insert(sha.to_string(), id);
        id
    }

    fn fresh(&mut self) -> usize {
        self.count += 1;
        self.count - 1
    }
}

struct Lookahead<'a> {
    node_rows: &'a [Option<usize>],
    received: usize,
    threshold: usize,
    is_complete: bool,
}

impl Lookahead<'_> {
    /// Whether the edge from `row` to a parent at `parent_row` is long. A
    /// parent that isn't shown is far once the history is complete, or once
    /// the rows below have all arrived without it.
    fn is_far(&self, row: usize, parent_row: Option<usize>) -> bool {
        match parent_row {
            Some(p) => p - row > self.threshold,
            None => self.is_complete || row + self.threshold < self.received,
        }
    }
}

#[derive(Clone, Copy)]
struct PendingStub {
    child_row: usize,
    track: usize,
    parent_index: usize,
}

struct LaneState {
    /// 1 when lane 0 is reserved for the trunk.
    first_branch_lane: usize,
    /// Per lane: the node its line waits for, or None when it's free.
    targets: Vec<Option<usize>>,
    tracks: Vec<usize>,
    /// Lane 0 waits for the trunk's tip before anything is drawn in it.
    visible: Vec<bool>,
    trunk_next: Option<usize>,
    next_track: usize,
    lane_count: usize,
    /// Stubs waiting for their parents, by parent node, in order.
    stubs_by_parent: HashMap<usize, Vec<PendingStub>>,
}

impl LaneState {
    fn new(first_branch_lane: usize) -> Self {
        Self {
            first_branch_lane,
            targets: Vec::new(),
            tracks: Vec::new(),
            visible: Vec::new(),
            trunk_next: None,
            next_track: 1,
            lane_count: 0,
            stubs_by_parent: HashMap::new(),
        }
    }

    fn place(&mut self, row: usize, node: usize, parents: &[usize], is_work: bool, lookahead: &Lookahead) -> GraphRow {
        let is_trunk = self.trunk_next == Some(node);

        // Lines waiting for this node end here; every other line passes.
        let incoming: Vec<usize> = (0..self.targets.len()).filter(|&l| self.targets[l] == Some(node)).collect();
        let stubs = self.stubs_by_parent.remove(&node);

        let (lane, track) = if is_trunk {
            (0, 0)
        } else if let Some(&first) = incoming.first() {
            (first, self.tracks[first])
        } else {
            // A branch tip starts a line; a commit only stubs reach continues one.
            let track = match stubs.as_deref().and_then(continued_track) {
                Some(t) => t,
                None => self.new_track(),
            };
            (self.free_lane(None), track)
        };

        let mut edges = Vec::new();
        for &from in &incoming {
            if self.visible[from] {
                edges.push(GraphEdge::new(EdgeKind::Incoming, from, self.tracks[from]));
            }
            self.targets[from] = None;
            self.visible[from] = false;
        }
        for stub in stubs.iter().flatten() {
            edges.push(GraphEdge {
                parent_index: stub.parent_index,
                child_row: Some(stub.child_row),
                ..GraphEdge::new(EdgeKind::IncomingStub, lane, stub.track)
            });
        }
        for passing in 0..self.targets.len() {
            if self.targets[passing].is_some() && self.visible[passing] {
                edges.push(GraphEdge::new(EdgeKind::Passing, passing, self.tracks[passing]));
            }
        }

        if is_trunk {
            self.trunk_next = None;
        }
        for (index, &parent) in parents.iter().enumerate() {
            let parent_row = lookahead.node_rows[parent];
            if let Some(p) = parent_row.filter(|&p| p <= row) {
                // Shown above (or the commit itself): no line can reach it.
                edges.push(GraphEdge { parent_index: index, parent_row: Some(p), ..GraphEdge::new(EdgeKind::Unrouted, lane, track) });
                continue;
            }
            let is_far = lookahead.is_far(row, parent_row);
            if index == 0 {
                if is_trunk {
                    // The trunk's line is never cut.
                    self.trunk_next = Some(parent);
                    self.occupy(lane, parent, track);
                    edges.push(GraphEdge::new(EdgeKind::Outgoing, lane, track));
                } else if is_far {
                    self.stub(row, lane, parent, parent_row, 0, track, &mut edges);
                } else {
                    // The first parent continues this node's line in its lane.
                    self.occupy(lane, parent, track);
                    edges.push(GraphEdge::new(EdgeKind::Outgoing, lane, track));
                }
            } else if self.trunk_next == Some(parent) {
                // A merge of the trunk's next commit joins the trunk.
                self.visible[0] = true;
                edges.push(GraphEdge { parent_index: index, ..GraphEdge::new(EdgeKind::Outgoing, 0, 0) });
            } else if let Some(joined) = self.targets.iter().position(|t| *t == Some(parent)) {
                // A merge joins the line already waiting for its parent.
                edges.push(GraphEdge { parent_index: index, ..GraphEdge::new(EdgeKind::Outgoing, joined, self.tracks[joined]) });
            } else if is_far {
                let t = match self.waiting_stub_track(parent) {
                    Some(t) => t,
                    None => self.new_track(),
                };
                self.stub(row, lane, parent, parent_row, index, t, &mut edges);
            } else {
                let free = self.free_lane(Some(lane));
                let merged = match self.waiting_stub_track(parent) {
                    Some(t) => t,
                    None => self.new_track(),
                };
                self.occupy(free, parent, merged);
                edges.push(GraphEdge { parent_index: index, ..GraphEdge::new(EdgeKind::Outgoing, free, merged) });
            }
        }

        self.lane_count = self.lane_count.max(lane + 1);
        GraphRow { lane, track, is_uncommitted_work: is_work, edges }
    }

    /// Draws the edge to a far parent as a stub at each end.
    #[allow(clippy::too_many_arguments)]
    fn stub(&mut self, row: usize, lane: usize, parent: usize, parent_row: Option<usize>, parent_index: usize, track: usize, edges: &mut Vec<GraphEdge>) {
        edges.push(GraphEdge { parent_index, parent_row, ..GraphEdge::new(EdgeKind::OutgoingStub, lane, track) });
        self.stubs_by_parent.entry(parent).or_default().push(PendingStub { child_row: row, track, parent_index });
    }

    fn waiting_stub_track(&self, parent: usize) -> Option<usize> {
        self.stubs_by_parent.get(&parent).and_then(|s| continued_track(s))
    }

    fn new_track(&mut self) -> usize {
        self.next_track += 1;
        self.next_track - 1
    }

    /// The lowest free lane right of the trunk, other than `excluded`.
    fn free_lane(&mut self, excluded: Option<usize>) -> usize {
        let mut lane = self.first_branch_lane;
        while lane < self.targets.len() {
            if self.targets[lane].is_none() && Some(lane) != excluded {
                return lane;
            }
            lane += 1;
        }
        self.targets.push(None);
        self.tracks.push(0);
        self.visible.push(false);
        lane
    }

    fn occupy(&mut self, lane: usize, target: usize, track: usize) {
        self.targets[lane] = Some(target);
        self.tracks[lane] = track;
        self.visible[lane] = true;
        self.lane_count = self.lane_count.max(lane + 1);
    }
}

/// The track a commit continues when stubs reach it: its first first-parent
/// stub's, else its first stub's.
fn continued_track(stubs: &[PendingStub]) -> Option<usize> {
    stubs.iter().find(|s| s.parent_index == 0).or(stubs.first()).map(|s| s.track)
}

/// Whether no commit above row `index` is on its track: a branch whose
/// commit continues another branch's line doesn't start it
/// (GraphPresentation.isFirstNodeOfTrack).
pub fn is_first_node_of_track(index: usize, layout: &GraphLayout) -> bool {
    let row = &layout.rows[index];
    for edge in row.edges.iter().filter(|e| e.track == row.track) {
        match edge.kind {
            EdgeKind::Incoming => {
                // Up the lane to the node the line leaves.
                let mut above = index;
                while above > 0 {
                    above -= 1;
                    let candidate = &layout.rows[above];
                    if candidate.edges.iter().any(|e| e.kind == EdgeKind::Outgoing && e.lane == edge.lane) {
                        if candidate.track == row.track {
                            return false;
                        }
                        break;
                    }
                    if !candidate.edges.iter().any(|e| e.kind == EdgeKind::Passing && e.lane == edge.lane) {
                        return false;
                    }
                }
            }
            EdgeKind::IncomingStub => {
                if let Some(child) = edge.child_row {
                    if layout.rows.get(child).is_some_and(|c| c.track == row.track) {
                        return false;
                    }
                }
            }
            _ => {}
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(sha: &str, parents: &[&str]) -> GraphCommit {
        GraphCommit { sha: sha.into(), parent_shas: parents.iter().map(|p| p.to_string()).collect() }
    }

    fn trunk(tip: &str) -> GraphOptions {
        GraphOptions { trunk_tip: Some(tip.into()), ..Default::default() }
    }

    fn kinds(row: &GraphRow) -> Vec<(EdgeKind, usize)> {
        row.edges.iter().map(|e| (e.kind, e.lane)).collect()
    }

    #[test]
    fn a_straight_history_stays_in_lane_zero() {
        let layout = GraphLayout::new(&[c("c", &["b"]), c("b", &["a"]), c("a", &[])], &trunk("c"));
        assert!(layout.rows.iter().all(|r| r.lane == 0 && r.track == 0));
        assert_eq!(kinds(&layout.rows[0]), [(EdgeKind::Outgoing, 0)]);
        assert_eq!(kinds(&layout.rows[1]), [(EdgeKind::Incoming, 0), (EdgeKind::Outgoing, 0)]);
        assert_eq!(layout.lane_count, 1);
    }

    #[test]
    fn a_merged_branch_takes_the_next_lane_and_forks_from_its_base() {
        // m merges f into the trunk; f's base is a.
        let commits = [c("m", &["b", "f"]), c("f", &["a"]), c("b", &["a"]), c("a", &[])];
        let layout = GraphLayout::new(&commits, &trunk("m"));
        let rows = &layout.rows;
        assert_eq!(kinds(&rows[0]), [(EdgeKind::Outgoing, 0), (EdgeKind::Outgoing, 1)]);
        assert_eq!((rows[1].lane, rows[1].track), (1, 1));
        assert_eq!((rows[2].lane, rows[2].track), (0, 0));
        // The branch's line bends into its base at a.
        assert!(rows[3].edges.contains(&GraphEdge::new(EdgeKind::Incoming, 1, 1)));
        assert_eq!(layout.lane_count, 2);
    }

    #[test]
    fn a_branch_tip_starts_a_new_track_and_frees_its_lane() {
        let commits = [c("x", &["a"]), c("b", &["a"]), c("a", &[])];
        let layout = GraphLayout::new(&commits, &trunk("b"));
        assert_eq!((layout.rows[0].lane, layout.rows[0].track), (1, 1));
        assert_eq!((layout.rows[1].lane, layout.rows[1].track), (0, 0));
        // Lane 0 holds nothing visible above the trunk's tip.
        assert_eq!(kinds(&layout.rows[0]), [(EdgeKind::Outgoing, 1)]);
    }

    #[test]
    fn long_edges_become_stubs_except_the_trunks() {
        let mut commits = vec![c("f", &["a"])];
        let chain: Vec<String> = (0..5).map(|i| format!("t{i}")).collect();
        // Trunk t0 -> t1 -> ... -> t4 -> a.
        for (i, sha) in chain.iter().enumerate() {
            let parent = chain.get(i + 1).cloned().unwrap_or_else(|| "a".into());
            commits.push(c(sha, &[&parent]));
        }
        commits.push(c("a", &[]));
        let options = GraphOptions { long_edge_threshold: 3, ..trunk("t0") };
        let layout = GraphLayout::new(&commits, &options);
        assert!(layout.rows[0].edges.iter().any(|e| e.kind == EdgeKind::OutgoingStub && e.parent_row == Some(6)));
        let a = layout.rows.last().unwrap();
        assert!(a.edges.iter().any(|e| e.kind == EdgeKind::IncomingStub && e.child_row == Some(0)));
        // The trunk is never cut.
        assert!(layout.rows[1..6].iter().all(|r| r.lane == 0));
        assert!(a.edges.iter().any(|e| e.kind == EdgeKind::Incoming && e.lane == 0));
    }

    #[test]
    fn uncommitted_work_on_the_trunks_tip_tops_the_trunk() {
        let options = GraphOptions { includes_uncommitted_work: true, head_sha: Some("b".into()), ..trunk("b") };
        let layout = GraphLayout::new(&[c("b", &["a"]), c("a", &[])], &options);
        assert!(layout.rows[0].is_uncommitted_work);
        assert_eq!(layout.rows[0].lane, 0);
        assert_eq!(kinds(&layout.rows[0]), [(EdgeKind::Outgoing, 0)]);
        assert_eq!(layout.row_for_commit(0), 1);
    }

    #[test]
    fn a_parent_shown_above_is_unrouted() {
        let layout = GraphLayout::new(&[c("a", &[]), c("b", &["a"])], &GraphOptions::default());
        assert!(layout.rows[1].edges.iter().any(|e| e.kind == EdgeKind::Unrouted && e.parent_row == Some(0)));
    }

    #[test]
    fn a_branch_behind_another_on_its_line_does_not_start_it() {
        // f2 -> f1 -> a, both on one line; b is the trunk.
        let commits = [c("f2", &["f1"]), c("f1", &["a"]), c("b", &["a"]), c("a", &[])];
        let layout = GraphLayout::new(&commits, &trunk("b"));
        assert!(is_first_node_of_track(0, &layout));
        assert!(!is_first_node_of_track(1, &layout));
    }
}
