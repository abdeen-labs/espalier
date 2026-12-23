// History's simple list (SimpleHistory, SimpleHistoryList): one branch's
// commits following first parents, newest first, so a merged branch is one
// row. A merge expands to the commits it brought in. The line has the
// branch's color down to where the branch started, then its base's.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use espalier_core::merge_summary::MergeSummary;
use espalier_git::{get_commits_with_file_counts, Commit, ExecOptions, GitError, GitRuntime};
use espalier_theme::{metrics, text_style, Dynamic};
use gpui::{div, prelude::*, px, AnyElement, Context, Div};

use crate::branches::Notice;
use crate::formatting::{count, short_time};
use crate::graph_view::{self, Rail, RailNode};
use crate::icons::{icon, Icon};
use crate::repo::RepoSnapshot;
use crate::searching::SEARCH_DIMMING;
use crate::style::{card_shadow, hsla, sans, ThemeExt};
use crate::views::{Capsule, MainWindow, Place};

/// How History shows its commits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HistoryStyle {
    #[default]
    Simple,
    Graph,
}

/// Which commits to read for the simple list.
#[derive(Clone, Debug, Default)]
pub struct LineRequest {
    /// The branch shown instead of the current one, by its full ref.
    pub branch: Option<String>,
    pub head: Option<String>,
    /// The branch this one started from: the default branch.
    pub base: Option<Base>,
    pub unpushed: Unpushed,
    pub limit: usize,
}

#[derive(Clone, Debug)]
pub struct Base {
    pub name: String,
    pub is_remote: bool,
    pub tip: String,
}

/// What a commit must be missing from to count as not pushed.
#[derive(Clone, Debug, Default)]
pub enum Unpushed {
    #[default]
    Never,
    Upstream(String),
    Remotes,
}

impl Unpushed {
    fn args(&self) -> Option<Vec<String>> {
        match self {
            Self::Never => None,
            Self::Upstream(sha) => Some(vec![format!("^{sha}")]),
            Self::Remotes => Some(vec!["--not".into(), "--remotes".into()]),
        }
    }
}

/// A branch's first-parent history.
#[derive(Clone, Debug)]
pub struct Line {
    pub branch: Option<String>,
    head: Option<String>,
    base: Option<Base>,
    unpushed: Unpushed,
    /// The commits, and how many files each changed.
    commits: Vec<(Commit, usize)>,
    pub is_complete: bool,
    unpushed_count: usize,
    /// Commits the base has that the branch doesn't.
    behind: usize,
    /// The first row that is the base's too.
    start: Option<usize>,
}

impl Line {
    pub fn len(&self) -> usize {
        self.commits.len()
    }

    pub fn load(runtime: &GitRuntime, path: &Path, request: LineRequest) -> Result<Self, GitError> {
        let LineRequest { branch, head, base, unpushed, limit } = request;
        let mut line = Self { branch, head: head.clone(), base, unpushed, commits: Vec::new(), is_complete: true, unpushed_count: 0, behind: 0, start: None };
        let Some(head) = head else { return Ok(line) };
        let not_head = format!("^{head}");
        let (commits, not_pushed, base) = std::thread::scope(|scope| {
            let commits = scope.spawn(|| get_commits_with_file_counts(runtime, path, &[&head], Some(limit), &["--first-parent"]));
            let not_pushed = scope.spawn(|| {
                let args = line.unpushed.args()?;
                count_commits(runtime, path, &["--first-parent", &head], &args)
            });
            let base = line.base.as_ref().map(|base| {
                let not_base = [format!("^{}", base.tip)];
                let own = scope.spawn({
                    let head = &head;
                    move || count_commits(runtime, path, &["--first-parent", head], &not_base)
                });
                let behind = scope.spawn(|| count_commits(runtime, path, &[&base.tip, &not_head], &[]));
                let options = ExecOptions { success_exit_codes: vec![0, 1], ..Default::default() };
                let related = runtime.git(&["merge-base", &head, &base.tip], path, "getMergeBase", &options).is_ok_and(|o| o.exit_code == 0);
                (join(own), join(behind), related)
            });
            (join(commits), join(not_pushed), base)
        });
        line.commits = commits?;
        // A root commit, or a shallow clone's last, ends the line.
        line.is_complete = line.commits.len() < limit || line.commits.last().is_none_or(|(c, _)| c.parent_shas.is_empty());
        line.unpushed_count = not_pushed.unwrap_or(0);
        if let Some((own, behind, true)) = base {
            line.start = own;
            line.behind = behind.unwrap_or(0);
        }
        Ok(line)
    }
}

