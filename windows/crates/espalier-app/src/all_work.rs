// Changes' All Work scope (AllWork.swift, AllWorkModel.swift): everything on
// the branch that isn't in its base, as one list of files to read, each led
// by a viewed mark, and the selected one's diff from the merge base. Shown by
// Branch ▸ Show All Work and Home's Review step; Done goes back to the
// uncommitted changes.

use crate::motion::Washed;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use espalier_git::{all_work, AllWork, AllWorkComparison, AllWorkFile, AppFileStatusKind, DiffSource, ExecOptions};
use gpui::{canvas, div, point, prelude::*, px, uniform_list, AnyElement, Context, Div, PathBuilder};

use crate::changes::{row_height, row_inset, row_name_weight, row_spacing, ROW_PADDING};
use crate::detail::split_path;
use crate::diff_view::{DiffPane, DiffPlace};
use crate::formatting::count;
use crate::menu::{MenuAction, MenuEntry};
use crate::style::{sans, ThemeExt};
use crate::views::{MainWindow, Place};
use espalier_theme::text_style;

const LINE_SPACING: f32 = 4.;
const BAR_SPACING: f32 = 3.;
const BAR_HEIGHT: f32 = 4.;
const TRACK_OPACITY: f32 = 0.18;
/// The dot after the name of a file with uncommitted changes.
const DOT_SIZE: f32 = 7.;

/// The files marked viewed, by worktree then path, with the content each
/// had when it was marked.
type Marks = BTreeMap<String, BTreeMap<String, String>>;

/// What a comparison was read for. It's read again when this changes.
#[derive(Clone, PartialEq, Eq)]
struct Key {
    path: PathBuf,
    head: String,
    base: (String, String),
    /// The refresh the files are from; None while only the comparison is
    /// needed.
    files_at: Option<u64>,
}

#[derive(Default)]
pub(crate) struct AllWorkState {
    comparison: Option<AllWorkComparison>,
    files: Vec<AllWorkFile>,
    /// All Work was chosen. It shows while it's available.
    is_chosen: bool,
    selected: Option<String>,
    pub(crate) diff: DiffPane,
    key: Option<Key>,
    marks: Option<Marks>,
}

impl AllWorkState {
    fn selected_file(&self) -> Option<&AllWorkFile> {
        let path = self.selected.as_ref()?;
        self.files.iter().find(|f| f.file.path == *path)
    }
}

fn marks_file() -> Option<PathBuf> {
    crate::store::data_dir().map(|d| d.join("viewed-marks.json"))
}

/// The file viewed next after `path`: the first not viewed after it, else
/// the first from the top.
fn next_not_viewed<'a>(files: &'a [AllWorkFile], path: &str, is_viewed: impl Fn(&AllWorkFile) -> bool) -> Option<&'a str> {
    let ix = files.iter().position(|f| f.file.path == path)?;
    files[ix + 1..].iter().chain(&files[..ix]).find(|f| !is_viewed(f)).map(|f| f.file.path.as_str())
}

/// "3 commits and uncommitted changes".
fn summary(commits: usize, has_uncommitted: bool) -> String {
    let counted = format!("{} {}", count(commits), if commits == 1 { "commit" } else { "commits" });
    match (commits > 0, has_uncommitted) {
        (true, true) => format!("{counted} and uncommitted changes"),
        (true, false) => counted,
        (false, true) => "Uncommitted changes".into(),
        (false, false) => "No changes".into(),
    }
}

impl MainWindow {
    // MARK: Scope

    pub(crate) fn can_show_all_work(&self) -> bool {
        let Ok(s) = &self.repo.snapshot else { return false };
        let has_commits = self.repo.all_work.comparison.as_ref().is_some_and(|c| c.commit_count > 0);
        has_commits && s.in_progress.is_none() && !s.status.files.iter().any(|f| f.status.kind() == AppFileStatusKind::Conflicted)
    }

    pub(crate) fn shows_all_work(&self) -> bool {
        self.repo.all_work.is_chosen && self.can_show_all_work()
    }

