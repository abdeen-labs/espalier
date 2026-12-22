// Draws one row of the History graph (History/Graph/GraphRenderer.swift and
// GraphGeometry.swift). The graph is a transit map: lines in the theme's
// width with round caps and joins, dots for commits, and a line that changes
// lanes does so on a short diagonal centered on the boundary between two
// rows. Each row draws its half of such a diagonal, from where its
// neighbors say the line crosses, so a column of rows reads as one picture.

use std::rc::Rc;

use espalier_core::graph::{EdgeKind, GraphEdge, GraphLayout, GraphRow};
use espalier_theme::{metrics::graph as m, Color, Dynamic, Theme, TrackPalette};
use gpui::{
    canvas, fill, point, prelude::*, px, size, Bounds, ContentMask, Hsla, LineCap, LineJoin, PathBuilder, PathStyle, Pixels,
    Point, StrokeOptions, Window,
};

use crate::style::hsla;

/// Node sizes (Metrics.Graph).
const DOT_GAP: f32 = 2.0;
const WORKING_COPY_STROKE: f32 = 2.0;
const CLEAN_WORKING_COPY_OPACITY: f32 = 0.5;
/// The 2-on-2 dash of the working copy's ring and edge, and unrouted edges.
const DASH: f32 = 2.0;
/// Stubs: how far beyond the node's gap they reach, the faded part at their
/// far end, and the chevron there.
const STUB_LENGTH: f32 = 9.0;
const STUB_FADE_LENGTH: f32 = 5.0;
const STUB_CHEVRON: f32 = 3.0;
const STUB_CHEVRON_OPACITY: f32 = 0.6;

/// Node radii: roomy rows', or Frost's compact ones'.
#[derive(Clone, Copy)]
struct Sizes {
    dot: f32,
    head_dot: f32,
    merge_hole: f32,
    head_hole: f32,
    working_copy: f32,
}

const ROOMY: Sizes = Sizes { dot: 6.0, head_dot: 7.5, merge_hole: 2.5, head_hole: 3.0, working_copy: 6.0 };
const COMPACT: Sizes = Sizes { dot: 5.0, head_dot: 6.5, merge_hole: 2.25, head_hole: 2.5, working_copy: 5.25 };

/// How a row's node is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Node {
    Commit,
    Merge,
    /// The current tip (HEAD's commit): a bigger dot with a hole.
    Head,
    /// The working copy: a dashed ring with changes, a faint one without.
    WorkingCopy { is_dirty: bool },
}

/// The graph column's geometry, shared by every row.
#[derive(Clone, Copy)]
pub struct Geometry {
    row_height: f32,
    lane_pitch: f32,
    pub column_width: f32,
    bend: f32,
    node_scale: f32,
    line_width: f32,
    sizes: Sizes,
}

impl Geometry {
    pub fn new(theme: &Theme, lane_count: usize, row_height: f32) -> Self {
        let lanes = lane_count.max(1);
        let compressed = lanes > m::MAX_UNCOMPRESSED_LANES;
        let lane_pitch = if compressed { m::COMPRESSED_LANE_PITCH } else { theme.definition.graph.lane_pitch };
        let width = m::LEADING_INSET + lane_pitch * lanes as f32 + m::TRAILING_INSET;
        Self {
            row_height,
            lane_pitch,
            column_width: width.clamp(m::MINIMUM_COLUMN_WIDTH, m::MAXIMUM_COLUMN_WIDTH),
            bend: (row_height * m::BEND_FRACTION).round(),
            node_scale: if compressed { m::COMPRESSED_NODE_SCALE } else { 1.0 },
            line_width: theme.definition.graph.line_width,
            sizes: if theme.definition.is_frost() { COMPACT } else { ROOMY },
        }
    }

    fn lane_x(&self, lane: usize) -> f32 {
        m::LEADING_INSET + self.lane_pitch * lane as f32 + self.lane_pitch / 2.0
    }

    /// Where a line crosses a row boundary on its way from lane `from`
    /// (above) to lane `to` (below): halfway.
    fn crossing_x(&self, from: usize, to: usize) -> f32 {
        if from == to { self.lane_x(from) } else { (self.lane_x(from) + self.lane_x(to)) / 2.0 }
    }

