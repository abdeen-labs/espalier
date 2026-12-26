// Go ▸ Back, Forward and Go to Commit… (StubNavigator.swift,
// GoToCommitSheet.swift): the commits jumped from in each repository, and
// the sheet that finds one by its SHA.

use std::collections::HashMap;
use std::path::PathBuf;

use std::time::Duration;

use espalier_core::graph::{EdgeKind, GraphEdge};
use espalier_git::{Commit, ExecOptions};
use gpui::{prelude::*, px, AnyElement, Context, Div, Entity, Pixels, Point, Window};

use crate::branches::Sheet;
use crate::icons::Icon;
use crate::text_field::TextField;
use crate::views::{MainWindow, Place};

const TRAIL_LIMIT: usize = 100;
/// How long the pointer rests on a line before the others are dimmed.
const HOVER_DWELL: Duration = Duration::from_millis(250);
/// A jump's target pulses twice, each time in and out.
pub const PULSE: Duration = Duration::from_millis(1200);

/// The line under the pointer, and the row at the other end of a stub there.
type GraphTarget = (Option<usize>, Option<usize>);

#[derive(Default)]
pub struct GraphHover {
    pub shown: GraphTarget,
    /// What the pointer rests on, until it's shown.
    pending: Option<GraphTarget>,
    /// Goes up as the pointer moves on, so an older wait does nothing.
    round: usize,
}

/// The row a stub leads to, when it's loaded.
fn other_end(edge: &GraphEdge) -> Option<usize> {
    match edge.kind {
        EdgeKind::IncomingStub => edge.child_row,
        _ => edge.parent_row,
    }
}

/// The commits jumped from, and the ones gone back from, by SHA.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trail {
    back: Vec<String>,
    forward: Vec<String>,
}

impl Trail {
    fn record(&mut self, origin: String) {
        if self.back.last() != Some(&origin) {
            self.back.push(origin);
            let extra = self.back.len().saturating_sub(TRAIL_LIMIT);
            self.back.drain(..extra);
        }
        self.forward.clear();
    }

    fn step(&mut self, forward: bool, current: Option<String>) -> Option<String> {
        let (from, to) = if forward { (&mut self.forward, &mut self.back) } else { (&mut self.back, &mut self.forward) };
        let target = from.pop()?;
        to.extend(current);
        Some(target)
    }
}

pub type Trails = HashMap<PathBuf, Trail>;

/// The commit whose SHA `typed` begins.
fn find_commit(runtime: &espalier_git::GitRuntime, path: &std::path::Path, typed: &str) -> Option<String> {
    let args = ["rev-parse", "--verify", "--quiet", &format!("{typed}^{{commit}}")];
    let output = runtime.git(&args, path, "findCommit", &ExecOptions::default()).ok()?;
    let sha = output.stdout_text().trim().to_string();
    // A branch or tag named like a SHA isn't one.
    sha.starts_with(&typed.to_lowercase()).then_some(sha)
}

/// The sheet's commit SHA, and what came of the last one: whether that's an
/// error, and what it says.
#[derive(Clone)]
pub struct GoToCommitSheet {
    field: Entity<TextField>,
    problem: Option<(bool, String)>,
    /// While the commit is looked for: the one selected before.
    leaving: Option<Option<String>>,
}

impl GoToCommitSheet {
    pub fn can_go(&self, cx: &gpui::App) -> bool {
        is_commit_id(self.field.read(cx).text())
    }
}

