// A branch's place (BranchHeader, HistoryPlaces): the history focused on
// the branch's tip, or its commits compared with the current branch's,
// Ahead and Behind counted from the branch's side. A branch's Ahead is where
// a merge, a squash and merge, or a rebase starts (MergeCallToAction).
// Renaming and deleting branches are here too.

use crate::motion::Washed;
use std::rc::Rc;

use espalier_core::graph::GraphLayout;
use espalier_git::{delete_branch, delete_remote_branch, mergeability, rename_branch, split_upstream, CheckoutTarget, Commit, ExecOptions, Mergeability};
use espalier_theme::{metrics, text_style, TrackPalette};
use gpui::{div, prelude::*, px, AnyElement, Context, Div, Window};

use crate::branches::{Notice, Sheet};
use crate::discarding::Confirmed;
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::repo::{HistoryScope, RepoSnapshot, HISTORY_PAGE};
use crate::style::{card_shadow, sans, ThemeExt};
use crate::views::{MainWindow, Place};

/// History loads no further than this to find a branch's or tag's commit.
const REVEAL_LIMIT: usize = 51_200;
const HEADER_PADDING: f32 = 14.;

/// What a branch's place lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BranchView {
    #[default]
    History,
    /// The commits the branch has that the current one doesn't.
    Ahead,
    /// The current branch's own.
    Behind,
}

/// How a branch comes into the current one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MergeMethod {
    #[default]
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    const ALL: [Self; 3] = [Self::Merge, Self::Squash, Self::Rebase];

    fn label(self) -> &'static str {
        match self {
            Self::Merge => "Create a Merge Commit",
            Self::Squash => "Squash and Merge",
            Self::Rebase => "Rebase",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Merge => "Adds the selected branch's commits to the current branch with a merge commit.",
            Self::Squash => "Combines the selected branch's commits into one commit on the current branch.",
            Self::Rebase => "Replays the current branch's commits on top of the selected branch.",
        }
    }
}

/// Whether the branch would merge into the current one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeCheck {
    /// Not looked at yet.
    Needed,
    Checking,
    Done(Mergeability),
    Failed,
}

/// A branch compared with the current one.
pub struct Comparison {
    reference: String,
    /// The current branch's commit and the other's.
    ours: String,
    theirs: String,
    ahead: u32,
    behind: u32,
    /// The listed commits: `view`'s.
    view: BranchView,
    pub commits: Vec<Commit>,
    pub graph: GraphLayout,
    pub tracks: TrackPalette,
    check: MergeCheck,
    /// Its commits are being read.
    is_loading: bool,
}

/// What a comparison is of: the branch, both tips, and what's listed.
type Compared = (String, String, String, BranchView);

/// The branch place's state: what's shown of which branch.
#[derive(Default)]
pub struct BranchState {
    view: BranchView,
    method: MergeMethod,
    pub comparison: Option<Comparison>,
    /// The comparison being read.
    wanted: Option<Compared>,
    /// The place whose commit the history's scope doesn't reach, and its name.
    unreached: Option<(Place, String)>,
}

impl BranchState {
    #[cfg(test)]
    pub(crate) fn is_unreached(&self) -> bool {
        self.unreached.is_some()
    }

    /// Takes away the note that the place's commit isn't listed.
    pub fn clear_notice(&mut self) {
        self.unreached = None;
    }
}