    fn node_y(&self) -> f32 {
        (self.row_height / 2.0).floor()
    }

    /// How far from the node's center its gap (or the ring) reaches.
    fn clearance(&self, node: Node) -> f32 {
        match node {
            Node::Commit | Node::Merge => (self.sizes.dot + DOT_GAP) * self.node_scale,
            Node::Head => (self.sizes.head_dot + DOT_GAP) * self.node_scale,
            Node::WorkingCopy { .. } => self.sizes.working_copy * self.node_scale + WORKING_COPY_STROKE / 2.0,
        }
    }

    fn outgoing_stub_end(&self, node_x: f32, side: Option<f32>) -> (f32, f32) {
        let reach = self.clearance(Node::Commit) + STUB_LENGTH;
        let node_y = self.node_y();
        match side {
            None => (node_x, (node_y + reach).min(self.row_height - 1.0)),
            Some(side) => {
                let diagonal = (reach / 2f32.sqrt()).min(self.row_height - 1.0 - node_y);
                (node_x + side * diagonal, node_y + diagonal)
            }
        }
    }

    fn incoming_stub_start(&self, node_x: f32, side: Option<f32>) -> (f32, f32) {
        let reach = self.clearance(Node::Commit) + STUB_LENGTH;
        let node_y = self.node_y();
        match side {
            None => (node_x, (node_y - reach).max(1.0)),
            Some(side) => {
                let diagonal = (reach / 2f32.sqrt()).min(node_y - 1.0);
                (node_x + side * diagonal, node_y - diagonal)
            }
        }
    }
}

/// The lines that change lanes at one of a row's edges: at its top, those
/// the row above's node sends into other lanes (merges); at its bottom,
/// those turning into the next row's node (forks).
struct Bends {
    node_lane: usize,
    lanes: Vec<usize>,
    /// At the top: lanes a merge joins while a line already runs down them.
    joined: Vec<usize>,
}

impl Bends {
    fn of(row: &GraphRow, kind: EdgeKind) -> Option<Self> {
        let lanes: Vec<usize> = row.edges.iter().filter(|e| e.kind == kind && e.lane != row.lane).map(|e| e.lane).collect();
        if lanes.is_empty() {
            return None;
        }
        let joined = if kind == EdgeKind::Outgoing {
            row.edges.iter().filter(|e| e.kind == EdgeKind::Passing && lanes.contains(&e.lane)).map(|e| e.lane).collect()
        } else {
            Vec::new()
        };
        Some(Self { node_lane: row.lane, lanes, joined })
    }

    /// Where the line in `lane` goes beyond the edge.
    fn end(&self, lane: usize) -> usize {
        if self.lanes.contains(&lane) { self.node_lane } else { lane }
    }
}

/// The working copy's dashed edge down to HEAD: which segment of a row is
/// part of it.
#[derive(Clone, Copy)]
enum Dashed {
    Outgoing(usize),
    Passing(usize),
    Incoming(usize),
}

impl Dashed {
    fn contains(&self, edge: &GraphEdge) -> bool {
        match *self {
            Dashed::Outgoing(l) => edge.kind == EdgeKind::Outgoing && edge.lane == l,
            Dashed::Passing(l) => edge.kind == EdgeKind::Passing && edge.lane == l,
            Dashed::Incoming(l) => edge.kind == EdgeKind::Incoming && edge.lane == l,
        }
    }
}

/// What a row needs from the rest of the history to be drawn.
pub struct RowContext {
    pub layout: Rc<GraphLayout>,
    pub tracks: Rc<TrackPalette>,
    pub geometry: Geometry,
    /// HEAD's commit's row, when it's shown.
    pub head_row: Option<usize>,
    pub has_head: bool,
    pub working_copy_is_dirty: bool,
}