    /// Goes to All Work, or back to the uncommitted changes.
    pub(crate) fn choose_all_work(&mut self, is_chosen: bool, cx: &mut Context<Self>) {
        if self.repo.all_work.is_chosen != is_chosen {
            self.repo.all_work.is_chosen = is_chosen;
            if !is_chosen {
                self.repo.all_work.files.clear();
                self.repo.all_work.selected = None;
                self.repo.all_work.diff.clear();
            }
        }
        cx.notify();
    }

    pub(crate) fn toggle_all_work(&mut self, cx: &mut Context<Self>) {
        if self.repo.place == Place::Changes && self.shows_all_work() {
            self.choose_all_work(false, cx);
        } else {
            self.show_place(Place::Changes, cx);
            self.choose_all_work(true, cx);
        }
    }

    // MARK: Reading

    /// The branch the current one is compared with, and its commit: the
    /// default branch, or on that branch, its upstream.
    fn all_work_base(&self) -> Option<(String, String)> {
        let s = self.repo.snapshot.as_ref().ok()?;
        let current = s.status.current_branch.as_ref()?;
        if s.default_ref.as_deref() == Some(format!("refs/heads/{current}").as_str()) {
            return Some((s.status.current_upstream_branch.clone()?, s.upstream_tips.get(current)?.clone()));
        }
        s.base.as_ref().map(|base| (base.name.clone(), base.tip.clone()))
    }

