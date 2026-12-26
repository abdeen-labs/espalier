// Rewriting the current branch's commits (MultiCommit/, KeyboardReorder and
// CommitDragging): what can be squashed or moved, the questions before it,
// the squash sheet, and moving commits with the keyboard. And what History
// shows for several selected commits (RangeSummary, NonContiguousView,
// UnreachableCommitsPopover).

use crate::motion::Washed;
use std::collections::{BTreeSet, HashSet};

use espalier_git::{create_stash_entry, get_changed_files_between, rebase, reorder, run_undoable, squash, Commit, OperationResult, UndoableKind};
use espalier_theme::metrics;
use gpui::{deferred, div, prelude::*, px, Context, Div, Entity, Focusable, KeyDownEvent, Window};

use crate::branches::{Question, Sheet};
use crate::discarding::Confirmed;
use crate::formatting::count;
use crate::icons::{icon, Icon};
use crate::selecting::Rows;
use crate::style::{card_shadow, mono, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::{MainWindow, Place};

/// The tree of a commit without files, which the first commit is compared to.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// What rewrites the current branch.
#[derive(Clone, Debug)]
pub enum Rewrite {
    Squash { shas: Vec<String>, onto: String, message: String },
    /// Moves commits to just below another in the list, or to the top.
    Reorder { shas: Vec<String>, below: Option<String> },
    /// Rebases onto the branch `reference` names in full.
    Rebase { reference: String, name: String },
}

impl Rewrite {
    fn name(&self) -> &'static str {
        match self {
            Rewrite::Squash { .. } => "Squash",
            Rewrite::Reorder { .. } => "Reorder",
            Rewrite::Rebase { .. } => "Rebase",
        }
    }
}

/// Whether commits of the current branch can be rewritten.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RewriteCheck {
    /// Their SHAs, newest first, and the oldest commit the rewrite replays.
    Allowed { commits: Vec<String>, oldest: String },
    /// A merge commit is among those replayed.
    Merge { sha: String, summary: String },
    Unavailable,
}

/// Checks that `involved` are all on the line of first parents from `head`,
/// with no merge commit down to the oldest of them.
fn check_rewrite<'a>(moving: &[String], target: Option<&str>, head: &str, find: impl Fn(&str) -> Option<&'a Commit>) -> RewriteCheck {
    let involved: HashSet<&str> = moving.iter().map(String::as_str).chain(target).collect();
    if moving.is_empty() || involved.iter().any(|sha| find(sha).is_none()) {
        return RewriteCheck::Unavailable;
    }
    let (mut at, mut merge, mut commits, mut found) = (Some(head), None, Vec::new(), 0);
    let mut seen: HashSet<&str> = HashSet::new();
    while let Some(commit) = at.and_then(&find).filter(|_| found < involved.len()) {
        seen.insert(commit.sha.as_str());
        if commit.is_merge_commit() {
            merge = Some(commit);
        }
        if involved.contains(commit.sha.as_str()) {
            found += 1;
            if moving.contains(&commit.sha) {
                commits.push(commit.sha.clone());
            }
            if found == involved.len() {
                return match merge {
                    Some(m) => RewriteCheck::Merge { sha: m.sha.clone(), summary: m.summary.clone() },
                    None => RewriteCheck::Allowed { commits, oldest: commit.sha.clone() },
                };
            }
        }
        at = commit.parent_shas.first().map(String::as_str);
    }
    // Some are off the line: a merge brought them into the branch, or
    // they're another branch's.
    let Some(merge) = merge else { return RewriteCheck::Unavailable };
    let (mut queue, mut reached) = (vec![head], HashSet::new());
    while let Some(sha) = queue.pop() {
        if reached.insert(sha) {
            queue.extend(find(sha).into_iter().flat_map(|c| c.parent_shas.iter().map(String::as_str)));
        }
    }
    if involved.iter().all(|sha| reached.contains(sha)) {
        RewriteCheck::Merge { sha: merge.sha.clone(), summary: merge.summary.clone() }
    } else {
        RewriteCheck::Unavailable
    }
}

/// The squashed commit's description: the target's body and each squashed
/// commit's summary and body, blank lines between.
fn squashed_description(squashed: &[&Commit], onto: &Commit) -> String {
    let body = |c: &Commit| espalier_git::split_co_authors(&c.body).0.trim().to_string();
    let mut parts = vec![body(onto)];
    for commit in squashed {
        parts.extend([commit.summary.trim().to_string(), body(commit)]);
    }
    parts.retain(|p| !p.is_empty());
    parts.join("\n\n")
}

/// Which of the selected commits a range's diff shows: the newest and the
/// selected ones it descends from. `selected` is newest first.
fn reachable_in_range(selected: &[&Commit]) -> HashSet<String> {
    let mut reached = HashSet::new();
    let mut queue: Vec<&Commit> = selected.first().copied().into_iter().collect();
    while let Some(commit) = queue.pop() {
        if reached.insert(commit.sha.clone()) {
            queue.extend(selected.iter().copied().filter(|c| commit.parent_shas.contains(&c.sha)));
        }
    }
    reached
}