/// The graph cell of row `index`, `is_merge` when its commit has more than
/// one parent. `background` fills the nodes' gaps and holes, and
/// `node_opacity` draws the node alone fainter.
pub fn graph_cell(theme: &Theme, cx: &RowContext, index: usize, is_merge: bool, background: Color, node_opacity: f32) -> impl gpui::IntoElement {
    let layout = cx.layout.clone();
    let tracks = cx.tracks.clone();
    let geometry = cx.geometry;
    let theme = *theme;
    let row = layout.rows[index].clone();
    let node = if row.is_uncommitted_work {
        Node::WorkingCopy { is_dirty: cx.working_copy_is_dirty }
    } else if Some(index) == cx.head_row {
        Node::Head
    } else if is_merge {
        Node::Merge
    } else {
        Node::Commit
    };
    let above = index.checked_sub(1).and_then(|i| Bends::of(&layout.rows[i], EdgeKind::Outgoing));
    let below = layout.rows.get(index + 1).and_then(|r| Bends::of(r, EdgeKind::Incoming));
    let dashed = (cx.has_head && layout.has_uncommitted_work_row).then(|| {
        let lane = layout.rows[0].lane;
        if index == 0 {
            Some(Dashed::Outgoing(lane))
        } else if Some(index) == cx.head_row {
            Some(Dashed::Incoming(lane))
        } else if cx.head_row.is_none_or(|h| index < h) {
            Some(Dashed::Passing(lane))
        } else {
            None
        }
    });
    let dashed = dashed.flatten();

    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let painter = Painter { origin: bounds.origin, theme, tracks: &tracks, g: geometry, node_opacity };
                painter.draw(window, &row, index, node, above.as_ref(), below.as_ref(), dashed, background);
            });
        },
    )
    .w(px(geometry.column_width))
    .h(px(geometry.row_height))
    .flex_shrink_0()
}

struct Painter<'a> {
    /// A node a search doesn't match is faint; its lines aren't.
    node_opacity: f32,
    origin: Point<Pixels>,
    theme: Theme,
    tracks: &'a TrackPalette,
    g: Geometry,
}