fn join<T>(handle: std::thread::ScopedJoinHandle<'_, T>) -> T {
    handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn count_commits(runtime: &GitRuntime, path: &Path, revisions: &[&str], more: &[String]) -> Option<usize> {
    let mut args = vec!["rev-list", "--count"];
    args.extend(revisions);
    args.extend(more.iter().map(String::as_str));
    args.push("--");
    runtime.git(&args, path, "countCommits", &ExecOptions::default()).ok()?.stdout_text().trim().parse().ok()
}

/// The commits a merge brought in.
#[derive(Clone, Debug)]
pub struct Merged {
    commits: Vec<(Commit, usize)>,
    unpushed: HashSet<String>,
}

impl Merged {
    fn load(runtime: &GitRuntime, path: &Path, merge: &Commit, unpushed: &Unpushed, merge_is_unpushed: bool) -> Result<Self, GitError> {
        let Some((first, others)) = merge.parent_shas.split_first() else { return Ok(Self { commits: Vec::new(), unpushed: HashSet::new() }) };
        let not_first = format!("^{first}");
        let mut revisions: Vec<&str> = others.iter().map(String::as_str).collect();
        revisions.push(&not_first);
        let commits = get_commits_with_file_counts(runtime, path, &revisions, None, &["--topo-order"])?;
        let not_pushed = unpushed.args().filter(|_| merge_is_unpushed).and_then(|more| {
            let mut args = vec!["rev-list"];
            args.extend(&revisions);
            args.extend(more.iter().map(String::as_str));
            args.push("--");
            runtime.git(&args, path, "listUnpushedCommits", &ExecOptions::default()).ok()
        });
        let unpushed = not_pushed.map(|o| o.stdout_text().lines().map(str::to_string).collect()).unwrap_or_default();
        Ok(Self { commits, unpushed })
    }
}

enum Expansion {
    Loading,
    Open(Arc<Merged>),
    /// Collapsed again, its commits kept.
    Closed(Arc<Merged>),
}

/// What a row of the list is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Row {
    /// Its place on the line; a merged commit's is its merge's.
    pub(crate) line: usize,
    files: usize,
    is_unpushed: bool,
    /// A commit of an expanded merge, and whether it's the last.
    pub(crate) merged: Option<bool>,
}

/// The list: the line, with the expanded merges' commits under them.
#[derive(Default)]
pub struct SimpleState {
    pub line: Option<Arc<Line>>,
    expansions: HashMap<String, Expansion>,
    pub commits: Vec<Commit>,
    pub(crate) rows: Vec<Row>,
}

impl SimpleState {
    fn rebuild(&mut self) {
        self.commits.clear();
        self.rows.clear();
        let Some(line) = &self.line else { return };
        for (at, (commit, files)) in line.commits.iter().enumerate() {
            let is_unpushed = at < line.unpushed_count;
            self.commits.push(commit.clone());
            self.rows.push(Row { line: at, files: *files, is_unpushed, merged: None });
            if let Some(Expansion::Open(merged)) = self.expansions.get(&commit.sha) {
                for (ix, (commit, files)) in merged.commits.iter().enumerate() {
                    let is_unpushed = is_unpushed && merged.unpushed.contains(&commit.sha);
                    self.commits.push(commit.clone());
                    self.rows.push(Row { line: at, files: *files, is_unpushed, merged: Some(ix + 1 == merged.commits.len()) });
                }
            }
        }
    }

    fn is_open(&self, sha: &str) -> bool {
        matches!(self.expansions.get(sha), Some(Expansion::Open(_)))
    }
}

/// The list's rows: two lines, taller than a graph row.
pub fn row_height() -> f32 {
    54.
}

