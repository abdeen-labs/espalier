// The branch popover under the location control (BranchPopover.swift): the
// branches to switch to, or to merge or rebase with. Compare to Branch's
// sheet picks from the same list.

use crate::motion::Washed;
use std::collections::HashMap;
use std::path::Path;

use espalier_git::{ExecOptions, GitRuntime};
use gpui::{div, point, prelude::*, px, AnyElement, Context, Div, Entity, Focusable, MouseButton, ScrollHandle, SharedString, Window};

use crate::branch_list::{Content, Row};
use crate::branch_place::MergeMethod;
use crate::branches::Sheet;
use crate::formatting::{count, relative_time};
use crate::home::Popover;
use crate::icons::{icon, Icon};
use crate::new_pull_request::branch_score;
use crate::repo::Branch;
use crate::style::{card_shadow, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, ListKey, TextField};
use crate::views::MainWindow;
use espalier_theme::{metrics, text_style};

const WIDTH: f32 = 380.;
/// The filter's row and the list at their tallest and shortest.
const TALLEST: f32 = 340.;
const SHORTEST: f32 = 200.;
const FILTER_HEIGHT: f32 = 28. + 2. * 12. + 1.;
const SHEET_LIST_HEIGHT: f32 = 260.;
const HEADER_HEIGHT: f32 = 30.;
const LIST_INSET: f32 = 6.;
const LABEL_HEIGHT: f32 = 24.;
const LABEL_SPACING: f32 = 8.;
const GLYPH_WIDTH: f32 = 18.;
const EMPTY_WIDTH: f32 = 280.;

/// A branch's commit's date, and how many commits it and HEAD lack of each
/// other's: those HEAD is behind by, and ahead by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BranchFacts {
    date: i64,
    behind_ahead: Option<(usize, usize)>,
}

/// What a list of branches shows, and the one highlighted.
#[derive(Clone)]
pub struct BranchPick {
    filter: Entity<TextField>,
    query: String,
    /// By its full ref.
    pub selected: Option<String>,
    /// What a branch is picked for; None while the list switches branches.
    method: Option<MergeMethod>,
    /// Compare to Branch's or Cherry-pick's, in a sheet.
    is_sheet: bool,
    /// Cherry-pick's: any branch, the current one too, or a new one.
    is_cherry_pick: bool,
    facts: HashMap<String, BranchFacts>,
    scroll: ScrollHandle,
}

impl BranchPick {
    fn leaves_out_current(&self) -> bool {
        (self.is_sheet && !self.is_cherry_pick) || self.method.is_some()
    }