impl Painter<'_> {
    fn p(&self, x: f32, y: f32) -> Point<Pixels> {
        point(self.origin.x + px(x), self.origin.y + px(y))
    }

    fn color(&self, track: usize) -> Hsla {
        hsla(self.theme.c(self.tracks.color(track)))
    }

    /// Strokes the polyline through `points` (each `None` starts a new
    /// piece), round-capped, or butt-capped in 2-on-2 dashes.
    fn stroke(&self, window: &mut Window, pieces: &[&[(f32, f32)]], color: Hsla, width: f32, dashed: bool) {
        let style = StrokeOptions {
            line_width: width,
            line_cap: if dashed { LineCap::Butt } else { LineCap::Round },
            line_join: LineJoin::Round,
            ..Default::default()
        };
        let mut builder = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(style));
        if dashed {
            builder = builder.dash_array(&[px(DASH), px(DASH)]);
        }
        for piece in pieces {
            let Some((first, rest)) = piece.split_first() else { continue };
            builder.move_to(self.p(first.0, first.1));
            for (x, y) in rest {
                builder.line_to(self.p(*x, *y));
            }
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
    }

    fn circle(&self, window: &mut Window, (x, y): (f32, f32), radius: f32, color: Hsla) {
        let bounds = Bounds::new(self.p(x - radius, y - radius), size(px(radius * 2.0), px(radius * 2.0)));
        window.paint_quad(fill(bounds, color).corner_radii(px(radius)));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        window: &mut Window,
        row: &GraphRow,
        index: usize,
        node: Node,
        above: Option<&Bends>,
        below: Option<&Bends>,
        dashed: Option<Dashed>,
        background: Color,
    ) {
        let g = &self.g;
        let node_x = g.lane_x(row.lane);
        let node_y = g.node_y();
        let height = g.row_height;
        let bend = g.bend;
        let width = g.line_width;
        let top_x = |lane: usize, end: usize| g.crossing_x(above.map_or(lane, |b| b.end(lane)), end);
        let bottom_x = |lane: usize, start: usize| g.crossing_x(start, below.map_or(lane, |b| b.end(lane)));
        let joins_above = |lane: usize| above.is_some_and(|b| b.joined.contains(&lane));
        // Dashes continue from the row above: a dashed line starts where the
        // pattern stands at this row's top.
        let phase = (index as f32 * height) % (DASH * 2.0);

        // Lines first, then stubs, then the node on top. Lines run to the
        // node's center, and its gap covers their ends.
        for edge in &row.edges {
            let color = self.color(edge.track);
            let is_dashed = dashed.is_some_and(|d| d.contains(edge));
            let top = if is_dashed { -phase } else { 0.0 };
            match edge.kind {
                EdgeKind::Passing => {
                    let x = g.lane_x(edge.lane);
                    let t = top_x(edge.lane, edge.lane);
                    let b = bottom_x(edge.lane, edge.lane);
                    let mut line = Vec::new();
                    if t != x {
                        // The diagonal's whole length, from beyond the top
                        // edge, so it meets the row above's half without a notch.
                        line.push((2.0 * t - x, -bend));
                        line.push((x, bend));
                    } else {
                        line.push((x, top));
                    }
                    if b != x {
                        line.push((x, height - bend));
                        line.push((2.0 * b - x, height + bend));
                    } else {
                        line.push((x, height));
                    }
                    let joined = [(x, 0.0), (x, bend)];
                    let pieces: Vec<&[(f32, f32)]> =
                        if joins_above(edge.lane) { vec![&line, &joined] } else { vec![&line] };
                    self.stroke(window, &pieces, color, width, is_dashed);
                }
                EdgeKind::Incoming => {
                    let joint = (node_x, bend.min(node_y));
                    let enter = |t: f32| -> Vec<(f32, f32)> {
                        if t != node_x { vec![(2.0 * t - node_x, -joint.1), joint] } else { vec![(node_x, top)] }
                    };
                    let mut line = enter(top_x(edge.lane, row.lane));
                    line.push((node_x, node_y));
                    let mut pieces = vec![line];
                    if joins_above(edge.lane) {
                        let mut other = enter(g.crossing_x(edge.lane, row.lane));
                        other.push(joint);
                        pieces.push(other);
                    }
                    let pieces: Vec<&[(f32, f32)]> = pieces.iter().map(Vec::as_slice).collect();
                    self.stroke(window, &pieces, color, width, is_dashed);
                }
                EdgeKind::Outgoing => {
                    let b = bottom_x(edge.lane, row.lane);
                    let line = if b != node_x {
                        let start = (height - bend).max(node_y);
                        vec![(node_x, node_y), (node_x, start), (2.0 * b - node_x, 2.0 * height - start)]
                    } else {
                        vec![(node_x, node_y), (node_x, height)]
                    };
                    self.stroke(window, &[&line], color, width, is_dashed);
                }
                _ => {}
            }
        }

        let clearance = g.clearance(node);
        let mut stubs = StubLayout::new(row);
        for edge in &row.edges {
            let color = self.color(edge.track);
            match edge.kind {
                EdgeKind::OutgoingStub => {
                    let side = if edge.parent_index == 0 { Some(None) } else { stubs.next_outgoing().map(Some) };
                    if let Some(side) = side {
                        let end = g.outgoing_stub_end(node_x, side);
                        let dir = unit((end.0 - node_x, end.1 - node_y));
                        let start = (node_x + dir.0 * clearance, node_y + dir.1 * clearance);
                        self.fading(window, start, end, false, color);
                        self.chevron(window, end, dir, color);
                    }
                }
                EdgeKind::IncomingStub => {
                    if let Some(side) = stubs.next_incoming() {
                        let start = g.incoming_stub_start(node_x, side);
                        let dir = unit((node_x - start.0, node_y - start.1));
                        let end = (node_x - dir.0 * clearance, node_y - dir.1 * clearance);
                        self.fading(window, start, end, true, color);
                        self.chevron(window, start, (-dir.0, -dir.1), color);
                    }
                }
                EdgeKind::Unrouted => {
                    let reach = ((g.clearance(Node::Commit) + STUB_LENGTH) / 2f32.sqrt()).min(node_y - 1.0);
                    let end = (node_x - reach, node_y - reach);
                    let dir = unit((end.0 - node_x, end.1 - node_y));
                    let start = (node_x + dir.0 * clearance, node_y + dir.1 * clearance);
                    self.stroke(window, &[&[start, end]], color, width, true);
                    self.chevron(window, end, dir, color);
                }
                _ => {}
            }
        }

        self.node(window, node, row.track, (node_x, node_y), background);
    }

    /// A stub's line: solid from the node's side, fading over its last
    /// `STUB_FADE_LENGTH` toward the far end.
    fn fading(&self, window: &mut Window, start: (f32, f32), end: (f32, f32), fade_in: bool, color: Hsla) {
        let v = (end.0 - start.0, end.1 - start.1);
        let length = (v.0 * v.0 + v.1 * v.1).sqrt();
        if length <= 0.0 {
            return;
        }
        let u = (v.0 / length, v.1 / length);
        let at = |d: f32| (start.0 + u.0 * d, start.1 + u.1 * d);
        let fade = STUB_FADE_LENGTH.min(length);
        let solid = length - fade;
        let (from, to) = if fade_in { (fade, length) } else { (0.0, solid) };
        let width = self.g.line_width;
        if to > from {
            self.stroke(window, &[&[at(from), at(to)]], color, width, false);
        }
        let steps = fade.ceil().max(1.0) as usize;
        let step = fade / steps as f32;
        for i in 0..steps {
            let from = if fade_in { 0.0 } else { solid } + i as f32 * step;
            let distance = if fade_in { fade - (i as f32 + 0.5) * step } else { (i as f32 + 0.5) * step };
            let alpha = (1.0 - distance / fade).max(0.0);
            let style = StrokeOptions { line_width: width, line_cap: LineCap::Butt, ..Default::default() };
            let mut builder = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(style));
            builder.move_to(self.p(at(from).0, at(from).1));
            builder.line_to(self.p(at(from + step).0, at(from + step).1));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color.opacity(alpha));
            }
        }
    }

    /// The chevron at a stub's far end, its arms back from the tip at 45°.
    fn chevron(&self, window: &mut Window, tip: (f32, f32), dir: (f32, f32), color: Hsla) {
        let d = unit(dir);
        let back = (-d.0 * STUB_CHEVRON * 0.75, -d.1 * STUB_CHEVRON * 0.75);
        let across = (-d.1 * STUB_CHEVRON * 0.75, d.0 * STUB_CHEVRON * 0.75);
        let arms = [
            (tip.0 + back.0 + across.0, tip.1 + back.1 + across.1),
            tip,
            (tip.0 + back.0 - across.0, tip.1 + back.1 - across.1),
        ];
        let width = self.g.line_width.min(self.g.line_width + 0.25);
        self.stroke(window, &[&arms], color.opacity(STUB_CHEVRON_OPACITY), width, false);
    }

    fn node(&self, window: &mut Window, node: Node, track: usize, center: (f32, f32), background: Color) {
        let g = &self.g;
        let color = self.color(track).opacity(self.node_opacity);
        let bg = hsla(background);
        let (radius, hole) = match node {
            Node::Commit => (g.sizes.dot, None),
            Node::Merge => (g.sizes.dot, Some(g.sizes.merge_hole)),
            Node::Head => (g.sizes.head_dot, Some(g.sizes.head_hole)),
            Node::WorkingCopy { is_dirty } => {
                // The ring: the gap in the background, then the stroke.
                let radius = g.sizes.working_copy * g.node_scale;
                self.circle(window, center, radius + WORKING_COPY_STROKE / 2.0, bg);
                let style = StrokeOptions { line_width: WORKING_COPY_STROKE, line_cap: LineCap::Butt, ..Default::default() };
                let mut builder = PathBuilder::stroke(px(WORKING_COPY_STROKE)).with_style(PathStyle::Stroke(style));
                if is_dirty {
                    builder = builder.dash_array(&[px(DASH), px(DASH)]);
                }
                let (x, y) = center;
                builder.move_to(self.p(x + radius, y));
                builder.arc_to(point(px(radius), px(radius)), px(0.), false, true, self.p(x - radius, y));
                builder.arc_to(point(px(radius), px(radius)), px(0.), false, true, self.p(x + radius, y));
                builder.close();
                if let Ok(path) = builder.build() {
                    let color = if is_dirty { color } else { color.opacity(CLEAN_WORKING_COPY_OPACITY) };
                    window.paint_path(path, color);
                }
                return;
            }
        };
        // The gap is opaque, so it hides the lines' ends.
        self.circle(window, center, (radius + DOT_GAP) * g.node_scale, bg);
        self.circle(window, center, radius * g.node_scale, color);
        if let Some(hole) = hole {
            self.circle(window, center, hole * g.node_scale, bg);
        }
    }
}