impl MainWindow {
    /// Whether the list shows the simple style: a comparison never does.
    pub(crate) fn is_simple(&self) -> bool {
        self.store.history_style == HistoryStyle::Simple && self.listed_comparison().is_none()
    }

    /// The list row of the first commit: under the uncommitted changes'.
    pub(crate) fn first_commit_row(&self) -> usize {
        usize::from(self.listed_comparison().is_none() && !self.is_simple())
    }

    /// The other branch the history is about.
    pub(crate) fn shown_branch(&self) -> Option<String> {
        if self.store.history_style == HistoryStyle::Graph {
            return None;
        }
        let Place::Branch(reference) = &self.place else { return None };
        let s = self.snapshot.as_ref().ok()?;
        let current = s.status.current_branch.as_ref().map(|b| format!("refs/heads/{b}"));
        (current.as_ref() != Some(reference) && s.branch_at(reference).is_some()).then(|| reference.clone())
    }

    /// Takes the line a read of the repository brought.
    pub(crate) fn take_line(&mut self) {
        let line = self.snapshot.as_ref().ok().and_then(|s| s.line.clone());
        self.simple.line = line;
        if let Some(line) = &self.simple.line {
            let listed: HashSet<&str> = line.commits.iter().map(|(c, _)| c.sha.as_str()).collect();
            self.simple.expansions.retain(|sha, _| listed.contains(sha.as_str()));
        }
        self.simple.rebuild();
        self.follow_shown_branch();
    }

    /// Reads the shown branch's line when the list has another's. Returns
    /// whether it did.
    fn follow_shown_branch(&mut self) -> bool {
        let shown = self.shown_branch();
        if self.store.history_style == HistoryStyle::Graph || self.simple.line.as_ref().is_some_and(|l| l.branch == shown) {
            return false;
        }
        let (Some(runtime), Ok(s)) = (self.runtime.clone(), self.snapshot.clone()) else { return false };
        match Line::load(&runtime, &self.path, s.line_request(shown, self.history_limit)) {
            Ok(line) => self.simple.line = Some(Arc::new(line)),
            Err(error) => {
                self.notice = Some(Notice::error(error.to_string()));
                return false;
            }
        }
        self.simple.rebuild();
        true
    }

    /// After the place changed: its branch's line, with the same commit
    /// selected where it's listed.
    pub(crate) fn sync_line(&mut self) {
        let selected = self.selected_sha();
        if self.follow_shown_branch() {
            self.select_again(selected);
        }
    }

    pub(crate) fn selected_sha(&self) -> Option<String> {
        let s = self.snapshot.as_ref().ok()?;
        Some(self.listed_commits(s).get(self.selected_commit?)?.sha.clone())
    }

    /// Selects a commit where the list has it now, else the first.
    pub(crate) fn select_again(&mut self, sha: Option<String>) {
        if sha.is_none() && self.is_working_copy_selected && self.first_commit_row() == 1 {
            return;
        }
        self.is_working_copy_selected = false;
        let Ok(s) = &self.snapshot else { return };
        let commits = self.listed_commits(s);
        match sha.and_then(|sha| commits.iter().position(|c| c.sha == sha)) {
            // A commit never changes, so its files and diff stay.
            Some(ix) if self.changeset.is_some() || !self.chosen_commits.is_empty() => {
                self.selected_commit = Some(ix);
                self.keep_chosen_commits();
            }
            ix if !commits.is_empty() => self.select_commit(ix.unwrap_or(0)),
            _ => {
                self.selected_commit = None;
                self.chosen_commits.clear();
                self.changeset = None;
            }
        }
    }

    pub(crate) fn set_history_style(&mut self, style: HistoryStyle, cx: &mut Context<Self>) {
        if self.store.history_style == style {
            return;
        }
        let selected = self.selected_sha();
        self.store.history_style = style;
        self.store.save();
        self.branch.clear_notice();
        self.follow_shown_branch();
        // What was selected, else the place's own commit.
        let listed = self.snapshot.as_ref().is_ok_and(|s| self.listed_commits(s).iter().any(|c| Some(&c.sha) == selected.as_ref()));
        match self.place.clone() {
            Place::Tag(name) if !listed => self.reveal_tag(&name),
            Place::Branch(reference) if !listed => self.open_branch(&reference),
            _ => self.select_again(selected),
        }
        if let Some(ix) = self.selected_commit {
            self.history_scroll.scroll_to_item(ix + self.first_commit_row(), gpui::ScrollStrategy::Center);
        }
        self.update_search();
        cx.notify();
    }