    pub fn query(&self) -> &str {
        &self.query
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Default,
    Recent,
    Other,
    Remote,
}

impl Kind {
    fn label(self) -> Option<(&'static str, Icon)> {
        match self {
            Kind::Default | Kind::Recent => None,
            Kind::Other => Some(("Other Branches", Icon::Branch)),
            Kind::Remote => Some(("Remote Branches", Icon::RemoteBranches)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    reference: String,
    name: String,
    is_current: bool,
    is_remote: bool,
}

/// The branches in the popover's groups. `leading` is the sidebar's default
/// and recent branches. A filter orders each group by how well it matches.
fn groups(leading: &[Row], branches: &[Branch], remote: &[(String, String)], default_ref: Option<&str>, leaves_out_current: bool, filter: &str) -> Vec<(Kind, Vec<Entry>)> {
    let filter = filter.trim().to_lowercase();
    let listed = |entries: Vec<Entry>| {
        let mut scored: Vec<(i32, Entry)> = entries
            .into_iter()
            .filter(|e| !(leaves_out_current && e.is_current))
            .filter_map(|e| if filter.is_empty() { Some((0, e)) } else { branch_score(&e.name, &filter).map(|score| (score, e)) })
            .collect();
        scored.sort_by_key(|(score, _)| -score);
        scored.into_iter().map(|(_, e)| e).collect::<Vec<_>>()
    };
    let is_leading = |reference: &str| leading.iter().any(|r| r.reference == reference);
    let of_row = |r: &Row| Entry { reference: r.reference.clone(), name: r.name.clone(), is_current: r.is_current, is_remote: r.is_remote };
    let (default, recent): (Vec<_>, Vec<_>) = leading.iter().map(of_row).partition(|e| default_ref == Some(e.reference.as_str()));
    let other = branches
        .iter()
        .map(|b| Entry { reference: b.reference(), name: b.name.clone(), is_current: b.is_current, is_remote: false })
        .filter(|e| !is_leading(&e.reference))
        .collect();
    let remote = remote
        .iter()
        .map(|(name, _)| Entry { reference: format!("refs/remotes/{name}"), name: name.clone(), is_current: false, is_remote: true })
        .filter(|e| !is_leading(&e.reference))
        .collect();
    [(Kind::Default, default), (Kind::Recent, recent), (Kind::Other, other), (Kind::Remote, remote)]
        .into_iter()
        .map(|(kind, entries)| (kind, listed(entries)))
        .filter(|(_, entries)| !entries.is_empty())
        .collect()
}

/// A line of the list and where it starts.
enum Line {
    Label(&'static str, Icon),
    Branch(Entry, bool),
}

/// The list's lines with their tops, and its height.
fn lines(groups: Vec<(Kind, Vec<Entry>)>, row_height: f32) -> (Vec<(f32, Line)>, f32) {
    // A label brings its own room above it.
    let mut y = if groups.first().is_some_and(|(kind, _)| kind.label().is_none()) { LIST_INSET } else { 0. };
    let mut lines = Vec::new();
    for (kind, entries) in groups {
        if let Some((title, glyph)) = kind.label() {
            lines.push((y, Line::Label(title, glyph)));
            y += LABEL_HEIGHT + LABEL_SPACING;
        }
        for entry in entries {
            lines.push((y, Line::Branch(entry, kind == Kind::Default)));
            y += row_height + 2.;
        }
    }
    (lines, y + LIST_INSET)
}

/// Each branch's date, and with `compares` how it stands against HEAD.
fn read_facts(runtime: &GitRuntime, path: &Path, compares: bool) -> HashMap<String, BranchFacts> {
    let format = if compares { "--format=%(refname)%00%(authordate:unix)%00%(ahead-behind:HEAD)" } else { "--format=%(refname)%00%(authordate:unix)%00" };
    let output = runtime.git(&["for-each-ref", format, "refs/heads", "refs/remotes"], path, "getBranchDates", &ExecOptions::default());
    output.map(|o| facts(&o.stdout_text())).unwrap_or_default()
}

fn facts(output: &str) -> HashMap<String, BranchFacts> {
    let line = |line: &str| {
        let mut parts = line.split('\0');
        let (reference, date, counts) = (parts.next()?, parts.next()?.parse().ok()?, parts.next()?);
        // The branch's own commits are the ones HEAD is behind by.
        let behind_ahead = counts.split_once(' ').and_then(|(ahead, behind)| Some((ahead.parse().ok()?, behind.parse().ok()?)));
        Some((reference.to_string(), BranchFacts { date, behind_ahead }))
    };
    output.lines().filter_map(line).collect()
}

impl MainWindow {
    pub(crate) fn toggle_branch_popover(&mut self, method: Option<MergeMethod>, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.popover.take(), Some(Popover::Branches(_))) && method.is_none() {
            return cx.notify();
        }
        let pick = self.branch_pick(method, false, window, cx);
        self.popover = Some(Popover::Branches(pick));
        self.show_picked();
        cx.notify();
    }

    pub(crate) fn open_compare_to_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = self.branch_pick(None, true, window, cx);
        self.repo.sheet = Some(Sheet::CompareBranch(pick));
        cx.notify();
    }

    /// The Cherry-pick sheet's branches.
    pub(crate) fn cherry_pick_branches(&mut self, window: &mut Window, cx: &mut Context<Self>) -> BranchPick {
        BranchPick { is_cherry_pick: true, ..self.branch_pick(None, true, window, cx) }
    }

    /// Whether a filter leaves no branch, so its name is a new one's.
    pub(crate) fn pick_matches_nothing(&self, pick: &BranchPick) -> bool {
        self.pick_groups(pick, "").is_empty() || (!pick.query.trim().is_empty() && self.pick_groups(pick, &pick.query).is_empty())
    }

    fn branch_pick(&mut self, method: Option<MergeMethod>, is_sheet: bool, window: &mut Window, cx: &mut Context<Self>) -> BranchPick {
        let look = FieldLook::body(&self.theme);
        let filter = cx.new(|cx| {
            let mut field = TextField::new(cx, "Filter", false, look);
            // The arrows and Escape are the list's.
            field.set_completing(true);
            field
        });
        cx.subscribe_in(&filter, window, |this, field, event, window, cx| {
            match event {
                FieldEvent::Changed => {
                    let text = field.read(cx).text().to_string();
                    this.filter_picked(text);
                }
                FieldEvent::Next | FieldEvent::Submit | FieldEvent::Key(ListKey::Accept) => this.accept_picked(window, cx),
                FieldEvent::Key(key @ (ListKey::Up | ListKey::Down)) => this.step_picked(matches!(key, ListKey::Down)),
                FieldEvent::Key(ListKey::Close) => return this.close_front(cx),
                _ => return,
            }
            cx.notify();
        })
        .detach();
        window.focus(&filter.read(cx).focus_handle(cx), cx);

        if let Some(runtime) = self.runtime.clone() {
            let path = self.repo.path.clone();
            let task = cx.background_executor().spawn(async move { read_facts(&runtime, &path, is_sheet) });
            cx.spawn(async move |this, cx| {
                let facts = task.await;
                this.update(cx, |this, cx| {
                    if let Some(pick) = this.shown_pick_mut().filter(|p| p.is_sheet == is_sheet) {
                        pick.facts = facts;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        let selected = if is_sheet { None } else { self.first_picked(method) };
        BranchPick { filter, query: String::new(), selected, method, is_sheet, is_cherry_pick: false, facts: HashMap::new(), scroll: ScrollHandle::new() }
    }

    /// The branch highlighted at first: the current one, or for a pick the
    /// default branch unless that's the current one.
    fn first_picked(&self, method: Option<MergeMethod>) -> Option<String> {
        let s = self.repo.snapshot.as_ref().ok()?;
        let current = s.status.current_branch.as_ref().map(|b| format!("refs/heads/{b}"));
        if method.is_some() { s.default_ref.clone().filter(|r| Some(r) != current.as_ref()) } else { current }
    }

    fn shown_pick(&self) -> Option<&BranchPick> {
        match (&self.repo.sheet, &self.popover) {
            (Some(Sheet::CompareBranch(pick) | Sheet::CherryPick { pick, .. }), _) | (None, Some(Popover::Branches(pick))) => Some(pick),
            _ => None,
        }
    }

    fn shown_pick_mut(&mut self) -> Option<&mut BranchPick> {
        match (&mut self.repo.sheet, &mut self.popover) {
            (Some(Sheet::CompareBranch(pick) | Sheet::CherryPick { pick, .. }), _) | (None, Some(Popover::Branches(pick))) => Some(pick),
            _ => None,
        }
    }

    fn pick_groups(&self, pick: &BranchPick, filter: &str) -> Vec<(Kind, Vec<Entry>)> {
        let Ok(s) = &self.repo.snapshot else { return Vec::new() };
        groups(&Content::of(s, "").leading, &s.branches, &s.remote_branches, s.default_ref.as_deref(), pick.leaves_out_current(), filter)
    }

    /// A row's height: the lists' 30, roomier in a popover.
    fn pick_row_height(&self, pick: &BranchPick) -> f32 {
        if pick.is_sheet || self.theme.definition.is_frost() { 30. } else { 34. }
    }

    fn pick_list_height(&self, pick: &BranchPick) -> f32 {
        if pick.is_sheet {
            return SHEET_LIST_HEIGHT - 28. - 8.;
        }
        let (_, height) = lines(self.pick_groups(pick, ""), self.pick_row_height(pick));
        (FILTER_HEIGHT + height).clamp(SHORTEST, TALLEST) - FILTER_HEIGHT
    }

    fn filter_picked(&mut self, text: String) {
        let Some(pick) = self.shown_pick().filter(|p| p.query != text) else { return };
        let groups = self.pick_groups(pick, &text);
        // A branch that's still listed stays highlighted.
        let mut listed = groups.iter().flat_map(|(_, entries)| entries).map(|e| &e.reference);
        let keeps = match &pick.selected {
            Some(selected) => listed.clone().any(|r| r == selected),
            None => text.trim().is_empty(),
        };
        let selected = if keeps { pick.selected.clone() } else { listed.next().cloned() };
        if let Some(pick) = self.shown_pick_mut() {
            pick.query = text;
            pick.selected = selected;
            pick.scroll = ScrollHandle::new();
        }
        self.show_picked();
    }

    fn step_picked(&mut self, forward: bool) {
        let Some(pick) = self.shown_pick() else { return };
        let groups = self.pick_groups(pick, &pick.query);
        let listed: Vec<&Entry> = groups.iter().flat_map(|(_, entries)| entries).collect();
        let Some(last) = listed.len().checked_sub(1) else { return };
        let next = match listed.iter().position(|e| Some(&e.reference) == pick.selected.as_ref()) {
            Some(ix) if forward => (ix + 1).min(last),
            Some(ix) => ix.saturating_sub(1),
            None if forward => 0,
            None => last,
        };
        let selected = listed[next].reference.clone();
        if let Some(pick) = self.shown_pick_mut() {
            pick.selected = Some(selected);
        }
        self.show_picked();
    }

    /// Scrolls the list just far enough to show the highlighted branch.
    fn show_picked(&self) {
        let Some(pick) = self.shown_pick() else { return };
        let row_height = self.pick_row_height(pick);
        let (lines, height) = lines(self.pick_groups(pick, &pick.query), row_height);
        let Some((top, _)) = lines.iter().find(|(_, line)| matches!(line, Line::Branch(e, _) if Some(&e.reference) == pick.selected.as_ref())) else { return };
        let visible = self.pick_list_height(pick);
        let at = -f32::from(pick.scroll.offset().y);
        let at = at.max(top + row_height + LIST_INSET - visible).min(top - LIST_INSET).clamp(0., (height - visible).max(0.));
        pick.scroll.set_offset(point(px(0.), px(-at)));
    }

    fn accept_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pick) = self.shown_pick() else { return };
        if pick.is_sheet {
            return self.confirm_sheet(cx);
        }
        match pick.selected.clone() {
            Some(reference) => self.activate_picked(reference, cx),
            None if pick.method.is_none() && !pick.query.trim().is_empty() => self.create_picked(window, cx),
            None => {}
        }
    }

    /// Switches to a branch, or shows what merging or rebasing with it does.
    fn activate_picked(&mut self, reference: String, cx: &mut Context<Self>) {
        let Some(Popover::Branches(pick)) = self.popover.take() else { return };
        match pick.method {
            Some(method) => self.compare_branch(reference, method, cx),
            None => self.request_switch(&reference, cx),
        }
        cx.notify();
    }

    /// Opens New Branch… named as the filter that matched nothing.
    fn create_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.repo.sheet, Some(Sheet::CherryPick { .. })) {
            if let Some(Sheet::CherryPick { shas, pick, .. }) = self.repo.sheet.take() {
                self.open_branch_for_picks(shas, pick.query.trim(), window, cx);
            }
            return;
        }
        let Some(Popover::Branches(pick)) = self.popover.take() else { return };
        self.open_new_branch(window, cx);
        if let Some(Sheet::NewBranch { name, .. }) = &self.repo.sheet {
            name.update(cx, |field, cx| field.set_text(pick.query.trim(), cx));
        }
        cx.notify();
    }

    fn pick_for(&mut self, method: Option<MergeMethod>, cx: &mut Context<Self>) {
        let selected = self.first_picked(method);
        if let Some(pick) = self.shown_pick_mut() {
            pick.method = method;
            pick.selected = selected;
        }
        self.show_picked();
        cx.notify();
    }

    // MARK: Views

    pub(crate) fn branch_popover(&self, pick: &BranchPick, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let s = self.repo.snapshot.as_ref().ok()?;
        let hairline = || div().h(px(1.)).flex_shrink_0().bg(t.col(d.line));
        let title = if pick.method.is_some() { "Choose a Branch" } else { "Branches" };
        let new_branch = pick.method.is_none().then(|| {
            let tip = SharedString::from(format!("New Branch… {}", crate::commands::shortcut_label("ctrl-shift-n")));
            self.quiet_small("popover-new-branch")
                .child(icon(Icon::Plus, 12., t.col(d.text2)))
                .child("New Branch…")
                .tooltip(crate::tooltip::tooltip(&t, tip))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.popover = None;
                    this.open_new_branch(window, cx);
                }))
        });
        let header = div()
            .h(px(HEADER_HEIGHT + 12.))
            .pt(px(12.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(sans(div().flex_1().min_w_0().truncate(), &t, text_style::HEADLINE, 700).text_color(t.col(d.text)).child(title))
            .children(new_branch);
        let bottom = s.status.current_branch.clone().map(|current| {
            let bar = div().px(px(12.)).py(px(8.)).flex().items_center().gap(px(8.));
            let name = |name: String| sans(div().min_w_0().truncate(), &t, 12., 600).child(name);
            let Some(method) = pick.method else {
                let tip = SharedString::from(format!("Choose a branch to merge into {current}"));
                return bar.child(
                    self.quiet_small("popover-merge")
                        .flex_1()
                        .min_w_0()
                        .flex_shrink(1.)
                        .justify_center()
                        .child(icon(Icon::Merge, 12., t.col(d.text2)))
                        .child(div().min_w_0().flex().child(div().flex_shrink_0().whitespace_nowrap().child("Choose a branch to merge into\u{a0}")).child(name(current)))
                        .tooltip(crate::tooltip::tooltip(&t, tip))
                        .on_click(cx.listener(|this, _, _, cx| this.pick_for(Some(MergeMethod::Merge), cx))),
                );
            };
            let (before, after) = match method {
                MergeMethod::Merge => ("Choose a branch to merge into\u{a0}", ""),
                MergeMethod::Squash => ("Choose a branch to squash and merge into\u{a0}", ""),
                MergeMethod::Rebase => ("Choose a branch to rebase\u{a0}", "\u{a0}onto"),
            };
            let words = |text: &'static str| div().flex_shrink_0().whitespace_nowrap().child(text);
            bar.child(icon(Icon::Merge, 12., t.col(d.palette.accent)))
                .child(sans(div().flex_1().min_w_0().flex(), &t, 12., 400).text_color(t.col(d.text2)).child(words(before)).child(name(current)).child(words(after)))
                .child(self.quiet_small("popover-stop-picking").child("Cancel").on_click(cx.listener(|this, _, _, cx| this.pick_for(None, cx))))
        });
        let card = div()
            .id("branch-popover")
            .absolute()
            .top(px(46.))
            .left(px(self.popover_left()))
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .border_1()
            .border_color(t.col(d.line))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(div().p(px(12.)).child(self.pick_filter(pick)))
            .child(hairline())
            .child(self.pick_list(pick, cx))
            .children(bottom.map(|bottom| div().flex().flex_col().child(hairline()).child(bottom)));
        Some(
            div()
                .id("popover-layer")
                .occlude()
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.popover = None;
                        cx.notify();
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }

    /// Compare to Branch's list.
    pub(crate) fn compare_branch_content(&self, pick: &BranchPick, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let list = div().rounded(px(d.radii.row)).border_1().border_color(t.col(d.line)).child(self.pick_list(pick, cx));
        div().flex().flex_col().gap(px(8.)).child(self.pick_filter(pick)).child(list)
    }

    fn pick_filter(&self, pick: &BranchPick) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        div()
            .h(px(metrics::control::REGULAR))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded_full()
            .bg(t.col(d.field))
            .child(icon(Icon::Search, 12., t.col(d.text3)))
            .child(div().flex_1().min_w_0().child(pick.filter.clone()))
    }

    /// A small quiet capsule whose content is up to the caller.
    pub(crate) fn quiet_small(&self, id: &'static str) -> gpui::Stateful<Div> {
        let t = &self.theme;
        let d = &t.definition;
        sans(div(), t, 12., d.quiet_button_weight)
            .id(id)
            .flex_shrink_0()
            .h(px(metrics::control::SMALL))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded_full()
            .cursor_pointer()
            .text_color(t.col(d.text))
            .bg(t.col(d.field))
            .button_wash(t.col(d.hover))
    }

    fn pick_list(&self, pick: &BranchPick, cx: &mut Context<Self>) -> AnyElement {
        let row_height = self.pick_row_height(pick);
        let (lines, height) = lines(self.pick_groups(pick, &pick.query), row_height);
        let visible = self.pick_list_height(pick);
        if lines.is_empty() {
            return self.no_branches(pick, cx).h(px(visible)).into_any_element();
        }
        // Only the lines in view are drawn.
        let from = -f32::from(pick.scroll.offset().y) - row_height * 2.;
        let shown = lines.into_iter().filter(|(top, _)| (from..from + visible + row_height * 4.).contains(top));
        let mut content = div().relative().w_full().h(px(height)).flex_shrink_0();
        for (top, line) in shown {
            let line = match line {
                Line::Label(title, glyph) => self.pick_label(title, glyph).into_any_element(),
                Line::Branch(entry, is_default) => self.pick_row(pick, entry, is_default, row_height, cx),
            };
            content = content.child(div().absolute().top(px(top)).left(px(LIST_INSET)).right(px(LIST_INSET)).child(line));
        }
        div().id("branch-pick-list").h(px(visible)).overflow_y_scroll().track_scroll(&pick.scroll).child(content).into_any_element()
    }

    fn pick_label(&self, title: &'static str, glyph: Icon) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        div()
            .pt(px(LABEL_SPACING))
            .h(px(LABEL_SPACING + LABEL_HEIGHT))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().w(px(GLYPH_WIDTH)).flex().justify_center().child(icon(glyph, 12., t.col(d.text3))))
            .child(sans(div(), t, 12., 600).text_color(t.col(d.text2)).child(title))
    }

    fn pick_row(&self, pick: &BranchPick, entry: Entry, is_default: bool, height: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let color = match &self.repo.snapshot {
            Ok(s) if entry.is_remote => s.remote_branch_color(&entry.name),
            Ok(s) => s.branch_color(&entry.name).unwrap_or(d.trunk()),
            Err(_) => d.trunk(),
        };
        let selected = pick.selected.as_ref() == Some(&entry.reference);
        let name = if entry.is_current && !d.is_frost() {
            div().flex_1().min_w_0().overflow_hidden().flex().child(self.candy_pill(entry.name.clone(), color, false))
        } else {
            sans(div().flex_1().min_w_0().truncate(), &t, text_style::BODY, if entry.is_current { 600 } else { 500 }).child(entry.name.clone())
        };
        let facts = pick.facts.get(&entry.reference);
        let current = self.repo.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone()).unwrap_or_default();
        let counts = facts.and_then(|f| f.behind_ahead).filter(|c| *c != (0, 0) && !pick.is_cherry_pick).map(|(behind, ahead)| {
            let text = [(behind, '↓'), (ahead, '↑')].into_iter().filter(|(n, _)| *n > 0).map(|(n, arrow)| format!("{arrow}{}", count(n))).collect::<Vec<_>>().join(" ");
            let commits = |n: usize| if n == 1 { "1 commit".to_string() } else { format!("{} commits", count(n)) };
            let tip = SharedString::from(format!("{current} is {} behind and {} ahead", commits(behind), commits(ahead)));
            sans(div().id(SharedString::from(format!("counts:{}", entry.reference))).flex_shrink_0(), &t, 12., 400)
                .text_color(t.col(d.text2))
                .child(text)
                .tooltip(crate::tooltip::tooltip(&t, tip))
        });
        let date = facts.map(|f| sans(div().flex_shrink_0(), &t, text_style::SUBHEADLINE, 400).text_color(t.col(d.text3)).child(relative_time(f.date)));
        let tip = SharedString::from(if is_default { format!("{} (default branch)", entry.name) } else { entry.name.clone() });
        let is_sheet = pick.is_sheet;
        let (clicked, hovered, menu) = (entry.reference.clone(), entry.reference.clone(), entry.reference.clone());
        let mut row = div()
            .id(SharedString::from(format!("pick:{}", entry.reference)))
            .h(px(height))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(d.radii.row))
            .cursor_pointer()
            .text_color(t.col(d.text))
            .when(selected, |r| r.bg(t.col(d.selection)))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if is_sheet && event.click_count() == 2 {
                    return this.confirm_sheet(cx);
                }
                if !is_sheet {
                    return this.activate_picked(clicked.clone(), cx);
                }
                if let Some(pick) = this.shown_pick_mut() {
                    pick.selected = Some(clicked.clone());
                }
                cx.notify();
            }))
            .child(div().w(px(GLYPH_WIDTH)).flex_shrink_0().flex().justify_center().child(self.branch_dot(color, entry.is_current)))
            .child(name)
            .children(counts)
            .children(date);
        if is_sheet {
            row = row.when(!selected, |r| r.row_wash(t.col(d.hover)));
        } else {
            row = row
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(pick) = this.shown_pick_mut().filter(|p| p.selected.as_ref() != Some(&hovered)) {
                        pick.selected = Some(hovered.clone());
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        let entries = this.branch_menu(&menu);
                        this.open_menu(event.position, entries, cx);
                    }),
                );
        }
        row.when(self.menu.is_none(), |r| r.tooltip(crate::tooltip::tooltip(&t, tip))).into_any_element()
    }

    fn no_branches(&self, pick: &BranchPick, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let is_filtered = !pick.query.trim().is_empty();
        let offers_new = is_filtered && !pick.leaves_out_current();
        let (size, weight) = if d.is_frost() { (15., 600) } else { (16., 700) };
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .child(div().pb(px(4.)).child(icon(if is_filtered { Icon::Search } else { Icon::Branch }, 32., t.col(d.text3))))
            .child(sans(div(), t, size, weight).text_color(t.col(d.text)).child(if is_filtered { "No Matching Branches" } else { "No Branches" }))
            .when(offers_new, |empty| {
                empty
                    .child(sans(div().max_w(px(EMPTY_WIDTH)), t, 12., 400).text_color(t.col(d.text2)).child("Do you want to create a new branch instead?"))
                    .child(
                        self.quiet_small("popover-create-branch")
                            .mt(px(4.))
                            .h(px(metrics::control::REGULAR))
                            .child("Create New Branch…")
                            .on_click(cx.listener(|this, _, window, cx| this.create_picked(window, cx))),
                    )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::branch_list::Tracking;

    fn branch(name: &str) -> Branch {
        Branch { name: name.into(), is_current: name == "work", ahead: 0, behind: 0, is_gone: false, tip: String::new(), upstream: None }
    }

    fn row(name: &str) -> Row {
        Row { reference: format!("refs/heads/{name}"), name: name.into(), title: name.into(), is_current: name == "work", is_remote: false, tracking: Tracking::None }
    }

    fn shown(leaves_out_current: bool, filter: &str) -> Vec<(Kind, Vec<String>)> {
        let branches = ["main", "work", "a-tide", "tide", "untidy"].map(branch);
        let remote = [("origin/tide-2".to_string(), String::new())];
        let groups = groups(&[row("main"), row("work")], &branches, &remote, Some("refs/heads/main"), leaves_out_current, filter);
        groups.into_iter().map(|(kind, entries)| (kind, entries.into_iter().map(|e| e.name).collect())).collect()
    }

    #[test]
    fn groups_list_each_branch_once_and_a_pick_leaves_out_the_current_one() {
        let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let rest = [(Kind::Other, names(&["a-tide", "tide", "untidy"])), (Kind::Remote, names(&["origin/tide-2"]))];
        let all = [vec![(Kind::Default, names(&["main"])), (Kind::Recent, names(&["work"]))], rest.to_vec()].concat();
        assert_eq!(shown(false, ""), all);
        assert_eq!(shown(true, " "), [vec![(Kind::Default, names(&["main"]))], rest.to_vec()].concat());
        // The best match leads its group.
        assert_eq!(shown(false, "TID"), [(Kind::Other, names(&["tide", "a-tide", "untidy"])), (Kind::Remote, names(&["origin/tide-2"]))]);
        assert!(shown(true, "work").is_empty());
    }

    #[test]
    fn a_branchs_own_commits_are_what_head_is_behind_by() {
        let read = facts("refs/heads/a\0 170\0\nrefs/heads/b\0170\x003 1\nrefs/heads/c\0170\0\n");
        assert_eq!(read.len(), 2);
        assert_eq!(read["refs/heads/b"], BranchFacts { date: 170, behind_ahead: Some((3, 1)) });
        assert_eq!(read["refs/heads/c"].behind_ahead, None);
    }
}