/// One row's part of the simple list's rail (SimpleRail): the branch as one
/// line, and beside it an expanded merge's commits.
#[derive(Clone, Copy, Debug)]
pub struct Rail {
    pub node: RailNode,
    pub node_color: Dynamic,
    pub top: Option<Dynamic>,
    pub bottom: Option<Dynamic>,
    /// A merge's line leaving on a short diagonal; it fades out, or goes on
    /// to the merge's commits.
    pub stub: Option<(Dynamic, bool)>,
    /// The line merged commits sit on, and whether it ends here.
    pub side: Option<(Dynamic, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailNode {
    Head,
    Commit,
    Merge,
    Merged,
}

pub const RAIL_WIDTH: f32 = 40.0;
const RAIL_X: f32 = 18.0;
const MERGED_X: f32 = 34.0;
const RAIL_STUB_DIAGONAL: f32 = 4.0;
const RAIL_STUB_TURN_END: f32 = 14.0;
const RAIL_FADE_START: f32 = 6.0;

/// The rail's cell; `background` fills the node's gap and hole.
pub fn rail_cell(theme: &Theme, rail: Rail, row_height: f32, background: Color, node_opacity: f32) -> impl gpui::IntoElement {
    let theme = *theme;
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let g = Geometry::new(&theme, 1, row_height);
            let p = RailPainter { origin: bounds.origin, width: g.line_width };
            let color = |c: Dynamic| hsla(theme.c(c));
            let middle = (row_height / 2.0).round();
            if let Some(top) = rail.top {
                p.line(window, &[(RAIL_X, 0.0), (RAIL_X, middle)], color(top));
            }
            if let Some(bottom) = rail.bottom {
                p.line(window, &[(RAIL_X, middle), (RAIL_X, row_height)], color(bottom));
            }
            if let Some((side, fades)) = rail.side {
                p.line(window, &[(MERGED_X, 0.0), (MERGED_X, middle)], color(side));
                p.down(window, MERGED_X, middle, middle + RAIL_FADE_START, row_height, color(side), fades);
            }
            if let Some((stub, fades)) = rail.stub {
                // A diagonal, a turn down, then on to the row's bottom.
                let (start, control, end) = (
                    (RAIL_X + RAIL_STUB_DIAGONAL, middle + RAIL_STUB_DIAGONAL),
                    (MERGED_X, middle + 2.0 * RAIL_STUB_DIAGONAL),
                    (MERGED_X, middle + RAIL_STUB_TURN_END),
                );
                let mut line = vec![(RAIL_X, middle), start];
                const STEPS: usize = 12;
                line.extend((1..=STEPS).map(|i| {
                    let t = i as f32 / STEPS as f32;
                    let mix = |a: f32, b: f32, c: f32| (1.0 - t) * (1.0 - t) * a + 2.0 * (1.0 - t) * t * b + t * t * c;
                    (mix(start.0, control.0, end.0), mix(start.1, control.1, end.1))
                }));
                line.push((MERGED_X, row_height));
                p.fading_down(window, &line, middle + RAIL_FADE_START, row_height, color(stub), fades);
            }
            let sizes = g.sizes;
            let (radius, hole) = match rail.node {
                RailNode::Head => (sizes.head_dot, Some(sizes.head_hole)),
                RailNode::Commit => (sizes.dot, None),
                RailNode::Merge | RailNode::Merged => (sizes.dot, Some(sizes.merge_hole)),
            };
            let center = (if rail.node == RailNode::Merged { MERGED_X } else { RAIL_X }, middle);
            let gap = hsla(background);
            p.circle(window, center, radius + DOT_GAP, gap);
            p.circle(window, center, radius, color(rail.node_color).opacity(node_opacity));
            if let Some(hole) = hole {
                p.circle(window, center, hole, gap);
            }
        },
    )
    .w(px(RAIL_WIDTH))
    .h(px(row_height))
}