impl MainWindow {
    /// The branch whose place shows, when it isn't the current one.
    fn other_branch<'a>(&self, s: &'a RepoSnapshot) -> Option<(String, &'a str, &'a str)> {
        let Place::Branch(reference) = &self.repo.place else { return None };
        let (name, tip) = s.branch_at(reference)?;
        let is_current = s.status.current_branch.as_ref().is_some_and(|c| *reference == format!("refs/heads/{c}"));
        (!is_current).then(|| (reference.clone(), name, tip))
    }

    /// The comparison whose commits are listed.
    pub(crate) fn listed_comparison(&self) -> Option<&Comparison> {
        let Place::Branch(reference) = &self.repo.place else { return None };
        self.repo.branch.comparison.as_ref().filter(|c| c.reference == *reference && c.view == self.repo.branch.view && c.view != BranchView::History)
    }

    /// The commits of the list History, a tag or a branch shows.
    pub(crate) fn listed_commits<'a>(&'a self, s: &'a RepoSnapshot) -> &'a [Commit] {
        match self.listed_comparison() {
            Some(comparison) => &comparison.commits,
            None if self.is_simple() => &self.repo.simple.commits,
            None => &s.commits,
        }
    }

    /// Opens a branch's place on its history.
    pub(crate) fn open_branch(&mut self, reference: &str) {
        self.repo.branch.view = BranchView::History;
        self.load_comparison();
        let Some((name, tip)) = self.repo.snapshot.as_ref().ok().and_then(|s| s.branch_at(reference)).map(|(n, t)| (n.to_string(), t.to_string())) else { return };
        self.reveal(&tip, &name);
    }

    /// Compares a branch with the current one, ready to bring it in with
    /// `method`.
    pub(crate) fn compare_branch(&mut self, reference: String, method: MergeMethod, cx: &mut Context<Self>) {
        self.repo.place = Place::Branch(reference);
        self.repo.branch.method = method;
        self.set_branch_view(BranchView::Ahead, cx);
    }

    fn set_branch_view(&mut self, view: BranchView, cx: &mut Context<Self>) {
        self.repo.branch.view = view;
        self.repo.branch.unreached = None;
        self.load_comparison();
        self.update_search();
        if view == BranchView::History {
            if let Place::Branch(reference) = self.repo.place.clone() {
                self.open_branch(&reference);
            }
        } else {
            self.repo.selected_commit = None;
            self.repo.chosen_commits.clear();
            self.repo.changeset = None;
            self.repo.diff.clear();
            if self.listed_comparison().is_some_and(|c| !c.commits.is_empty()) {
                self.select_commit(0);
            }
        }
        cx.notify();
    }

    /// Compares the place's branch again if either branch moved or another
    /// list is wanted.
    pub(crate) fn load_comparison(&mut self) {
        let Ok(s) = self.repo.snapshot.clone() else { return };
        let (Some((reference, _, theirs)), Some(_), Some(ours)) = (self.other_branch(&s), &s.status.current_branch, s.status.current_tip.clone()) else {
            self.repo.branch.comparison = None;
            self.repo.branch.wanted = None;
            self.repo.branch.view = BranchView::History;
            return;
        };
        let view = self.repo.branch.view;
        let wanted = (reference.clone(), ours.clone(), theirs.to_string(), view);
        self.repo.branch.comparison.take_if(|c| c.reference != reference);
        if let Some(c) = &self.repo.branch.comparison {
            if !c.is_loading && (&c.ours, c.theirs.as_str(), c.view) == (&ours, theirs, view) {
                self.repo.branch.wanted = None;
                return;
            }
        }
        if self.repo.branch.wanted.as_ref() == Some(&wanted) {
            return;
        }
        self.repo.branch.wanted = Some(wanted.clone());
        // The counts stay while the other list is read.
        if let Some(c) = self.repo.branch.comparison.as_mut().filter(|c| c.view != view) {
            c.view = view;
            c.is_loading = true;
            c.commits.clear();
            (c.graph, c.tracks) = s.comparison_graph(&[]);
        }
        let theirs = theirs.to_string();
        self.read(
            move |runtime, path| {
                let (ahead, behind) = espalier_git::ahead_behind(runtime, path, &ours, &theirs, &ExecOptions::default())?;
                let range = match view {
                    BranchView::History => None,
                    BranchView::Ahead => Some(format!("{ours}..{theirs}")).filter(|_| ahead > 0),
                    BranchView::Behind => Some(format!("{theirs}..{ours}")).filter(|_| behind > 0),
                };
                let commits = match range {
                    Some(range) => espalier_git::get_commits(runtime, path, Some(&range), None, None, &["--topo-order"])?,
                    None => Vec::new(),
                };
                Ok::<_, espalier_git::GitError>((ahead, behind, commits))
            },
            move |this, read, _| {
                if this.repo.branch.wanted.as_ref() == Some(&wanted) {
                    this.repo.branch.wanted = None;
                    this.take_comparison(wanted, read);
                }
            },
        );
    }

    /// Shows the comparison read, with the same commit selected where it's
    /// still listed.
    fn take_comparison(&mut self, (reference, ours, theirs, view): Compared, read: Result<(u32, u32, Vec<Commit>), espalier_git::GitError>) {
        let Ok(s) = self.repo.snapshot.clone() else { return };
        let selected = self.selected_sha();
        match read {
            Ok((ahead, behind, commits)) => {
                let (graph, tracks) = s.comparison_graph(&commits);
                let check = self.repo.branch.comparison.take().filter(|c| (&c.ours, &c.theirs) == (&ours, &theirs)).map_or(MergeCheck::Needed, |c| c.check);
                self.repo.branch.comparison = Some(Comparison { reference, theirs, ours, ahead, behind, view, commits, graph, tracks, check, is_loading: false });
            }
            Err(error) => {
                self.repo.branch.comparison = None;
                self.repo.branch.view = BranchView::History;
                self.fail(&error, None);
            }
        }
        if self.listed_comparison().is_some() {
            self.select_again(selected);
            self.update_search();
        }
    }

    /// Checks, off the main thread, whether the compared branch would merge
    /// cleanly, when its call to action shows and it isn't known yet.
    pub(crate) fn check_merge(&mut self, cx: &mut Context<Self>) {
        let (Some(runtime), path) = (self.runtime.clone(), self.repo.path.clone()) else { return };
        let Some(c) = self.repo.branch.comparison.as_mut().filter(|c| c.view == BranchView::Ahead && !c.is_loading && c.ahead > 0 && c.check == MergeCheck::Needed) else { return };
        c.check = MergeCheck::Checking;
        let pair = (c.ours.clone(), c.theirs.clone());
        let (ours, theirs) = pair.clone();
        let task = cx.background_executor().spawn(async move { mergeability(&runtime, &path, &ours, &theirs, &ExecOptions::default()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if let Some(c) = this.repo.branch.comparison.as_mut().filter(|c| (&c.ours, &c.theirs) == (&pair.0, &pair.1)) {
                    c.check = result.map_or(MergeCheck::Failed, MergeCheck::Done);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    // MARK: Focusing the history

    /// Selects `sha` in the history and scrolls to it, loading further back
    /// when it's older than what's shown. When the history's scope doesn't
    /// reach it, the list says so and offers every branch.
    pub(crate) fn reveal(&mut self, sha: &str, name: &str) {
        self.repo.branch.unreached = None;
        self.next_reveal_ticket();
        if self.is_simple() {
            return self.reveal_on_line(sha, name);
        }
        {
            let Ok(s) = &self.repo.snapshot else { return };
            if let Some(ix) = s.commits.iter().position(|c| c.sha == sha) {
                let row = s.graph.row_for_commit(ix);
                self.select_commit(ix);
                self.history_scroll.scroll_to_item(row, gpui::ScrollStrategy::Center);
                self.pulse = Some((sha.to_string(), std::time::Instant::now()));
                return self.settle_go_to_commit(true);
            }
            if !s.is_complete && self.repo.history_limit < REVEAL_LIMIT {
                let (revisions, sha, name, ticket) = (s.revisions.clone(), sha.to_string(), name.to_string(), self.next_reveal_ticket());
                return self.read(
                    move |runtime, path| (scope_reaches(runtime, path, &revisions, &sha), sha),
                    move |this, (is_reached, sha), _| {
                        if this.repo.simple.reveals != ticket {
                            return;
                        }
                        if is_reached {
                            this.reveal_further_back(&sha, &name);
                        } else {
                            this.not_reached(&name);
                        }
                    },
                );
            }
        }
        self.not_reached(name);
    }

    pub(crate) fn not_reached(&mut self, name: &str) {
        self.repo.branch.unreached = Some((self.repo.place.clone(), name.to_string()));
        self.settle_go_to_commit(false);
    }

    /// For a search for a commit to reveal; one begun later ends it.
    pub(crate) fn next_reveal_ticket(&mut self) -> u64 {
        self.repo.simple.reveals += 1;
        self.repo.simple.reveals
    }

    /// Loads more of the history at the next draw, then looks again.
    pub(crate) fn reveal_further_back(&mut self, sha: &str, name: &str) {
        self.repo.history_limit *= 4;
        self.repo.next_reveal = Some((sha.to_string(), name.to_string()));
    }

    pub(crate) fn follow_reveal(&mut self, cx: &mut Context<Self>) {
        if let Some((sha, name)) = self.repo.next_reveal.take() {
            self.reload_then(cx, move |this, _| this.reveal(&sha, &name));
        }
    }

    pub(crate) fn set_history_scope(&mut self, scope: HistoryScope, cx: &mut Context<Self>) {
        self.store.history_scope = scope;
        self.store.save();
        self.repo.history_limit = HISTORY_PAGE;
        self.reload_then(cx, |this, _| match this.repo.place.clone() {
            Place::Branch(reference) => this.open_branch(&reference),
            Place::Tag(name) => this.reveal_tag(&name),
            _ => {}
        });
        cx.notify();
    }

    /// "v1.0 isn't in the graph, which shows Local Branches.", with a button
    /// that shows every branch.
    pub(crate) fn unreached_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (_, name) = self.repo.branch.unreached.as_ref().filter(|(place, _)| *place == self.repo.place)?;
        if self.is_simple() {
            let head = self.repo.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone()).unwrap_or_else(|| "HEAD".into());
            let button = self
                .small_button("show-in-graph", "Show in Graph")
                .on_click(cx.listener(|this, _, _, cx| this.set_history_style(crate::simple::HistoryStyle::Graph, cx)));
            return Some(self.history_banner(Icon::Hidden, name, &format!(" isn\u{2019}t in {head}\u{2019}s history."), Some(button)));
        }
        let scope = self.store.history_scope;
        let button = (scope != HistoryScope::AllBranches).then(|| {
            self.small_button("show-all-branches", "Show All Branches").on_click(cx.listener(|this, _, _, cx| this.set_history_scope(HistoryScope::AllBranches, cx)))
        });
        Some(self.history_banner(Icon::Hidden, name, &format!(" isn\u{2019}t in the graph, which shows {}.", scope.title()), button))
    }

    /// A small quiet capsule: 12 in the quiet weight, 26 high.
    pub(crate) fn small_button(&self, id: &'static str, label: &str) -> gpui::Stateful<Div> {
        let t = &self.theme;
        sans(div(), t, 12.0, t.definition.quiet_button_weight)
            .id(id)
            .flex_shrink_0()
            .h(px(metrics::control::SMALL))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded_full()
            .cursor_pointer()
            .bg(t.col(t.definition.field))
            .button_wash(t.col(t.definition.hover))
            .child(label.to_string())
    }

    // MARK: The header

    /// The header of another branch's place; None for the current branch,
    /// whose place has History's own.
    pub(crate) fn branch_header(&self, s: &RepoSnapshot, cx: &mut Context<Self>) -> Option<Div> {
        let (_, name, _) = self.other_branch(s)?;
        let t = self.theme;
        let d = &t.definition;
        let current = s.status.current_branch.clone();
        let caption = current.map(|c| format!("compared with {c}"));
        // One line where the name and the segments fit, else two.
        let estimated = name.chars().count() as f32 * 8.6 + caption.as_ref().map_or(0., |c| c.chars().count() as f32 * 6.2) + 290.;
        let fits = estimated < metrics::columns::GRAPH_LIST.ideal - HEADER_PADDING * 2.;
        let label = div()
            .flex_1()
            .min_w_0()
            .h(px(t.definition.pane_header_height()))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(icon(Icon::Branch, 12., t.col(d.text3)))
            .child(sans(div().min_w_0().truncate(), &t, 15., 700).child(name.to_string()))
            .children(caption.map(|c| sans(div().flex_shrink(2.).min_w_0().truncate(), &t, 12., 400).text_color(t.col(d.text2)).child(c)));
        let segments = self.repo.branch.comparison.as_ref().map(|c| self.branch_segments(c.ahead, c.behind, !fits, cx));
        let mut header = div().flex_shrink_0().px(px(HEADER_PADDING)).flex().flex_col();
        header = if fits {
            header.child(div().flex().items_center().gap(px(10.)).child(label).children(segments))
        } else {
            header.child(div().flex().child(label)).children(segments.map(|s| div().pb(px(8.)).child(s)))
        };
        Some(header.children(self.merge_call_to_action(s, name, cx).map(|c| div().pb(px(12.)).child(c))))
    }

    fn branch_segments(&self, ahead: u32, behind: u32, fills: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let pill = crate::motion::Pill::new("branch-pill", t.col(d.segment_selection), card_shadow(&t));
        let mut control = div().h(px(metrics::control::REGULAR)).p(px(2.)).flex().gap(px(2.)).flex_shrink_0().rounded_full().bg(t.col(d.field));
        for (ix, (id, label, count, view)) in [
            ("branch-history", "History", None, BranchView::History),
            ("branch-ahead", "Ahead", Some(ahead), BranchView::Ahead),
            ("branch-behind", "Behind", Some(behind), BranchView::Behind),
        ].into_iter().enumerate() {
            let selected = self.repo.branch.view == view;
            control = control.child(
                sans(div(), &t, text_style::BODY, 600)
                    .id(id)
                    .px(px(if fills { 8. } else { 12. }))
                    .when(fills, |s| s.flex_1().justify_center())
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded_full()
                    .cursor_pointer()
                    .text_color(t.col(if selected { d.text } else { d.text2 }))
                    .when(selected, |s| s.child(pill.mark(ix)))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_branch_view(view, cx)))
                    .child(label)
                    .children(count.map(|n| {
                        sans(div(), &t, 12., 400).text_color(t.col(if n == 0 { d.text3 } else { d.text2 })).child(n.to_string())
                    })),
            );
        }
        div().relative().flex_shrink_0().rounded_full().bg(t.col(d.field)).child(pill).child(control.bg(gpui::transparent_black()))
    }

    /// The status line, what the chosen method would do, and its button.
    fn merge_call_to_action(&self, s: &RepoSnapshot, name: &str, cx: &mut Context<Self>) -> Option<Div> {
        let c = self.listed_comparison().filter(|c| c.view == BranchView::Ahead)?;
        let current = s.status.current_branch.as_deref()?;
        let t = self.theme;
        let d = &t.definition;
        let method = self.repo.branch.method;
        let count = if method == MergeMethod::Rebase { c.behind } else { c.ahead };
        let commits = if count == 1 { "commit" } else { "commits" };
        let (glyph, message, can_start) = match (method, c.check) {
            _ if count == 0 => (None, String::new(), false),
            (MergeMethod::Rebase, _) => (
                Some((Icon::StatusClean, d.add)),
                format!("This will update {current} by applying its {count} {commits} on top of {name}"),
                true,
            ),
            (_, MergeCheck::Needed | MergeCheck::Checking) => {
                let operation = if method == MergeMethod::Squash { "squash" } else { "merge" };
                (Some((Icon::Fetch, d.text3)), format!("Checking whether Git can {operation} automatically…"), true)
            }
            (_, MergeCheck::Failed) => (Some((Icon::StatusUnknown, d.text3)), "Couldn't check whether this merges cleanly".into(), true),
            (_, MergeCheck::Done(Mergeability::Clean)) => {
                (Some((Icon::StatusClean, d.add)), format!("This will merge {count} {commits} from {name} into {current}"), true)
            }
            (_, MergeCheck::Done(Mergeability::Conflicts(n))) => (
                Some((Icon::StatusWarning, self.theme.definition.modified)),
                format!("There will be {n} conflicted {} when merging {name} into {current}", if n == 1 { "file" } else { "files" }),
                true,
            ),
            (_, MergeCheck::Done(Mergeability::Unrelated)) => {
                (Some((Icon::StatusInvalid, d.delete)), "These branches have unrelated histories and can't be merged".into(), false)
            }
        };
        let options = |this: &Self| MergeMethod::ALL.map(|m| MenuEntry::choice(m.label(), m.description(), m == this.repo.branch.method, MenuAction::SetMergeMethod(m))).to_vec();
        let button = if can_start {
            // The split button: the method, a hairline, and its menu.
            let lip = crate::style::lip(&t, t.c(d.palette.prominent));
            let text = t.col(d.palette.prominent_text);
            let (reference, busy) = (c.reference.clone(), self.repo.busy.is_some());
            let name = name.to_string();
            sans(div(), &t, text_style::BODY, d.prominent_button_weight)
                .h(px(metrics::control::REGULAR))
                .flex_shrink_0()
                .flex()
                .items_center()
                .rounded_full()
                .bg(t.col(d.palette.prominent))
                .border_b(px(d.control_lip))
                .border_color(lip)
                .text_color(text)
                .when(busy, |b| b.opacity(0.45))
                .child(
                    div()
                        .id("start-merge")
                        .pl(px(14.))
                        .pr(px(9.))
                        .h_full()
                        .flex()
                        .items_center()
                        .rounded_l_full()
                        .cursor_pointer().filled_wash()
                        .on_click(cx.listener(move |this, _, _, cx| this.start_merge_method(&reference, name.clone(), cx)))
                        .child(method.label()),
                )
                .child(div().w(px(1.)).h(px(14.)).bg(text.opacity(0.3)))
                .child(
                    div()
                        .id("merge-options")
                        .px(px(9.))
                        .h_full()
                        .flex()
                        .items_center()
                        .rounded_r_full()
                        .cursor_pointer().filled_wash()
                        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| this.open_menu(event.position(), options(this), cx)))
                        .child(icon(Icon::ChevronDown, 11., text)),
                )
                .into_any_element()
        } else {
            self.small_button("merge-options", method.label())
                .h(px(metrics::control::REGULAR))
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| this.open_menu(event.position(), options(this), cx)))
                .child(icon(Icon::ChevronDown, 9., t.col(d.text3)))
                .into_any_element()
        };
        Some(
            div()
                .pl(px(12.))
                .pr(px(8.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(d.radii.card))
                .bg(t.col(d.quiet))
                .shadow(card_shadow(&t))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .gap(px(8.))
                        .children(glyph.map(|(g, color)| div().pt(px(2.)).child(icon(g, 14., t.col(color)))))
                        .child(sans(div().flex_1().min_w_0(), &t, 12., 400).text_color(t.col(d.text2)).child(message)),
                )
                .child(button),
        )
    }

    pub(crate) fn set_merge_method(&mut self, method: MergeMethod) {
        self.repo.branch.method = method;
    }

    fn start_merge_method(&mut self, reference: &str, name: String, cx: &mut Context<Self>) {
        if self.repo.busy.is_some() {
            return;
        }
        match self.repo.branch.method {
            MergeMethod::Rebase => self.request_rewrite(crate::rewriting::Rewrite::Rebase { reference: reference.to_string(), name }, false, cx),
            method => self.request_merge(name, method == MergeMethod::Squash, cx),
        }
    }

    /// What the list says when the comparison has no commits.
    pub(crate) fn empty_comparison(&self, s: &RepoSnapshot) -> Option<AnyElement> {
        let c = self.listed_comparison().filter(|c| !c.is_loading && c.commits.is_empty())?;
        let (name, _) = s.branch_at(&c.reference)?;
        let message = match c.view {
            BranchView::Behind => format!("The compared branch ({name}) is up to date with your branch"),
            _ => format!("Your branch is up to date with the compared branch ({name})"),
        };
        let t = &self.theme;
        Some(
            sans(div().flex_1().p(px(24.)).flex().justify_center().text_center(), t, 12., 400)
                .text_color(t.col(t.definition.text3))
                .child(message)
                .into_any_element(),
        )
    }

    // MARK: Menus

    /// A branch row's right-click menu (BranchContextMenu).
    pub(crate) fn branch_menu(&self, reference: &str) -> Vec<MenuEntry> {
        let Ok(s) = &self.repo.snapshot else { return Vec::new() };
        let Some((name, _)) = s.branch_at(reference) else { return Vec::new() };
        let is_remote = reference.starts_with("refs/remotes/");
        let idle = self.repo.busy.is_none() && s.in_progress.is_none();
        let current = s.status.current_branch.as_deref();
        let is_current = !is_remote && current == Some(name);
        let item = |label: String, action, enabled| if enabled { MenuEntry::item(label, action) } else { MenuEntry::disabled(label, action) };
        let reference = reference.to_string();
        let mut entries = vec![item("Check Out".into(), MenuAction::CheckOutBranch(reference.clone()), idle && !is_current)];
        entries.push(MenuEntry::item("Check Out in New Worktree…", MenuAction::NewWorktree { repository: None, branch: Some(reference.clone()) }));
        if let Some(current) = current.filter(|_| !is_current) {
            let compare = |method| MenuAction::CompareBranch(reference.clone(), method);
            entries.extend([
                MenuEntry::Separator,
                item(format!("Merge into {current}…"), compare(MergeMethod::Merge), idle),
                item(format!("Rebase {current} onto {name}…"), compare(MergeMethod::Rebase), idle),
                MenuEntry::item(format!("Compare with {current}"), compare(MergeMethod::Merge)),
            ]);
        }
        entries.extend([MenuEntry::Separator, MenuEntry::item("Copy Branch Name", MenuAction::Copy(name.to_string())), MenuEntry::Separator]);
        if !is_remote {
            entries.push(item("Rename…".into(), MenuAction::RenameBranch(name.to_string()), idle));
        }
        entries.push(item("Delete…".into(), MenuAction::DeleteBranch(reference), idle));
        entries
    }

    // MARK: Renaming and deleting

    pub(crate) fn open_rename_branch(&mut self, branch: String, window: &mut Window, cx: &mut Context<Self>) {
        let upstream = self.repo.snapshot.as_ref().ok().and_then(|s| s.branches.iter().find(|b| b.name == branch)).and_then(|b| b.upstream.clone());
        if let Some(name) = self.name_field("Branch name", window, cx) {
            name.update(cx, |field, cx| field.set_text(&branch, cx));
            self.repo.sheet = Some(Sheet::RenameBranch { name, old: branch, upstream: upstream.map(|u| u.trim_start_matches("refs/remotes/").to_string()) });
            cx.notify();
        }
    }

    pub(crate) fn rename_branch_now(&mut self, old: String, new: String, cx: &mut Context<Self>) {
        // The place and its pages follow the branch.
        let (before, after) = (Place::Branch(format!("refs/heads/{old}")), Place::Branch(format!("refs/heads/{new}")));
        let renamed = (old.clone(), new.clone());
        self.run(format!("Renaming {old}"), cx, move |rt, path, opts| rename_branch(rt, path, &old, &new, opts), move |this, result| match result {
            Ok(()) => {
                if this.repo.place == before {
                    this.repo.place = after;
                }
                // A rewritten branch keeps its force push.
                if let Some(record) = this.store.record_mut(&this.repo.path.clone()) {
                    if let Some(tip) = record.rewritten.remove(&renamed.0) {
                        record.rewritten.insert(renamed.1, tip);
                        this.store.save();
                    }
                }
            }
            Err(error) => this.fail(&error, None),
        });
    }

    pub(crate) fn request_delete_branch(&mut self, reference: String, cx: &mut Context<Self>) {
        let Ok(s) = self.repo.snapshot.clone() else { return };
        let Some((name, _)) = s.branch_at(&reference) else { return };
        let name = name.to_string();
        let (title, message, action) = if reference.starts_with("refs/remotes/") {
            let (remote, branch) = split_upstream(&name, &s.remotes);
            (
                "Delete Remote Branch?",
                format!("Delete the remote branch {name}?\n\nThis can't be undone. The branch doesn't exist on this PC, and deleting it may affect others working on it."),
                Confirmed::DeleteRemoteBranch { remote, branch },
            )
        } else {
            let branch = s.branches.iter().find(|b| b.name == name);
            // Its upstream, when that's a remote's and still there.
            let upstream = branch
                .filter(|b| !b.is_gone)
                .and_then(|b| b.upstream.as_deref()?.strip_prefix("refs/remotes/"))
                .map(|u| split_upstream(u, &s.remotes));
            let mut message = format!("Delete the branch {name}?\n\nThis can't be undone.");
            if upstream.is_some() {
                message += "\n\nThe branch also exists on the remote.";
            }
            ("Delete Branch?", message, Confirmed::DeleteBranch { name, upstream, include_upstream: false })
        };
        self.ask(crate::branches::Question { title: title.into(), message, button: "Delete".into(), action }, cx);
    }

    /// Where HEAD goes before the current branch is deleted: the default
    /// branch, or when that's the one, the branch checked out before it.
    pub(crate) fn branch_after_deleting(s: &Rc<RepoSnapshot>, name: &str) -> Option<CheckoutTarget> {
        let default = s.default_ref.as_deref().and_then(|r| s.checkout_target(r)).filter(|t| t.local_name() != name);
        default.or_else(|| {
            let recent = s.recent.iter().find(|r| *r != name && s.branches.iter().any(|b| b.name == **r))?;
            Some(CheckoutTarget::Local(recent.clone()))
        })
    }

    pub(crate) fn delete_branch_now(&mut self, name: String, upstream: Option<(String, String)>, cx: &mut Context<Self>) {
        let Ok(s) = self.repo.snapshot.clone() else { return };
        let mut leave_for = None;
        if s.status.current_branch.as_deref() == Some(name.as_str()) {
            leave_for = Self::branch_after_deleting(&s, &name);
            if leave_for.is_none() {
                self.repo.notice = Some(Notice::error("You can't delete a repository's only branch.".into()));
                return;
            }
        }
        let place = Place::Branch(format!("refs/heads/{name}"));
        self.run(
            format!("Deleting {name}"),
            cx,
            move |rt, path, opts| {
                let upstream = upstream.as_ref().map(|(r, b)| (r.as_str(), b.as_str()));
                delete_branch(rt, path, &name, leave_for.as_ref(), upstream, opts)
            },
            move |this, result| this.did_delete(result, place),
        );
    }

    pub(crate) fn delete_remote_branch_now(&mut self, remote: String, branch: String, cx: &mut Context<Self>) {
        let place = Place::Branch(format!("refs/remotes/{remote}/{branch}"));
        self.run(
            format!("Deleting {remote}/{branch}"),
            cx,
            move |rt, path, opts| delete_remote_branch(rt, path, &remote, &branch, opts),
            move |this, result| this.did_delete(result, place),
        );
    }

    fn did_delete(&mut self, result: Result<(), espalier_git::GitError>, place: Place) {
        match result {
            Ok(()) if self.repo.place == place => self.repo.place = Place::History,
            Ok(()) => {}
            Err(error) => self.fail(&error, None),
        }
    }

    /// Keeps the branch's place after the repository was read again, or
    /// leaves it for History when the branch is gone.
    pub(crate) fn reconcile_branch(&mut self) {
        let Place::Branch(reference) = &self.repo.place else { return };
        if self.repo.snapshot.as_ref().is_ok_and(|s| s.branch_at(reference).is_none()) {
            self.repo.place = Place::History;
            self.repo.branch.comparison = None;
        } else {
            self.load_comparison();
        }
    }
}