    /// Reads the comparison again, off the main thread, when a branch moved,
    /// and the files after each refresh while they show.
    pub(crate) fn update_all_work(&mut self, cx: &mut Context<Self>) {
        let (Some(runtime), Ok(s)) = (self.runtime.clone(), &self.repo.snapshot) else { return };
        let key = s.status.current_tip.clone().zip(self.all_work_base()).map(|(head, base)| Key {
            path: self.repo.path.clone(),
            head,
            base,
            files_at: self.repo.all_work.is_chosen.then_some(self.repo.refresh.version()),
        });
        if key == self.repo.all_work.key {
            return;
        }
        self.repo.all_work.key = key.clone();
        let Some(key) = key else {
            self.take_all_work(None);
            return;
        };
        let changed = key.files_at.map(|_| s.status.files.clone());
        let read = key.clone();
        let task = cx.background_executor().spawn(async move {
            let (name, tip) = (&read.base.0, &read.base.1);
            all_work(&runtime, &read.path, (name, tip), changed.as_deref(), &ExecOptions::default())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.repo.all_work.key.as_ref() == Some(&key) {
                    this.take_all_work(result.ok().flatten());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn take_all_work(&mut self, read: Option<AllWork>) {
        let (comparison, files) = read.map_or((None, None), |r| (Some(r.comparison), r.files));
        let shown = self.repo.all_work.selected_file().cloned();
        let is_same_base = comparison.as_ref().map(|c| &c.merge_base) == self.repo.all_work.comparison.as_ref().map(|c| &c.merge_base);
        self.repo.all_work.comparison = comparison;
        let Some(files) = files else {
            self.repo.all_work.files.clear();
            self.repo.all_work.selected = None;
            self.repo.all_work.diff.clear();
            return;
        };
        self.repo.all_work.files = files;
        self.prune_marks();
        // The selected file stays while it's listed; else the first.
        if self.repo.all_work.selected_file().is_none() {
            self.repo.all_work.selected = self.repo.all_work.files.first().map(|f| f.file.path.clone());
        }
        if !is_same_base || shown.as_ref() != self.repo.all_work.selected_file() {
            self.load_all_work_diff();
        }
    }

    fn select_all_work(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.repo.all_work.selected.as_deref() != Some(path) {
            self.repo.all_work.selected = Some(path.to_string());
            self.load_all_work_diff();
        }
        cx.notify();
    }

    fn load_all_work_diff(&mut self) {
        let source = self.repo.all_work.selected_file().zip(self.repo.all_work.comparison.as_ref());
        match source.map(|(file, c)| DiffSource::Since { base: c.merge_base.clone(), file: file.file.clone() }) {
            Some(source) => self.load_diff(DiffPlace::AllWork, source),
            None => self.repo.all_work.diff.clear(),
        }
    }

    /// The files the search field leaves.
    fn visible_all_work(&self) -> Vec<&AllWorkFile> {
        self.repo.all_work.files.iter().filter(|f| self.matches_search(&f.file.path)).collect()
    }

    // MARK: Viewed marks

    fn worktree_key(&self) -> String {
        crate::work::key_of(&self.repo.path)
    }

    fn is_viewed(&self, file: &AllWorkFile) -> bool {
        let marks = self.repo.all_work.marks.as_ref().and_then(|m| m.get(&self.worktree_key()));
        marks.and_then(|m| m.get(&file.file.path)) == Some(&file.content_id)
    }

    /// Changes this worktree's marks, and saves them when they differ.
    fn change_marks(&mut self, change: impl FnOnce(&mut BTreeMap<String, String>)) {
        let key = self.worktree_key();
        let marks = self.repo.all_work.marks.get_or_insert_with(|| {
            let text = marks_file().and_then(|f| std::fs::read(f).ok());
            text.and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
        });
        let before = marks.get(&key).cloned().unwrap_or_default();
        let mut after = before.clone();
        change(&mut after);
        if after == before {
            return;
        }
        if after.is_empty() {
            marks.remove(&key);
        } else {
            marks.insert(key, after);
        }
        if let (Some(file), Ok(text)) = (marks_file(), serde_json::to_vec_pretty(marks)) {
            let _ = file.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(file, text);
        }
    }

    /// Drops the marks of files that changed since, or are no longer listed.
    fn prune_marks(&mut self) {
        let current: HashSet<(String, String)> = self.repo.all_work.files.iter().map(|f| (f.file.path.clone(), f.content_id.clone())).collect();
        self.change_marks(|marks| marks.retain(|path, id| current.contains(&(path.clone(), id.clone()))));
    }

    fn set_viewed(&mut self, file: &AllWorkFile, viewed: bool) {
        let (path, id) = (file.file.path.clone(), file.content_id.clone());
        self.change_marks(|marks| {
            if viewed {
                marks.insert(path, id);
            } else {
                marks.remove(&path);
            }
        });
    }

    /// Whether the selected file is viewed; None with none selected.
    pub(crate) fn selected_is_viewed(&self) -> Option<bool> {
        let shows = self.repo.place == Place::Changes && self.shows_all_work();
        self.repo.all_work.selected_file().filter(|_| shows).map(|f| self.is_viewed(f))
    }

    /// Marks the selected file viewed and goes on to the next that isn't,
    /// or takes its mark off.
    pub(crate) fn toggle_selected_viewed(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.repo.all_work.selected_file().cloned() else { return };
        let viewed = !self.is_viewed(&file);
        self.set_viewed(&file, viewed);
        if viewed {
            let next = next_not_viewed(&self.repo.all_work.files, &file.file.path, |f| self.is_viewed(f)).map(str::to_string);
            if let Some(next) = next {
                self.select_all_work(&next, cx);
            }
        }
        cx.notify();
    }

    // MARK: Drawing

    pub(crate) fn all_work_column(&self, cx: &mut Context<Self>) -> Div {
        let rows = self.visible_all_work().len();
        let list = uniform_list(
            "all-work-files",
            rows,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let files: Vec<AllWorkFile> = this.visible_all_work().into_iter().cloned().collect();
                let uncommitted: HashSet<String> =
                    this.changed_files().into_iter().flat_map(|f| [Some(f.path), f.old_path]).flatten().collect();
                range.filter_map(|ix| files.get(ix).map(|f| this.all_work_row(f, &uncommitted, cx))).collect()
            }),
        )
        .flex_1();
        div()
            .w(px(crate::views::changes_column_width()))
            .flex_shrink_0()
            .h_full()
            .child(self.card().size_full().child(self.all_work_header(rows, cx)).child(list))
    }

    fn all_work_header(&self, shown: usize, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let total = self.repo.all_work.files.len();
        let viewed = self.repo.all_work.files.iter().filter(|f| self.is_viewed(f)).count();
        let commits = self.repo.all_work.comparison.as_ref().map_or(0, |c| c.commit_count);
        let base = self.repo.all_work.comparison.as_ref().map(|c| format!("Compared with {}", c.base_name)).unwrap_or_default();
        let (title_size, title_weight) = if d.is_frost() { (13., 600) } else { (15., 700) };
        let accent = t.col(d.palette.accent);
        let progress = if total > 0 { viewed as f32 / total as f32 } else { 0. };
        let secondary = || sans(div(), &t, text_style::CALLOUT, 400).text_color(t.col(d.text2));
        div()
            .min_h(px(d.pane_header_height()))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(LINE_SPACING))
            .when(d.is_frost(), |h| h.border_b_1().border_color(t.col(d.line)))
            .px(px(row_inset(&t) + ROW_PADDING))
            .py(px(9.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(sans(div(), &t, d.section_label_size, d.section_label_weight).text_color(t.col(d.text2)).child("All Work"))
                    .child(
                        self.small_button("all-work-done", "Done")
                            .tooltip(crate::tooltip::tooltip(&t, "Back to the uncommitted changes"))
                            .on_click(cx.listener(|this, _, _, cx| this.choose_all_work(false, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(sans(div().flex_1().min_w_0().truncate(), &t, title_size, title_weight).child(crate::changes::header_title(shown, total)))
                    .child(secondary().flex_shrink_0().child(format!("{} of {} viewed", count(viewed), count(total)))),
            )
            .child(
                secondary()
                    .id("all-work-summary")
                    .truncate()
                    .tooltip(crate::tooltip::tooltip(&t, &base))
                    .child(summary(commits, !self.changed_files().is_empty())),
            )
            .child(
                div()
                    .mt(px(BAR_SPACING))
                    .h(px(BAR_HEIGHT))
                    .w_full()
                    .rounded_full()
                    .bg(accent.opacity(TRACK_OPACITY))
                    .when(viewed > 0, |bar| bar.child(div().h_full().min_w(px(BAR_HEIGHT)).w(gpui::relative(progress)).rounded_full().bg(accent))),
            )
    }

    fn all_work_row(&self, item: &AllWorkFile, uncommitted: &HashSet<String>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let file = &item.file;
        let is_selected = self.repo.all_work.selected.as_deref() == Some(file.path.as_str());
        let is_uncommitted = uncommitted.contains(&file.path) || file.old_path.as_ref().is_some_and(|p| uncommitted.contains(p));
        let (name, dir) = split_path(&file.path);
        let label = |text: String| sans(div().ml(px(6.)).min_w_0().truncate(), &t, 12., 400).text_color(t.col(d.text3)).child(text);
        let counts = match (file.added, file.deleted) {
            (Some(added), Some(deleted)) => Some((added, deleted)),
            _ if file.kind == AppFileStatusKind::Untracked => self.repo.snapshot.as_ref().ok().and_then(|s| s.line_counts.get(&file.path)).copied(),
            _ => None,
        };
        let (path, marked) = (file.path.clone(), item.clone());
        let full = self.repo.path.join(file.path.replace('/', "\\"));
        let is_deleted = file.kind == AppFileStatusKind::Deleted;
        let relative = file.path.replace('/', "\\");
        let row = div()
            .id(gpui::ElementId::Name(format!("all-work-{}", file.path).into()))
            .h(px(row_height(&t)))
            .w_full()
            .px(px(ROW_PADDING))
            .flex()
            .items_center()
            .rounded(px(d.radii.row))
            .child(
                self.viewed_mark(self.is_viewed(item))
                    .id(gpui::ElementId::Name(format!("viewed-{}", file.path).into()))
                    .cursor_pointer().dims()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.set_viewed(&marked, !this.is_viewed(&marked));
                        cx.notify();
                    })),
            )
            .child(div().w(px(row_spacing(&t))).flex_shrink_0())
            .child(self.status_tile(file.kind, crate::changes::ROW_TILE))
            .child(div().w(px(row_spacing(&t))).flex_shrink_0())
            .child(sans(div().flex_shrink_0().max_w(px(220.)).truncate(), &t, 13., row_name_weight(&t)).child(name.to_string()))
            .when(is_uncommitted, |row| row.child(div().ml(px(6.)).size(px(DOT_SIZE)).flex_shrink_0().rounded_full().bg(t.col(d.modified))))
            .children(file.old_path.as_ref().map(|old| label(format!("← {}", split_path(old).0))))
            .children((!dir.is_empty()).then(|| label(dir.to_string())))
            .child(div().flex_1().min_w(px(8.)))
            .children(counts.map(|(added, deleted)| self.row_count_pills(added, deleted)));
        let row = if is_selected { row.bg(t.col(d.selection)) } else { row.row_wash(t.col(d.hover)) };
        let row = row.on_click(cx.listener(move |this, _, _, cx| this.select_all_work(&path, cx))).on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                let mut entries = vec![
                    MenuEntry::item("Copy File Path", MenuAction::Copy(full.display().to_string())),
                    MenuEntry::item("Copy Relative File Path", MenuAction::Copy(relative.clone())),
                ];
                if !is_deleted {
                    entries.extend([MenuEntry::Separator, MenuEntry::item("Show in Explorer", MenuAction::ShowInExplorer(full.clone()))]);
                }
                this.open_menu(event.position, entries, cx);
            }),
        );
        div().w_full().px(px(row_inset(&t))).child(row).into_any_element()
    }