struct RailPainter {
    origin: Point<Pixels>,
    width: f32,
}

impl RailPainter {
    fn line(&self, window: &mut Window, points: &[(f32, f32)], color: impl Into<gpui::Background>) {
        let style = StrokeOptions { line_width: self.width, line_cap: LineCap::Butt, line_join: LineJoin::Round, ..Default::default() };
        let mut builder = PathBuilder::stroke(px(self.width)).with_style(PathStyle::Stroke(style));
        for (i, (x, y)) in points.iter().enumerate() {
            let p = point(self.origin.x + px(*x), self.origin.y + px(*y));
            if i == 0 { builder.move_to(p) } else { builder.line_to(p) }
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn down(&self, window: &mut Window, x: f32, from: f32, fade_start: f32, to: f32, color: Hsla, fades: bool) {
        self.fading_down(window, &[(x, from), (x, to)], fade_start, to, color, fades);
    }

    /// Strokes a line that only goes down, fading from `fade_start` to its
    /// end when it `fades`.
    fn fading_down(&self, window: &mut Window, points: &[(f32, f32)], fade_start: f32, end: f32, color: Hsla, fades: bool) {
        if !fades {
            self.line(window, points, color);
            return;
        }
        // In slices one high, each a little fainter: the points where the
        // line crosses y.
        let at = |y: f32| {
            let next = points.iter().position(|p| p.1 >= y).unwrap_or(points.len() - 1).max(1);
            let (a, b) = (points[next - 1], points[next]);
            let t = if b.1 > a.1 { ((y - a.1) / (b.1 - a.1)).clamp(0.0, 1.0) } else { 1.0 };
            (a.0 + (b.0 - a.0) * t, y)
        };
        let mut solid: Vec<_> = points.iter().copied().filter(|p| p.1 < fade_start).collect();
        solid.push(at(fade_start));
        self.line(window, &solid, color);
        let mut y = fade_start;
        while y < end {
            let to = (y + 1.0).min(end);
            let alpha = 1.0 - ((y + to) / 2.0 - fade_start) / (end - fade_start);
            self.line(window, &[at(y), at(to)], color.opacity(alpha));
            y = to;
        }
    }

    fn circle(&self, window: &mut Window, (x, y): (f32, f32), radius: f32, color: Hsla) {
        let origin = point(self.origin.x + px(x - radius), self.origin.y + px(y - radius));
        window.paint_quad(fill(Bounds::new(origin, size(px(radius * 2.0), px(radius * 2.0))), color).corner_radii(px(radius)));
    }
}

fn unit((x, y): (f32, f32)) -> (f32, f32) {
    let length = (x * x + y * y).sqrt();
    if length > 0.0 { (x / length, y / length) } else { (x, y) }
}

/// Where a row's stubs go around its node: a first parent's straight down,
/// the others diagonally beside it on the side its lines leave free, two at
/// most each way.
struct StubLayout {
    outgoing: (f32, f32),
    incoming: (Option<f32>, Option<f32>),
    outgoing_count: usize,
    incoming_count: usize,
}

impl StubLayout {
    fn new(row: &GraphRow) -> Self {
        let (mut out_right, mut out_left, mut in_right, mut in_left, mut in_above) = (false, false, false, false, false);
        for edge in &row.edges {
            match edge.kind {
                EdgeKind::Outgoing if edge.lane != row.lane => {
                    if edge.lane > row.lane { out_right = true } else { out_left = true }
                }
                EdgeKind::Incoming => {
                    if edge.lane == row.lane {
                        in_above = true
                    } else if edge.lane > row.lane {
                        in_right = true
                    } else {
                        in_left = true
                    }
                }
                _ => {}
            }
        }
        let outgoing = if out_right && !out_left { (-1.0, 1.0) } else { (1.0, -1.0) };
        let right_taken = in_right && !in_left;
        let incoming = if in_above {
            if right_taken { (Some(-1.0), Some(1.0)) } else { (Some(1.0), Some(-1.0)) }
        } else {
            (None, Some(if right_taken { -1.0 } else { 1.0 }))
        };
        Self { outgoing, incoming, outgoing_count: 0, incoming_count: 0 }
    }

    fn next_outgoing(&mut self) -> Option<f32> {
        self.outgoing_count += 1;
        match self.outgoing_count {
            1 => Some(self.outgoing.0),
            2 => Some(self.outgoing.1),
            _ => None,
        }
    }

    /// The side of the next incoming stub (None for straight above), or
    /// None past two.
    fn next_incoming(&mut self) -> Option<Option<f32>> {
        self.incoming_count += 1;
        match self.incoming_count {
            1 => Some(self.incoming.0),
            2 => Some(self.incoming.1),
            _ => None,
        }
    }
}