/// GitHub refuses longer tag names, in UTF-16 units.
const MAX_TAG_NAME_LENGTH: usize = 245;

/// What a typed tag name becomes, and why it can't be used
/// (TagOperations.swift's tagNameError).
pub fn validate_tag_name(text: &str, branches: &[&str], tags: &[&str]) -> (String, Option<String>) {
    let name = espalier_git::sanitized_ref_name(text);
    if name.is_empty() {
        return (name, (!text.is_empty()).then(|| format!("{text} is not a valid name.")));
    }
    let problem = if name.encode_utf16().count() > MAX_TAG_NAME_LENGTH {
        Some(format!("The tag name cannot be longer than {MAX_TAG_NAME_LENGTH} characters"))
    } else if branches.contains(&name.as_str()) {
        Some(format!("A branch named {name} already exists"))
    } else {
        espalier_git::ref_name_conflict(&name, tags.iter().copied()).map(|conflict| {
            let existing = conflict.existing;
            if conflict.is_same_name { format!("A tag named {existing} already exists") } else { format!("A tag named {existing} already exists, so {name} can't be used") }
        })
    };
    (name, problem)
}

/// What a typed branch name becomes, and what to say about it: errors
/// refuse it (BranchNameValidation).
pub fn validate_branch_name(text: &str, s: &RepoSnapshot, renaming: Option<&str>) -> (String, Vec<(bool, String)>) {
    let name = espalier_git::sanitized_ref_name(text);
    let mut messages = Vec::new();
    if text.is_empty() {
        return (name, messages);
    }
    if name.is_empty() {
        messages.push((true, format!("{text} is not a valid name.")));
        return (name, messages);
    }
    if text != name {
        messages.push((false, format!("Will be {} as {name}.", if renaming.is_some() { "saved" } else { "created" })));
    }
    if renaming == Some(name.as_str()) {
        return (name, messages);
    }
    if s.remote_branches.iter().any(|(r, _)| *r == name) {
        messages.push((true, format!("A branch named {name} already exists.")));
        return (name, messages);
    }
    let others = s.branches.iter().map(|b| b.name.as_str()).filter(|n| Some(*n) != renaming);
    if let Some(conflict) = espalier_git::ref_name_conflict(&name, others) {
        let existing = conflict.existing;
        messages.push((
            true,
            if conflict.is_same_name {
                format!("A branch named {existing} already exists.")
            } else {
                format!("A branch named {existing} already exists, so {name} can't be used.")
            },
        ));
    } else if s.tags.iter().any(|(tag, _)| *tag == name) {
        messages.push((true, format!("A tag named {name} already exists.")));
    } else if renaming.is_none() && s.remote_branches.iter().any(|(r, _)| split_upstream(r, &s.remotes).1 == name) {
        messages.push((false, format!("A branch named {name} already exists on the remote.")));
    }
    (name, messages)
}

/// Whether `sha` is among the commits of `revisions` or before them.
fn scope_reaches(runtime: &espalier_git::GitRuntime, path: &std::path::Path, revisions: &[String], sha: &str) -> bool {
    let mut args = vec!["rev-list", "--max-count=1", sha, "--not"];
    args.extend(revisions.iter().map(String::as_str));
    args.push("--");
    runtime.git(&args, path, "scopeReaches", &ExecOptions::default()).is_ok_and(|o| o.stdout_text().trim().is_empty())
}