/// "Squash N Commits".
#[derive(Clone)]
pub struct SquashSheet {
    shas: Vec<String>,
    onto: String,
    summary: Entity<TextField>,
    description: Entity<TextField>,
    co_authors: Vec<(String, String)>,
}

impl SquashSheet {
    pub fn title(&self) -> String {
        format!("Squash {} Commits", count(self.shas.len() + 1))
    }

    pub fn can_squash(&self, cx: &gpui::App) -> bool {
        !self.summary.read(cx).text().trim().is_empty()
    }

    fn message(&self, cx: &gpui::App) -> String {
        let mut message = self.summary.read(cx).text().trim().to_string();
        let description = self.description.read(cx).text();
        if !description.trim().is_empty() {
            message.push_str(&format!("\n\n{}", description.trim_end()));
        }
        for (ix, (name, email)) in self.co_authors.iter().enumerate() {
            message.push_str(if ix == 0 { "\n\n" } else { "\n" });
            message.push_str(&format!("Co-Authored-By: {name} <{email}>"));
        }
        message
    }
}

/// Commits being moved with the keyboard, and the row they'd go above.
pub struct KeyboardReorder {
    shas: Vec<String>,
    pub row: usize,
}

impl MainWindow {
    // MARK: The selection

    /// The selected rows of the history.
    pub(crate) fn commit_rows(&self) -> Rows {
        let (Some(lead), Ok(s)) = (self.repo.selected_commit, &self.repo.snapshot) else { return Rows::default() };
        if self.repo.chosen_commits.is_empty() {
            return Rows::one(lead);
        }
        let commits = self.listed_commits(s);
        let at = |sha: &String| commits.iter().position(|c| c.sha == *sha);
        let anchor = self.repo.commit_anchor.as_ref().and_then(at).unwrap_or(lead);
        Rows { chosen: self.repo.chosen_commits.iter().filter_map(at).chain([lead]).collect(), lead, anchor }
    }

    pub(crate) fn is_commit_chosen(&self, ix: usize, sha: &str) -> bool {
        self.repo.selected_commit == Some(ix) || self.repo.chosen_commits.iter().any(|c| c == sha)
    }

    /// The selected commits' SHAs, newest first.
    pub(crate) fn chosen_shas(&self) -> Vec<String> {
        let Ok(s) = &self.repo.snapshot else { return Vec::new() };
        let commits = self.listed_commits(s);
        self.commit_rows().chosen.iter().filter_map(|ix| commits.get(*ix)).map(|c| c.sha.clone()).collect()
    }

    pub(crate) fn choose_commits(&mut self, rows: Rows) {
        // A click ends keyboard reorder.
        self.repo.reorder = None;
        let Ok(s) = &self.repo.snapshot else { return };
        let commits = self.listed_commits(s);
        let sha = |ix: usize| commits.get(ix).map(|c| c.sha.clone());
        let anchor = sha(rows.anchor);
        if rows.chosen.len() < 2 {
            if self.repo.selected_commit != Some(rows.lead) || !self.repo.chosen_commits.is_empty() {
                self.select_commit(rows.lead);
            }
            self.repo.commit_anchor = anchor;
            return;
        }
        let chosen: Vec<String> = rows.chosen.iter().filter_map(|ix| sha(*ix)).collect();
        self.repo.commit_anchor = anchor;
        self.repo.is_working_copy_selected = false;
        self.repo.selected_commit = Some(rows.lead);
        if chosen == self.repo.chosen_commits {
            return;
        }
        self.repo.chosen_commits = chosen;
        self.load_range();
    }

    /// After the list changed: the same commits stay selected where it has
    /// them all, else the one the keys move from.
    pub(crate) fn keep_chosen_commits(&mut self) {
        if self.repo.chosen_commits.is_empty() {
            return;
        }
        let Ok(s) = &self.repo.snapshot else { return };
        let commits = self.listed_commits(s);
        if !self.repo.chosen_commits.iter().all(|sha| commits.iter().any(|c| c.sha == *sha)) {
            match self.repo.selected_commit {
                Some(ix) => self.select_commit(ix),
                None => self.repo.chosen_commits.clear(),
            }
        } else if self.chosen_range() != self.repo.loaded_range {
            self.load_range();
        }
    }

    /// The files the selected range changes, and the first one's diff.
    fn load_range(&mut self) {
        self.repo.loaded_range = self.chosen_range();
        self.repo.reachability = None;
        self.repo.body_expanded = false;
        self.repo.changeset = None;
        self.repo.selected_file = None;
        self.repo.diff.clear();
        let Some(range) = self.repo.loaded_range.clone() else { return };
        let (base, head) = range.clone();
        self.read(
            move |runtime, path| get_changed_files_between(runtime, path, &base, &head).map_err(|e| e.to_string()),
            move |this, changeset, _| {
                if !this.repo.chosen_commits.is_empty() && this.repo.loaded_range == Some(range) {
                    this.take_changeset(changeset);
                }
            },
        );
    }