fn is_commit_id(text: &str) -> bool {
    let text = text.trim();
    (4..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

impl MainWindow {
    fn commit_at_row(&self, row: usize) -> Option<&Commit> {
        let s = self.repo.snapshot.as_ref().ok()?;
        let first = usize::from(self.listed_comparison().is_none());
        self.listed_commits(s).get(row.checked_sub(first)?)
    }

    /// The history's row at a point of the window, the line there, and a
    /// stub whose end is there.
    fn graph_hit(&self, at: Point<Pixels>) -> Option<(usize, Option<usize>, Option<GraphEdge>)> {
        let s = self.repo.snapshot.as_ref().ok()?;
        let layout = self.listed_comparison().map_or(&s.graph, |c| &c.graph);
        let height = crate::views::history_row_height(&self.theme);
        let geometry = crate::graph_view::Geometry::new(&self.theme, layout.lane_count, height);
        let (bounds, scrolled) = {
            let state = self.history_scroll.0.borrow();
            (state.base_handle.bounds(), state.base_handle.offset().y)
        };
        if !bounds.contains(&at) {
            return None;
        }
        let (x, y) = (f32::from(at.x - bounds.left()), f32::from(at.y - bounds.top() - scrolled));
        let row = (y / height) as usize;
        let (line, stub) = geometry.hit(layout.rows.get(row)?, (x, y - row as f32 * height));
        Some((row, line, stub))
    }

    /// The pointer moved over the history, or left it: the line it rests on
    /// stands out, and so does a stub's other end.
    pub(crate) fn graph_pointer(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let (_, line, stub) = at.and_then(|at| self.graph_hit(at)).unwrap_or_default();
        let target = (line, stub.as_ref().and_then(other_end));
        let hover = &mut self.graph_hover;
        if target == hover.shown || target == (None, None) {
            hover.pending = None;
            hover.round += 1;
            // Leaving the lines clears at once.
            if target != hover.shown {
                hover.shown = target;
                cx.notify();
            }
            return;
        }
        if hover.pending == Some(target) {
            return;
        }
        hover.pending = Some(target);
        hover.round += 1;
        let round = hover.round;
        let wait = cx.background_executor().timer(HOVER_DWELL);
        cx.spawn(async move |this, cx| {
            wait.await;
            this.update(cx, |this, cx| {
                if this.graph_hover.round == round {
                    this.graph_hover.shown = target;
                    this.graph_hover.pending = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The rows whose nodes are outlined: a hovered stub's other end, and a
    /// jump's target while it pulses.
    pub(crate) fn outlined_rows(&self, s: &crate::repo::RepoSnapshot) -> Vec<(usize, f32)> {
        let mut rows: Vec<_> = self.graph_hover.shown.1.map(|row| (row, 1.)).into_iter().collect();
        if let Some((sha, since)) = &self.pulse {
            if let Some(ix) = self.listed_commits(s).iter().position(|c| c.sha == *sha) {
                let cycles = since.elapsed().as_secs_f32() / PULSE.as_secs_f32() * 2.;
                // Eased in and out, twice.
                let opacity = (1. - (cycles.min(2.) * std::f32::consts::TAU).cos()) / 2.;
                rows.push((ix + usize::from(self.listed_comparison().is_none()), opacity));
            }
        }
        rows
    }

    /// Follows the stub at a point; whether there was one.
    pub(crate) fn click_stub(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some((row, _, Some(edge))) = self.graph_hit(at) else { return false };
        let origin = self.commit_at_row(row).map(|c| c.sha.clone());
        let target = match other_end(&edge) {
            Some(row) => self.commit_at_row(row).map(|c| c.sha.clone()),
            // Not loaded yet: going there loads it. A parent that isn't in
            // the history has nowhere to go.
            None if self.repo.snapshot.as_ref().is_ok_and(|s| s.is_complete) => None,
            None => self.commit_at_row(row).and_then(|c| c.parent_shas.get(edge.parent_index)).cloned(),
        };
        if let Some(sha) = target {
            self.graph_pointer(None, cx);
            self.record_jump(origin);
            self.reveal(&sha, sha.get(..7).unwrap_or(&sha));
        }
        cx.notify();
        true
    }

    /// What a row's node and stubs say under the pointer.
    pub(crate) fn graph_tooltips(&self, graph: &crate::graph_view::RowContext, row: usize) -> Vec<AnyElement> {
        let describe = |commit: &Commit| {
            if commit.summary.is_empty() { "Empty commit message".to_string() } else { espalier_core::rich_text::emojified(&commit.summary).to_string() }
        };
        let named = |row: usize| self.commit_at_row(row).map(|c| format!(": {} {}", c.sha.get(..7).unwrap_or(&c.sha), describe(c))).unwrap_or_default();
        let commits = |n: usize| if n == 1 { "1 commit".to_string() } else { format!("{} commits", crate::formatting::count(n)) };
        let is_complete = self.repo.snapshot.as_ref().is_ok_and(|s| s.is_complete);
        let text = |edge: Option<GraphEdge>| -> String {
            const NOT_SHOWN: &str = "This commit's parent isn't in the history shown.";
            let Some(edge) = edge else {
                let Some(commit) = self.commit_at_row(row) else {
                    return if graph.working_copy_is_dirty { "Uncommitted Changes" } else { "No Uncommitted Changes" }.into();
                };
                let refs = self.repo.snapshot.as_ref().ok().and_then(|s| s.refs.get(&commit.sha)).into_iter().flatten();
                let names: Vec<String> = refs.map(|r| r.name.clone()).chain(commit.tags.iter().cloned()).collect();
                return if names.is_empty() { describe(commit) } else { format!("{}\n{}", describe(commit), names.join(", ")) };
            };
            match (edge.kind, other_end(&edge)) {
                (EdgeKind::IncomingStub, Some(child)) => format!("Comes from {} above{}", commits(row.saturating_sub(child)), named(child)),
                (EdgeKind::Unrouted, Some(parent)) => format!("Its parent is shown above{}", named(parent)),
                (EdgeKind::OutgoingStub, Some(parent)) => format!("Continues {} below{}", commits(parent.saturating_sub(row)), named(parent)),
                (EdgeKind::OutgoingStub, None) if !is_complete => {
                    let parent = self.commit_at_row(row).and_then(|c| c.parent_shas.get(edge.parent_index));
                    let name = parent.map(|sha| format!(" ({})", sha.get(..7).unwrap_or(sha))).unwrap_or_default();
                    format!("Continues below the loaded commits{name}. Click to load them.")
                }
                _ => NOT_SHOWN.into(),
            }
        };
        let areas = graph.geometry.tooltip_areas(&graph.layout.rows[row]);
        areas
            .into_iter()
            .enumerate()
            .map(|(ix, (edge, x, y, size))| {
                gpui::div()
                    .id(("graph-tooltip", ix))
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .size(px(size))
                    .tooltip(crate::tooltip::tooltip(&self.theme, text(edge)))
                    .into_any_element()
            })
            .collect()
    }

    /// The line of development a listed commit is on.
    pub(crate) fn listed_track(&self, ix: usize) -> Option<usize> {
        let layout = self.listed_comparison().map_or(&self.repo.snapshot.as_ref().ok()?.graph, |c| &c.graph);
        layout.rows.get(layout.row_for_commit(ix)).map(|r| r.track).filter(|_| !self.is_simple())
    }

    /// Go ▸ First Parent, Second Parent: a parent that isn't loaded yet
    /// loads.
    pub(crate) fn go_to_parent(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(sha) = self.unloaded_parent(index) else { return };
        self.record_jump(self.selected_sha());
        self.reveal(&sha, sha.get(..7).unwrap_or(&sha));
        cx.notify();
    }

    /// The selected commit's parent, when older commits may hold it.
    pub(crate) fn unloaded_parent(&self, index: usize) -> Option<String> {
        let s = self.repo.snapshot.as_ref().ok()?;
        let commit = self.listed_commits(s).get(self.repo.selected_commit?)?;
        commit.parent_shas.get(index).filter(|_| !s.is_complete && self.listed_comparison().is_none()).cloned()
    }

    /// Whether the place shown lists commits, as Go's commands need.
    pub(crate) fn shows_commits(&self) -> bool {
        self.repo.snapshot.is_ok() && matches!(self.repo.place, Place::History | Place::Branch(_) | Place::Tag(_))
    }

    pub(crate) fn can_step_trail(&self, forward: bool) -> bool {
        self.shows_commits() && self.trails.get(&self.repo.path).is_some_and(|t| !if forward { &t.forward } else { &t.back }.is_empty())
    }

    pub(crate) fn step_trail(&mut self, forward: bool) {
        let current = self.selected_sha();
        let Some(target) = self.trails.get_mut(&self.repo.path).and_then(|t| t.step(forward, current)) else { return };
        let name = target.get(..7).unwrap_or(&target).to_string();
        self.reveal(&target, &name);
    }

    pub(crate) fn record_jump(&mut self, origin: Option<String>) {
        if let Some(origin) = origin {
            self.trails.entry(self.repo.path.clone()).or_default().record(origin);
        }
    }

    /// Goes from the selected commit to another listed one.
    pub(crate) fn go_to_commit(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some((sha, name)) = self.repo.snapshot.as_ref().ok().and_then(|s| self.listed_commits(s).get(ix)).map(|c| (c.sha.clone(), c.summary.clone())) else { return };
        self.record_jump(self.selected_sha());
        self.reveal(&sha, &name);
        cx.notify();
    }

    pub(crate) fn open_go_to_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.name_field("Commit SHA", window, cx) {
            let family = self.theme.definition.fonts.code_family;
            field.update(cx, |field, _| field.set_family(family));
            self.repo.sheet = Some(Sheet::GoToCommit(GoToCommitSheet { field, problem: None, leaving: None }));
            cx.notify();
        }
    }

    /// Shows the sheet's commit, or says in the sheet why it can't. The
    /// sheet stays while the commit is looked for.
    pub(crate) fn go_to_typed_commit(&mut self, mut sheet: GoToCommitSheet, cx: &mut Context<Self>) {
        let typed = sheet.field.read(cx).text().trim().to_string();
        sheet.problem = None;
        sheet.leaving = Some(self.selected_sha());
        self.repo.sheet = Some(Sheet::GoToCommit(sheet));
        let sought = typed.clone();
        self.read(
            move |runtime, path| find_commit(runtime, path, &sought),
            move |this, sha, _| {
                // Closed meanwhile, or looking for another.
                let Some(Sheet::GoToCommit(sheet)) = &mut this.repo.sheet else { return };
                if sheet.leaving.is_none() {
                    return;
                }
                match sha {
                    Some(sha) => this.reveal(&sha, &typed),
                    None => {
                        sheet.leaving = None;
                        sheet.problem = Some((true, format!("No commit matches “{typed}”.")));
                    }
                }
            },
        );
        cx.notify();
    }

    /// The commit looked for last was found and is selected, or isn't in
    /// the history shown: closes Go to Commit, or says so in it.
    pub(crate) fn settle_go_to_commit(&mut self, is_found: bool) {
        let Some(Sheet::GoToCommit(sheet)) = &mut self.repo.sheet else { return };
        let Some(origin) = sheet.leaving.take() else { return };
        if is_found {
            self.repo.sheet = None;
            self.record_jump(origin);
        } else {
            sheet.problem = Some((false, "That commit isn't on the branches the history shows. Choose All Branches to see more.".into()));
            // The sheet says it.
            self.repo.branch.clear_notice();
        }
    }

    pub(crate) fn go_to_commit_content(&self, sheet: &GoToCommitSheet) -> Div {
        let d = &self.theme.definition;
        let message = sheet.problem.as_ref().map(|(is_error, text)| {
            let (glyph, tint, color) = if *is_error { (Icon::StatusInvalid, d.delete, d.delete) } else { (Icon::Info, d.text3, d.text2) };
            self.icon_line(glyph, tint, color, text.clone())
        });
        gpui::div().flex().flex_col().gap(px(8.)).child(self.name_sheet_content(&sheet.field)).children(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn going_back_and_forward_retraces_the_jumps_until_a_new_one() {
        let mut trail = Trail::default();
        let sha = |s: &str| Some(s.to_string());
        trail.record("a".into());
        trail.record("a".into());
        trail.record("b".into());
        assert_eq!(trail.step(false, sha("c")), sha("b"));
        assert_eq!(trail.step(false, sha("b")), sha("a"));
        assert_eq!(trail.step(false, sha("a")), None);
        assert_eq!(trail.step(true, sha("a")), sha("b"));
        trail.record("b".into());
        assert_eq!(trail.step(true, sha("d")), None);
        assert_eq!(trail.back, ["a", "b"]);
        (0..150).for_each(|n| trail.record(n.to_string()));
        assert_eq!((trail.back.len(), trail.back[0].as_str()), (TRAIL_LIMIT, "50"));
    }

    #[test]
    fn a_commit_id_is_4_to_64_hexadecimal_digits() {
        assert!(is_commit_id(" 1aBc ") && is_commit_id(&"f".repeat(64)));
        assert!(!is_commit_id("abc") && !is_commit_id("main") && !is_commit_id(&"f".repeat(65)) && !is_commit_id("HEAD~1"));
    }
}