    /// A round check, so it never reads as the square include checkbox: a
    /// ring, or a filled disc with a white check.
    fn viewed_mark(&self, is_on: bool) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let side = crate::changes::checkbox_side(&t);
        let base = div().size(px(side)).flex_shrink_0().rounded_full();
        if !is_on {
            return if d.is_frost() { base.border_1() } else { base.border(px(1.75)) }.border_color(t.col(d.line2));
        }
        let width = if d.is_frost() { 1.75 } else { 2.25 };
        base.bg(t.col(d.add)).child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let at = |x: f32, y: f32| point(bounds.origin.x + bounds.size.width * x, bounds.origin.y + bounds.size.height * y);
                    let mut builder = PathBuilder::stroke(px(width)).with_style(gpui::PathStyle::Stroke(gpui::StrokeOptions {
                        line_width: width,
                        line_cap: gpui::LineCap::Round,
                        line_join: gpui::LineJoin::Round,
                        ..Default::default()
                    }));
                    builder.move_to(at(0.29, 0.52));
                    builder.line_to(at(0.44, 0.67));
                    builder.line_to(at(0.72, 0.35));
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, gpui::white());
                    }
                },
            )
            .size_full(),
        )
    }

    pub(crate) fn all_work_diff_card(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let card = self.card().flex_1().min_w_0();
        let Some(item) = self.repo.all_work.selected_file() else {
            let note = match &self.repo.all_work.comparison {
                Some(c) if self.repo.all_work.files.is_empty() => format!("No changes since {}", c.base_name),
                _ => "Select a file to see its changes".into(),
            };
            let note = sans(div(), &t, text_style::BODY, 400).text_color(t.col(t.definition.text2)).child(note);
            return card.child(div().size_full().flex().items_center().justify_center().child(note));
        };
        let title = if self.is_viewed(item) { "Mark Not Viewed" } else { "Mark Viewed" };
        let button = self
            .small_button("mark-viewed", title)
            .gap(px(8.))
            .child(self.key_cap(&crate::commands::shortcut_label("ctrl-alt-v")))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_selected_viewed(cx)));
        let file = &item.file;
        let full = self.repo.path.join(&file.path);
        let open = full.exists().then_some(full);
        let header = self.diff_header(DiffPlace::AllWork, (&file.path, file.old_path.as_deref(), file.kind), button.into_any_element(), open, cx);
        card.child(header).child(self.diff_body(DiffPlace::AllWork, None, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use espalier_git::CommittedFile;

    #[test]
    fn viewing_goes_on_to_the_next_file_not_viewed_around_the_end() {
        let file = |path: &str| AllWorkFile {
            file: CommittedFile { path: path.into(), old_path: None, kind: AppFileStatusKind::Modified, added: None, deleted: None, is_submodule: false },
            content_id: String::new(),
        };
        let files = [file("a"), file("b"), file("c")];
        assert_eq!(next_not_viewed(&files, "b", |f| f.file.path == "b"), Some("c"));
        assert_eq!(next_not_viewed(&files, "b", |f| f.file.path != "a"), Some("a"));
        assert_eq!(next_not_viewed(&files, "b", |_| true), None);
    }
}