    /// Selects `sha` in the simple list, loading further back or opening
    /// the merge that brought it in. False when the branch doesn't have it.
    pub(crate) fn reveal_on_line(&mut self, sha: &str) -> bool {
        self.sync_line();
        loop {
            if let Some(ix) = self.simple.commits.iter().position(|c| c.sha == sha) {
                self.select_commit(ix);
                self.history_scroll.scroll_to_item(ix, gpui::ScrollStrategy::Center);
                return true;
            }
            let (Some(line), Some(runtime)) = (self.simple.line.clone(), self.runtime.clone()) else { return false };
            let Some(head) = &line.head else { return false };
            // The oldest commit of the line that has `sha` brought it in.
            let args = ["rev-list", "--ancestry-path", &format!("{sha}..{head}"), "--"];
            let Ok(output) = runtime.git(&args, &self.path, "findOnLine", &ExecOptions::default()) else { return false };
            let text = output.stdout_text();
            let newer: HashSet<&str> = text.lines().collect();
            let Some(at) = line.commits.iter().rposition(|(c, _)| newer.contains(c.sha.as_str())) else { return false };
            if at + 1 == line.len() && !line.is_complete {
                self.history_limit *= 4;
                self.reload();
                if self.simple.line.as_ref().is_none_or(|l| l.len() <= line.len()) {
                    return false;
                }
                continue;
            }
            let merge = line.commits[at].0.clone();
            if self.simple.is_open(&merge.sha) {
                return false;
            }
            let Ok(merged) = Merged::load(&runtime, &self.path, &merge, &line.unpushed, at < line.unpushed_count) else { return false };
            self.simple.expansions.insert(merge.sha, Expansion::Open(Arc::new(merged)));
            self.simple.rebuild();
        }
    }