    /// The commits several adjacent selected ones are compared between: the
    /// one before the oldest, and the newest.
    pub(crate) fn chosen_range(&self) -> Option<(String, String)> {
        let s = self.repo.snapshot.as_ref().ok()?;
        let rows = self.commit_rows().chosen;
        if rows.len() < 2 || !self.is_contiguous(&rows) {
            return None;
        }
        let commits = self.listed_commits(s);
        let (newest, oldest) = (commits.get(*rows.first()?)?, commits.get(*rows.last()?)?);
        Some((oldest.parent_shas.first().map_or(EMPTY_TREE, String::as_str).to_string(), newest.sha.clone()))
    }

    /// Whether rows are next to each other: in the simple list, on the
    /// branch's own line.
    fn is_contiguous(&self, rows: &BTreeSet<usize>) -> bool {
        if !self.is_simple() {
            return rows.iter().zip(rows.iter().skip(1)).all(|(a, b)| *b == a + 1);
        }
        let lines: Option<Vec<usize>> = rows.iter().map(|ix| self.repo.simple.rows.get(*ix).filter(|r| r.merged.is_none()).map(|r| r.line)).collect();
        lines.is_some_and(|lines| lines.windows(2).all(|w| w[1] == w[0] + 1))
    }

    /// Selects a row with the pointer, by what's held down.
    pub(crate) fn click_commit(&mut self, ix: usize, modifiers: gpui::Modifiers) {
        self.choose_commits(self.commit_rows().clicked(ix, modifiers));
    }

    fn scroll_to_commit(&self, ix: usize) {
        self.history_scroll.scroll_to_item(ix + self.first_commit_row(), gpui::ScrollStrategy::Nearest);
    }

    /// A key pressed in the history's list.
    pub(crate) fn history_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let (key, modifiers) = (event.keystroke.key.as_str(), crate::selecting::held(event.keystroke.modifiers));
        let commits = self.repo.snapshot.as_ref().map_or(0, |s| self.listed_commits(s).len());
        if self.repo.reorder.is_some() && !modifiers.modified() && matches!(key, "up" | "down" | "enter") {
            if key == "enter" {
                self.confirm_reorder(cx);
            } else if let Some(reorder) = &mut self.repo.reorder {
                reorder.row = if key == "up" { reorder.row.saturating_sub(1) } else { (reorder.row + 1).min(commits) };
                let row = reorder.row.min(commits.saturating_sub(1));
                self.scroll_to_commit(row);
            }
        } else if key == "c" && modifiers.control && !modifiers.shift && !modifiers.alt {
            let shas = self.chosen_shas();
            if !shas.is_empty() {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(shas.join("\n")));
            }
        } else if !modifiers.modified() && self.working_copy_key(key, cx) {
        } else if key == "enter" && !modifiers.modified() {
            self.pending_focus = Some(self.lists.files.clone());
        } else if matches!(key, "left" | "right") && !modifiers.modified() && self.is_simple() && self.repo.chosen_commits.is_empty() {
            self.expand_selected_merge(key == "right", cx);
        } else if let Some(rows) = self.commit_rows().moved(key, modifiers, commits, false) {
            let lead = rows.lead;
            self.choose_commits(rows);
            self.scroll_to_commit(lead);
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// A key pressed in a commit's list of files.
    pub(crate) fn commit_files_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let files = self.repo.changeset.as_ref().and_then(|c| c.as_ref().ok()).map_or(0, |c| c.files.len());
        let rows = self.repo.selected_file.map(Rows::one).unwrap_or_default();
        let modifiers = event.keystroke.modifiers;
        if modifiers.modified() {
            return;
        }
        if let Some(rows) = rows.moved(&event.keystroke.key, modifiers, files, false) {
            if self.repo.selected_file != Some(rows.lead) {
                self.select_file(rows.lead);
                self.files_scroll.scroll_to_item(rows.lead, gpui::ScrollStrategy::Nearest);
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    // MARK: Checks

    pub(crate) fn check_rewrite(&self, moving: &[String], target: Option<&str>) -> RewriteCheck {
        let Ok(s) = &self.repo.snapshot else { return RewriteCheck::Unavailable };
        let (Some(head), Some(_)) = (s.status.current_tip.as_deref(), &s.status.current_branch) else { return RewriteCheck::Unavailable };
        if self.repo.busy.is_some() || s.in_progress.is_some() || self.listed_comparison().is_some() {
            return RewriteCheck::Unavailable;
        }
        let known: std::collections::HashMap<&str, &Commit> =
            self.repo.simple.commits.iter().chain(&s.commits).map(|c| (c.sha.as_str(), c)).collect();
        check_rewrite(moving, target, head, |sha| known.get(sha).copied())
    }

    /// Whether the branch's upstream may have commits a rewrite down to
    /// `oldest` replaces.
    fn replaces_pushed(&self, oldest: &str) -> bool {
        let Ok(s) = &self.repo.snapshot else { return false };
        let has_upstream = s.branches.iter().any(|b| b.is_current && b.upstream.is_some() && !b.is_gone);
        has_upstream && !s.local_commits.contains(oldest)
    }

    fn refuse_merge(&mut self, is_squash: bool, sha: &str, summary: &str) {
        let action = if is_squash { "Can't squash. Squashing" } else { "Can't reorder. Reordering" };
        let short = sha.get(..7).unwrap_or(sha);
        self.repo.sheet = Some(Sheet::Report {
            title: "Error".into(),
            message: format!("{action} replays every commit back to the oldest one involved, including the merge commit {short} \u{201c}{summary}\u{201d}."),
        });
    }

    // MARK: Squashing

    /// Whether the selected commits (or `shas`) can be squashed, at least
    /// into saying why not.
    pub(crate) fn can_squash(&self, shas: &[String]) -> bool {
        shas.len() > 1 && self.check_rewrite(shas, None) != RewriteCheck::Unavailable
    }

    /// Asks for the message of `shas` squashed into `onto`, or into the
    /// oldest of them.
    pub(crate) fn request_squash(&mut self, shas: Vec<String>, onto: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let commits = match self.check_rewrite(&shas, onto.as_deref()) {
            RewriteCheck::Allowed { commits, .. } => commits,
            RewriteCheck::Merge { sha, summary } => {
                self.refuse_merge(true, &sha, &summary);
                cx.notify();
                return;
            }
            RewriteCheck::Unavailable => return,
        };
        let Some(onto) = onto.or_else(|| commits.last().cloned()) else { return };
        let Ok(s) = &self.repo.snapshot else { return };
        let find = |sha: &String| self.repo.simple.commits.iter().chain(&s.commits).find(|c| c.sha == *sha);
        let Some(target) = find(&onto) else { return };
        let squashed: Vec<&Commit> = commits.iter().filter(|sha| **sha != onto).filter_map(find).collect();
        if squashed.is_empty() {
            return;
        }
        let mut co_authors: Vec<(String, String)> = Vec::new();
        for author in squashed.iter().copied().chain([target]).flat_map(|c| espalier_git::split_co_authors(&c.body).1) {
            if !co_authors.contains(&author) {
                co_authors.push(author);
            }
        }
        let (title, text) = (target.summary.clone(), squashed_description(&squashed, target));
        let shas = squashed.iter().map(|c| c.sha.clone()).collect();

        let look = FieldLook::body(&self.theme);
        let mut bold = look.clone();
        bold.font.weight = gpui::FontWeight(crate::style::drawn_weight(&self.theme, 600));
        let summary = cx.new(|cx| TextField::new(cx, "Summary (required)", false, bold));
        let mut quiet = look;
        quiet.color = self.theme.col(self.theme.definition.text2);
        let description = cx.new(|cx| TextField::new(cx, "Description", true, quiet).showing_lines(7));
        summary.update(cx, |f, cx| f.set_text(&title, cx));
        description.update(cx, |f, cx| f.set_text(&text, cx));
        for field in [&summary, &description] {
            let next = description.clone();
            cx.subscribe(field, move |this, _, event, cx| match event {
                FieldEvent::Submit => this.confirm_sheet(cx),
                FieldEvent::Next => this.pending_focus = Some(next.focus_handle(cx)),
                _ => cx.notify(),
            })
            .detach();
        }
        window.focus(&summary.focus_handle(cx), cx);
        self.repo.sheet = Some(Sheet::Squash(Box::new(SquashSheet { shas, onto, summary, description, co_authors })));
        cx.notify();
    }

    pub(crate) fn squash_with(&mut self, sheet: &SquashSheet, cx: &mut Context<Self>) {
        let message = sheet.message(cx);
        self.request_rewrite(Rewrite::Squash { shas: sheet.shas.clone(), onto: sheet.onto.clone(), message }, false, cx);
    }

    pub(crate) fn squash_content(&self, sheet: &SquashSheet, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let label = |text: &str| sans(div(), &t, 12., 600).text_color(t.col(d.text2)).child(text.to_string());
        let card = div()
            .w_full()
            .flex()
            .flex_col()
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .child(div().px(px(12.)).py(px(8.)).child(sheet.summary.clone()))
            .child(div().mx(px(12.)).h(px(1.)).bg(t.col(d.line)))
            .child(div().px(px(12.)).py(px(8.)).child(sheet.description.clone()));
        let mut content = div().flex().flex_col().gap(px(16.)).child(div().flex().flex_col().gap(px(6.)).child(label("Message")).child(card));
        if !sheet.co_authors.is_empty() {
            let rows = sheet.co_authors.iter().enumerate().map(|(ix, (name, email))| {
                let glyph = div().size(px(22.)).flex_shrink_0().rounded_full().flex().items_center().justify_center().bg(t.col(d.field));
                sans(div(), &t, 12., 400)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(glyph.child(icon(Icon::Accounts, 12., t.col(d.text2))))
                    .child(div().flex_shrink_0().child(name.clone()))
                    .child(div().flex_1().min_w_0().truncate().text_color(t.col(d.text3)).child(format!("<{email}>")))
                    .child(
                        div()
                            .id(("remove-co-author", ix))
                            .flex_shrink_0()
                            .cursor_pointer().icon_wash(self.hover_color())
                            .tooltip(crate::tooltip::tooltip(&t, format!("Remove {name}")))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(Sheet::Squash(sheet)) = &mut this.repo.sheet {
                                    sheet.co_authors.remove(ix);
                                }
                                cx.notify();
                            }))
                            .child(icon(Icon::StatusInvalid, 13., t.col(d.text3))),
                    )
            });
            content = content.child(div().flex().flex_col().gap(px(6.)).child(label("Co-Authors")).children(rows));
        }
        content
    }

    // MARK: Moving

    pub(crate) fn can_reorder(&self, shas: &[String]) -> bool {
        !shas.is_empty() && self.check_rewrite(shas, None) != RewriteCheck::Unavailable
    }

    /// Shows the line the commits would move to, which the arrows move.
    pub(crate) fn begin_reorder(&mut self, shas: Vec<String>, cx: &mut Context<Self>) {
        match self.check_rewrite(&shas, None) {
            RewriteCheck::Allowed { commits, .. } => {
                let Ok(s) = &self.repo.snapshot else { return };
                let Some(row) = self.listed_commits(s).iter().position(|c| commits.first() == Some(&c.sha)) else { return };
                self.repo.reorder = Some(KeyboardReorder { shas: commits, row });
                self.pending_focus = Some(self.lists.commits.clone());
            }
            RewriteCheck::Merge { sha, summary } => self.refuse_merge(false, &sha, &summary),
            RewriteCheck::Unavailable => {}
        }
        cx.notify();
    }

    fn confirm_reorder(&mut self, cx: &mut Context<Self>) {
        if let Some(KeyboardReorder { shas, row }) = self.repo.reorder.take() {
            self.move_commits(shas, row, cx);
        }
    }

    /// Moves commits above the row at `row` of the list.
    pub(crate) fn move_commits(&mut self, shas: Vec<String>, row: usize, cx: &mut Context<Self>) {
        let Ok(s) = &self.repo.snapshot else { return };
        let commits = self.listed_commits(s);
        // They go below the nearest commit above that isn't one of them.
        let below = commits[..row.min(commits.len())].iter().rev().find(|c| !shas.contains(&c.sha)).map(|c| c.sha.clone());
        let at: Vec<usize> = shas.iter().filter_map(|sha| commits.iter().position(|c| c.sha == *sha)).collect();
        let (first, last) = (at.iter().min().copied().unwrap_or(0), at.iter().max().copied().unwrap_or(0));
        let in_place = last - first + 1 == shas.len() && (first..=last + 1).contains(&row);
        if in_place {
            return;
        }
        match self.check_rewrite(&shas, below.as_deref()) {
            RewriteCheck::Allowed { commits, .. } => self.request_rewrite(Rewrite::Reorder { shas: commits, below }, false, cx),
            RewriteCheck::Merge { sha, summary } => {
                self.refuse_merge(false, &sha, &summary);
                cx.notify();
            }
            RewriteCheck::Unavailable => {}
        }
    }

    /// The hint over the list while commits move with the keyboard.
    pub(crate) fn reorder_hint(&self) -> Option<Div> {
        self.repo.reorder.as_ref()?;
        let t = &self.theme;
        let d = &t.definition;
        let hint = sans(div(), t, 12., 400)
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .rounded(px(d.radii.card))
            .bg(t.col(d.quiet))
            .shadow(card_shadow(t))
            .child(sans(div(), t, 13., 600).child("Reorder Commits"))
            .child("Use ↑↓ to choose a new location.")
            .child("Press Enter to confirm.");
        Some(div().absolute().top(px(8.)).left_0().right_0().flex().justify_center().child(hint))
    }

    /// The line above a row, or under the last one, where commits would go.
    pub(crate) fn insertion_line(&self, ix: usize, commits: usize) -> Option<Div> {
        let row = self.repo.reorder.as_ref()?.row;
        let line = div().absolute().left_0().right_0().h(px(2.)).rounded_full().bg(self.theme.col(self.theme.definition.palette.accent));
        if row == ix {
            Some(line.top(px(-1.)))
        } else {
            (row == commits && ix + 1 == commits).then(|| line.bottom(px(-1.)))
        }
    }

    // MARK: Running

    /// Runs a rewrite, asking first about uncommitted changes and about
    /// commits that were pushed.
    pub(crate) fn request_rewrite(&mut self, rewrite: Rewrite, stashes: bool, cx: &mut Context<Self>) {
        let Ok(s) = &self.repo.snapshot else { return };
        let name = rewrite.name();
        let verb = name.to_lowercase();
        let is_rebase = matches!(rewrite, Rewrite::Rebase { .. });
        // git rebases over untracked files, and stashes the others itself
        // where the settings say so.
        let in_the_way = |f: &&espalier_git::WorkingDirectoryFile| !is_rebase || f.status.kind() != espalier_git::AppFileStatusKind::Untracked;
        let files: Vec<String> = s.status.files.iter().filter(in_the_way).map(|f| f.path.clone()).collect();
        if !files.is_empty() && !stashes && !(is_rebase && self.git_says(&["config", "--type=bool", "rebase.autoStash"]).as_deref() == Some("true")) {
            // git names none of the files a rebase would overwrite.
            let listed: &[String] = if is_rebase { &[] } else { &files };
            self.ask_to_stash(&verb, listed, Confirmed::StashAndRewrite(rewrite), cx);
            return;
        }
        let pushed = match &rewrite {
            // The upstream has commits of the branch's that the base doesn't.
            Rewrite::Rebase { reference, .. } => {
                let upstream = s.branches.iter().any(|b| b.is_current && b.upstream.is_some() && !b.is_gone);
                upstream && self.git_says(&["rev-list", "--count", &format!("{reference}..@{{upstream}}")]).as_deref() != Some("0")
            }
            Rewrite::Squash { shas, onto, .. } => matches!(self.check_rewrite(shas, Some(onto)), RewriteCheck::Allowed { oldest, .. } if self.replaces_pushed(&oldest)),
            Rewrite::Reorder { shas, below } => matches!(self.check_rewrite(shas, below.as_deref()), RewriteCheck::Allowed { oldest, .. } if self.replaces_pushed(&oldest)),
        };
        let action = Confirmed::Rewrite { rewrite, stashes };
        if pushed {
            self.ask(rewrite_question(name, action), cx);
        } else {
            self.run_confirmed(action, cx);
        }
    }

    /// The first line git answers, or None when it fails.
    fn git_says(&self, args: &[&str]) -> Option<String> {
        let output = self.runtime.as_ref()?.git(args, &self.repo.path, "readForRewrite", &espalier_git::ExecOptions::default()).ok()?;
        Some(output.stdout_text().trim().to_string())
    }

    pub(crate) fn rewrite_now(&mut self, rewrite: Rewrite, stashes: bool, cx: &mut Context<Self>) {
        let Some(branch) = self.repo.snapshot.as_ref().ok().and_then(|s| s.status.current_branch.clone()) else { return };
        let (label, done, up_to_date) = match &rewrite {
            Rewrite::Squash { shas, .. } => ("Squashing", format!("Squashed {} commits.", count(shas.len() + 1)), String::new()),
            Rewrite::Reorder { shas, .. } => ("Reordering", format!("Reordered {} commit{}.", count(shas.len()), if shas.len() == 1 { "" } else { "s" }), String::new()),
            Rewrite::Rebase { name, .. } => ("Rebasing", format!("Rebased {branch} onto {name}"), format!("{branch} is already up to date with {name}")),
        };
        let again = rewrite.clone();
        let retry: crate::failures::Retry = std::rc::Rc::new(move |this: &mut Self, cx: &mut Context<Self>| this.request_rewrite(again.clone(), false, cx));
        self.begin_rewrite();
        self.run(
            label.into(),
            cx,
            move |rt, path, opts| {
                if stashes {
                    create_stash_entry(rt, path, &branch, opts)?;
                }
                match &rewrite {
                    Rewrite::Squash { shas, onto, message } => {
                        run_undoable(rt, path, UndoableKind::Squash, shas.len() + 1, opts, || squash(rt, path, shas, onto, message, opts))
                    }
                    Rewrite::Reorder { shas, below } => run_undoable(rt, path, UndoableKind::Reorder, shas.len(), opts, || reorder(rt, path, shas, below.as_deref(), opts)),
                    Rewrite::Rebase { reference, .. } => rebase(rt, path, reference, opts).map(|result| (result, None)),
                }
            },
            move |this, result| match result.map(|(result, undoable)| {
                this.note_undoable(undoable, &done);
                result
            }) {
                Ok(OperationResult::AlreadyUpToDate) if up_to_date.is_empty() => {}
                Err(error) => this.fail(&error, Some(retry)),
                result => this.finish_without_cx(result, done, up_to_date),
            },
        );
    }

    // MARK: Several commits' detail

    /// What the detail pane shows for several selected commits: the range's
    /// header, or why there's no diff.
    pub(crate) fn range_header(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.chosen_range()?;
        let s = self.repo.snapshot.as_ref().ok()?;
        let commits = self.listed_commits(s);
        let selected: Vec<&Commit> = self.commit_rows().chosen.iter().filter_map(|ix| commits.get(*ix)).collect();
        let reached = reachable_in_range(&selected);
        let (shown, left_out): (Vec<&Commit>, Vec<&Commit>) = selected.into_iter().partition(|c| reached.contains(&c.sha));
        let t = self.theme;
        let d = &t.definition;
        let noun = |n: usize| if n == 1 { "commit" } else { "commits" };
        let title = format!("Showing changes from {} {}", count(shown.len()), noun(shown.len()));
        let header = div().w_full().flex().flex_col().gap(px(6.)).child(sans(div(), &t, d.commit_title_size, d.commit_title_weight).child(title));
        if left_out.is_empty() {
            return Some(header);
        }
        let link = sans(div(), &t, 12., 400)
            .id("unreachable-commits")
            .cursor_pointer().dims()
            .text_color(t.col(d.link))
            .child(format!("{} unreachable {}", count(left_out.len()), noun(left_out.len())))
            .on_click(cx.listener(|this, _, _, cx| {
                this.repo.reachability = if this.repo.reachability.is_some() { None } else { Some(false) };
                cx.notify();
            }));
        let popover = self.repo.reachability.map(|shows_reachable| {
            let listed = if shows_reachable { &shown } else { &left_out };
            deferred(self.reachability_card(shows_reachable, listed, cx)).with_priority(1)
        });
        Some(
            header.child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(icon(Icon::Info, 12., t.col(d.text3)))
                    .child(link)
                    .child(sans(div(), &t, 12., 400).text_color(t.col(d.text3)).child("not included."))
                    .children(popover),
            ),
        )
    }

    fn reachability_card(&self, shows_reachable: bool, listed: &[&Commit], cx: &mut Context<Self>) -> Stateful {
        let t = self.theme;
        let d = &t.definition;
        let pill = crate::motion::Pill::new("reach-pill", t.col(d.background), card_shadow(&t));
        let mut tabs = div().h(px(metrics::control::REGULAR)).p(px(2.)).flex().flex_none().rounded_full().bg(t.col(d.field));
        for (ix, (id, label, value)) in [("unreachable-tab", "Unreachable", false), ("reachable-tab", "Reachable", true)].into_iter().enumerate() {
            let is_chosen = value == shows_reachable;
            tabs = tabs.child(
                sans(div(), &t, 13., 600)
                    .id(id)
                    .px(px(12.))
                    .h_full()
                    .flex()
                    .items_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_color(t.col(if is_chosen { d.text } else { d.text2 }))
                    .when(is_chosen, |s| s.child(pill.mark(ix)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.repo.reachability = Some(value);
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        let tabs = div().relative().flex_none().rounded_full().bg(t.col(d.field)).child(pill).child(tabs.bg(gpui::transparent_black()));
        let one = listed.len() == 1;
        let (will, noun, pronoun) = (if shows_reachable { "will" } else { "will not" }, if one { "commit" } else { "commits" }, if one { "it's" } else { "they're" });
        let isnt = if shows_reachable { "" } else { "not " };
        let message = format!("You {will} see changes from the following {noun} because {pronoun} {isnt}in the ancestry path of the most recent commit in your selection.");
        let rows = listed.iter().map(|c| {
            let summary = if c.summary.is_empty() { "Empty commit message".into() } else { espalier_core::rich_text::emojified(&c.summary) };
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(mono(div(), &t, 11., 400).flex_shrink_0().text_color(t.col(d.text3)).child(c.sha.get(..7).unwrap_or(&c.sha).to_string()))
                .child(div().min_w_0().truncate().child(summary))
        });
        div()
            .id("reachability")
            .absolute()
            .top(px(22.))
            .left_0()
            .w(px(360.))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .border_1()
            .border_color(t.col(d.line))
            .shadow(card_shadow(&t))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.repo.reachability = None;
                cx.notify();
            }))
            .child(sans(div(), &t, 13., 600).child("Commit Reachability"))
            .child(div().flex().child(tabs))
            .child(sans(div(), &t, 12., 400).text_color(t.col(d.text2)).child(message))
            .child(div().id("reachability-commits").max_h(px(220.)).overflow_y_scroll().flex().flex_col().gap(px(4.)).children(rows))
    }

    /// Why selected commits that aren't next to each other show no changes.
    pub(crate) fn apart_note(&self) -> Div {
        const SUGGESTIONS: [&str; 4] = [
            "Select one commit, or a range of adjacent commits, to see their changes.",
            "Drag the commits to a branch in the sidebar to cherry-pick them.",
            "Drag the commits within the history to squash or reorder them.",
            "Right-click the commits for more options.",
        ];
        let t = &self.theme;
        let d = &t.definition;
        div()
            .size_full()
            .p(px(16.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(div().size(px(44.)).rounded_full().flex().items_center().justify_center().bg(t.col(d.field)).child(icon(Icon::Worktrees, 20., t.col(d.text2))))
            .child(sans(div(), t, 13., 600).child("Can't Show Changes"))
            .child(
                sans(div(), t, 12., 400)
                    .w(px(360.))
                    .text_color(t.col(d.text2))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child("The selected commits aren't next to each other in the history. You can:")
                    .children(SUGGESTIONS.map(|text| div().flex().gap(px(8.)).child("•").child(div().flex_1().min_w_0().child(text)))),
            )
    }

    /// Gives the keys to the place's list when nothing else has them.
    pub(crate) fn focus_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = match self.repo.place {
            Place::Changes if self.shows_all_work() => return,
            Place::Changes => &self.lists.changes,
            Place::Stash(_) | Place::PullRequest(_) => return,
            _ => &self.lists.commits,
        };
        // The keys may still be in a list of the place shown before.
        let is_elsewhere = match self.repo.place {
            Place::Changes => self.lists.commits.is_focused(window) || self.lists.files.is_focused(window),
            _ => self.lists.changes.is_focused(window),
        };
        if self.repo.sheet.is_none() && !self.shows_prompt() && self.shows_repository() && (is_elsewhere || window.focused(cx).is_none()) {
            let list = list.clone();
            window.focus(&list, cx);
        }
    }
}

type Stateful = gpui::Stateful<Div>;

/// "Squash Pushed Commits?"
pub(crate) fn rewrite_question(name: &str, action: Confirmed) -> Question {
    let commits = if name == "Amend" { "Commit" } else { "Commits" };
    Question {
        title: format!("{name} Pushed {commits}?"),
        message: format!(
            "This branch has already been pushed. After the {}, you'll need to force push it, which rewrites its history on the remote and may cause problems for others working on it.",
            name.to_lowercase()
        ),
        button: format!("{name} Anyway"),
        action,
    }
}

/// The lists that take the keys.
pub struct ListFocus {
    pub changes: gpui::FocusHandle,
    pub commits: gpui::FocusHandle,
    pub files: gpui::FocusHandle,
}

impl ListFocus {
    pub fn new(cx: &mut gpui::App) -> Self {
        Self { changes: cx.focus_handle(), commits: cx.focus_handle(), files: cx.focus_handle() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use espalier_git::CommitIdentity;

    fn commit(sha: &str, parents: &[&str], body: &str) -> Commit {
        let who = || CommitIdentity { name: "Joe Bloggs".into(), email: "joe@example.com".into(), seconds: 0 };
        Commit {
            sha: sha.into(),
            short_sha: sha.into(),
            summary: format!("Commit {sha}"),
            body: body.into(),
            author: who(),
            committer: who(),
            parent_shas: parents.iter().map(|p| p.to_string()).collect(),
            trailers: Vec::new(),
            tags: Vec::new(),
        }
    }

    fn check(commits: &[Commit], moving: &[&str], target: Option<&str>) -> RewriteCheck {
        let moving: Vec<String> = moving.iter().map(|s| s.to_string()).collect();
        check_rewrite(&moving, target, &commits[0].sha, |sha| commits.iter().find(|c| c.sha == sha))
    }

    #[test]
    fn a_rewrite_stays_on_the_branchs_line_above_merges() {
        // f and e are on top of the merge d, which brought in x.
        let commits = [
            commit("f", &["e"], ""),
            commit("e", &["d"], ""),
            commit("d", &["c", "x"], ""),
            commit("x", &["b"], ""),
            commit("c", &["b"], ""),
            commit("b", &[], ""),
            commit("other", &["b"], ""),
        ];
        // Whatever order they're given in, the newest comes first.
        assert_eq!(check(&commits, &["e", "f"], None), RewriteCheck::Allowed { commits: vec!["f".into(), "e".into()], oldest: "e".into() });
        assert_eq!(check(&commits, &["f"], Some("e")), RewriteCheck::Allowed { commits: vec!["f".into()], oldest: "e".into() });
        let merge = RewriteCheck::Merge { sha: "d".into(), summary: "Commit d".into() };
        assert_eq!(check(&commits, &["f"], Some("c")), merge);
        assert_eq!(check(&commits, &["d"], None), merge);
        // A commit the merge brought in.
        assert_eq!(check(&commits, &["f", "x"], None), merge);
        assert_eq!(check(&commits, &["f", "other"], None), RewriteCheck::Unavailable);
        assert_eq!(check(&commits, &["gone"], None), RewriteCheck::Unavailable);
        assert_eq!(check(&commits, &[], None), RewriteCheck::Unavailable);
    }

    #[test]
    fn a_squash_keeps_every_message_but_its_co_authors() {
        let onto = commit("a", &[], "Why a.\n\nCo-Authored-By: Ann <ann@example.com>");
        let (b, c) = (commit("b", &["a"], ""), commit("c", &["b"], "Why c."));
        assert_eq!(squashed_description(&[&b, &c], &onto), "Why a.\n\nCommit b\n\nCommit c\n\nWhy c.");
    }

    #[test]
    fn a_ranges_diff_has_the_newest_commits_ancestors() {
        // b is on another line, between a and c in the list.
        let (c, b, a) = (commit("c", &["a"], ""), commit("b", &["root"], ""), commit("a", &["root"], ""));
        assert_eq!(reachable_in_range(&[&c, &b, &a]), HashSet::from(["a".to_string(), "c".to_string()]));
    }
}