    /// Opens or closes a merge's commits.
    fn toggle_merge(&mut self, ix: usize, cx: &mut Context<Self>) {
        let (Some(merge), Some(row)) = (self.simple.commits.get(ix).cloned(), self.simple.rows.get(ix)) else { return };
        let is_unpushed = row.is_unpushed;
        match self.simple.expansions.remove(&merge.sha) {
            Some(Expansion::Open(merged)) => self.set_expansion(merge.sha, Expansion::Closed(merged)),
            Some(Expansion::Closed(merged)) => self.set_expansion(merge.sha, Expansion::Open(merged)),
            // Clicked while it loads: it stays closed.
            Some(Expansion::Loading) => {}
            None => {
                let (Some(runtime), Some(line)) = (self.runtime.clone(), self.simple.line.clone()) else { return };
                let (path, unpushed) = (self.path.clone(), line.unpushed.clone());
                let sha = merge.sha.clone();
                self.simple.expansions.insert(sha.clone(), Expansion::Loading);
                let task = cx.background_executor().spawn(async move { Merged::load(&runtime, &path, &merge, &unpushed, is_unpushed) });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    this.update(cx, |this, cx| {
                        if !matches!(this.simple.expansions.get(&sha), Some(Expansion::Loading)) {
                            return;
                        }
                        match result {
                            Ok(merged) => this.set_expansion(sha, Expansion::Open(Arc::new(merged))),
                            Err(error) => {
                                this.simple.expansions.remove(&sha);
                                this.notice = Some(Notice::error(error.to_string()));
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// Opens or closes the selected merge, as Right and Left do.
    pub(crate) fn expand_selected_merge(&mut self, opens: bool, cx: &mut Context<Self>) {
        let Some(ix) = self.selected_commit else { return };
        let (Some(row), Some(commit)) = (self.simple.rows.get(ix), self.simple.commits.get(ix)) else { return };
        if row.merged.is_none() && commit.is_merge_commit() && self.simple.is_open(&commit.sha) != opens {
            self.toggle_merge(ix, cx);
        }
    }

    /// Changes a merge's rows, keeping the selection on its commit, or on
    /// the merge when its commit goes.
    fn set_expansion(&mut self, merge: String, expansion: Expansion) {
        let selected = self.selected_sha();
        self.simple.expansions.insert(merge.clone(), expansion);
        self.simple.rebuild();
        if self.is_simple() {
            let position = |sha: &str| self.simple.commits.iter().position(|c| c.sha == sha);
            match selected.as_deref() {
                None => {}
                Some(sha) => match position(sha) {
                    Some(ix) => {
                        self.selected_commit = Some(ix);
                        self.keep_chosen_commits();
                    }
                    None => {
                        if let Some(ix) = position(&merge) {
                            self.select_commit(ix);
                        }
                    }
                },
            }
        }
        self.update_search();
    }

    // MARK: Drawing

    fn line_color(&self, s: &RepoSnapshot, line: &Line, row: usize) -> Dynamic {
        let colors = &s.branch_colors;
        if let (Some(base), Some(start)) = (&line.base, line.start) {
            if row >= start {
                return colors.color_of(&base.name, base.is_remote, &s.remotes);
            }
        }
        self.tip_color(s, line)
    }

    /// The shown branch's own color.
    fn tip_color(&self, s: &RepoSnapshot, line: &Line) -> Dynamic {
        let colors = &s.branch_colors;
        match (&line.branch, &s.status.current_branch) {
            (Some(reference), _) => match reference.strip_prefix("refs/remotes/") {
                Some(name) => colors.color_of(name, true, &s.remotes),
                None => colors.color_of(reference.trim_start_matches("refs/heads/"), false, &s.remotes),
            },
            (None, Some(name)) => colors.color_for_branch(name).unwrap_or(colors.accent()),
            (None, None) => colors.accent(),
        }
    }

    fn rail(&self, s: &RepoSnapshot, line: &Line, ix: usize) -> Rail {
        let row = self.simple.rows[ix];
        let at = |row: usize| self.line_color(s, line, row);
        let merge = &line.commits[row.line].0;
        let merge_color = || {
            let summary = MergeSummary::new(&merge.summary);
            let (branch, is_pull_request) = summary.map_or((None, false), |m| (m.branch, m.pull_request.is_some()));
            s.branch_colors.color_for_merged_branch(branch.as_deref(), is_pull_request, &merge.sha, &s.remotes)
        };
        if let Some(is_last) = row.merged {
            let color = merge_color();
            return Rail { node: RailNode::Merged, node_color: color, top: Some(at(row.line)), bottom: Some(at(row.line)), stub: None, side: Some((color, is_last)) };
        }
        let is_merge = merge.is_merge_commit();
        let is_head = s.status.current_tip.as_deref() == Some(merge.sha.as_str());
        let is_last = line.is_complete && row.line + 1 == line.len();
        let has_rows = self.simple.rows.get(ix + 1).is_some_and(|next| next.merged.is_some());
        Rail {
            node: if is_head { RailNode::Head } else if is_merge { RailNode::Merge } else { RailNode::Commit },
            // The branch's own tip has its color even where the line is
            // already its base's.
            node_color: if row.line == 0 { self.tip_color(s, line) } else { at(row.line) },
            top: row.line.checked_sub(1).map(at),
            bottom: (!is_last).then(|| at(row.line)),
            stub: is_merge.then(|| (merge_color(), !has_rows)),
            side: None,
        }
    }

    pub(crate) fn simple_row(&self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.snapshot.as_ref().ok()?;
        let line = self.simple.line.clone()?;
        let (c, row) = (self.simple.commits.get(ix)?, *self.simple.rows.get(ix)?);
        let t = &self.theme;
        let d = &t.definition;
        let opacity = if self.search.dims(ix) { SEARCH_DIMMING } else { 1. };
        let is_merge = row.merged.is_none() && c.is_merge_commit();
        let selected = self.is_commit_chosen(ix, &c.sha);
        let height = row_height();
        let base = t.c(d.background);
        let background = if selected { t.c(d.selection).over(base) } else { base };
        let avatar_size = crate::views::history_avatar(t);

        let picture = if is_merge {
            div()
                .size(px(avatar_size))
                .flex_shrink_0()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(t.col(d.field))
                .child(icon(Icon::Merge, 12., t.col(d.text2)))
        } else {
            self.avatar(&c.author.name, &c.author.email, avatar_size)
        };

        let is_head = s.status.current_tip.as_deref() == Some(c.sha.as_str());
        let weight = crate::views::commit_title_weight(t, is_head);
        let title = sans(div().min_w_0().truncate(), t, text_style::BODY, weight);
        let merged = is_merge.then(|| MergeSummary::new(&c.summary)).flatten();
        let title = match merged {
            Some(m) => {
                let label = m.pull_request.map_or("Merged".to_string(), |n| format!("Merged #{n}"));
                let split = label.len();
                let text = m.branch.map_or(label.clone(), |b| format!("{label} {b}"));
                let faint = gpui::HighlightStyle { color: Some(t.col(d.text3)), ..Default::default() };
                let end = text.len();
                title.child(gpui::StyledText::new(text).with_highlights((end > split).then_some((split..end, faint))))
            }
            None if c.summary.is_empty() => title.text_color(t.col(d.text3)).child("Empty commit message"),
            None => title.child(espalier_core::rich_text::emojified(&c.summary)),
        };
        let files = if row.files == 1 { "1 file".to_string() } else { format!("{} files", count(row.files)) };
        let meta = if c.author.name.is_empty() { files } else { format!("{} \u{b7} {files}", c.author.name) };
        let text = div()
            .flex_1()
            .min_w_0()
            .opacity(opacity)
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .children(c.tags.iter().take(2).map(|tag| self.capsule(&Capsule::Tag(tag.clone())).flex_shrink_0()))
                    .children((c.tags.len() > 2).then(|| sans(div().flex_shrink_0(), t, 11., 500).text_color(t.col(d.text2)).child(format!("+{}", c.tags.len() - 2))))
                    .child(title)
                    .children(row.is_unpushed.then(|| div().flex_shrink_0().child(icon(Icon::ArrowUp, crate::views::UNPUSHED_GLYPH_SIZE, t.col(d.palette.accent))))),
            )
            .child(sans(div().min_w_0().truncate(), t, 12., 400).text_color(t.col(d.text3)).child(meta));

        // The chevron's column stays for a merge's commits, so their times
        // line up with it.
        let disclosure = (is_merge || row.merged.is_some()).then(|| {
            let column = div().w(px(14.)).flex_shrink_0().flex().justify_center();
            if !is_merge {
                return column.into_any_element();
            }
            let glyph = match self.simple.expansions.get(&c.sha) {
                Some(Expansion::Open(_)) => Icon::ChevronDown,
                Some(Expansion::Loading) => Icon::Busy,
                _ => Icon::ChevronRight,
            };
            column
                .id(("disclosure", ix))
                // Easier to hit than its column is wide.
                .w(px(28.))
                .mx(px(-7.))
                .h_full()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_merge(ix, cx);
                }))
                .child(icon(glyph, 12., t.col(d.text3)).opacity(opacity))
                .into_any_element()
        });

        let drag = self.commit_drag(c);
        Some(
            div()
                .id(("simple-commit", ix))
                .relative()
                .h(px(height))
                .w_full()
                .pr(px(metrics::graph::TRAILING_PADDING))
                .flex()
                .items_center()
                .gap(px(metrics::graph::SPACING))
                .rounded(px(d.radii.row))
                .when(selected, |r| r.bg(t.col(d.selection)))
                .when(!selected, |r| r.hover(|s| s.bg(t.col(d.hover))))
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    this.click_commit(ix, crate::selecting::held(event.modifiers()));
                    if is_merge && event.click_count() == 2 {
                        this.toggle_merge(ix, cx);
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        let entries = this.right_click_commit(ix);
                        this.open_menu(event.position, entries, cx);
                    }),
                )
                .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                .child(div().flex_shrink_0().child(graph_view::rail_cell(t, self.rail(s, &line, ix), height, background, opacity)))
                .child(picture.opacity(opacity).when(row.merged.is_some(), |p| p.ml(px(6.))))
                .child(text)
                .child(sans(div().flex_shrink_0().opacity(opacity), t, 12., 400).text_color(t.col(d.text3)).child(short_time(c.author.seconds)))
                .children(disclosure)
                .when(cx.has_active_drag(), |r| r.child(self.drop_zones(ix, height, cx)))
                .children(self.insertion_line(ix, self.simple.commits.len()))
                .into_any_element(),
        )
    }

    /// Simple and Graph, and in Simple the branch's name.
    pub(crate) fn style_segments(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let mut control = div().h(px(metrics::control::REGULAR)).p(px(2.)).flex().flex_shrink_0().rounded_full().bg(t.col(d.field));
        for (id, label, glyph, style) in [
            ("simple-style", "Simple", Icon::SimpleList, HistoryStyle::Simple),
            ("graph-style", "Graph", Icon::Graph, HistoryStyle::Graph),
        ] {
            let selected = self.store.history_style == style;
            let color = t.col(if selected { d.text } else { d.text2 });
            control = control.child(
                sans(div(), &t, text_style::BODY, 600)
                    .id(id)
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded_full()
                    .cursor_pointer()
                    .text_color(color)
                    .when(selected, |s| s.bg(t.col(d.segment_selection)).shadow(card_shadow(&t)))
                    .tooltip(crate::tooltip::tooltip(&t, "Show the current branch simply, or every branch as a graph"))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_history_style(style, cx)))
                    .child(icon(glyph, 13., color))
                    .child(label),
            );
        }
        control
    }

    pub(crate) fn branch_name_label(&self, name: &str) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let (size, weight) = if d.is_frost() { (text_style::BODY, 600) } else { (15., 700) };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(icon(Icon::Branch, 12., t.col(d.text3)))
            .child(sans(div().min_w_0().truncate(), t, size, weight).child(name.to_string()))
    }

    /// "main has 3 new commits since this branch started.", with Update.
    pub(crate) fn base_banner(&self, s: &RepoSnapshot, cx: &mut Context<Self>) -> Option<Div> {
        let line = self.simple.line.as_ref().filter(|l| self.is_simple() && l.branch.is_none() && l.behind > 0)?;
        s.status.current_branch.as_ref()?;
        let name = line.base.as_ref()?.name.clone();
        let commits = if line.behind == 1 { "1 new commit".to_string() } else { format!("{} new commits", count(line.behind)) };
        let idle = self.busy.is_none() && s.in_progress.is_none();
        let button = self.small_button("update-from-base", "Update").when(!idle, |b| b.opacity(0.45)).when(idle, |b| {
            let name = name.clone();
            b.on_click(cx.listener(move |this, _, _, cx| this.request_merge(name.clone(), false, cx)))
        });
        Some(self.history_banner(Icon::ArrowDown, &name, &format!(" has {commits} since this branch started."), Some(button)))
    }

    /// A card over the list: a symbol in a soft circle, a message starting
    /// with a name, and a button (HistoryBanner).
    pub(crate) fn history_banner(&self, glyph: Icon, name: &str, rest: &str, button: Option<gpui::Stateful<Div>>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let accent = t.c(d.palette.accent);
        let strong = gpui::HighlightStyle { color: Some(t.col(d.text)), font_weight: Some(gpui::FontWeight(600.)), ..Default::default() };
        div()
            .flex_shrink_0()
            .mx(px(6.))
            .mt(px(8.))
            .mb(px(4.))
            .pl(px(8.))
            .pr(px(12.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(d.radii.card))
            .bg(t.col(d.quiet))
            .shadow(card_shadow(&t))
            .child(
                div()
                    .size(px(24.))
                    .flex_shrink_0()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hsla(accent.with_alpha(0.12)))
                    .child(icon(glyph, 12., hsla(accent))),
            )
            .child(
                sans(div().flex_1().min_w_0(), &t, 12., 400)
                    .text_color(t.col(d.text2))
                    .child(gpui::StyledText::new(format!("{name}{rest}")).with_highlights([(0..name.len(), strong)])),
            )
            .children(button)
    }
}
