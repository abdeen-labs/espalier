// Preview Pull Request (PreviewPullRequestSheet.swift): what the current
// branch would bring to a base branch, before there's a pull request: its
// commits, files and diffs since the two parted, and whether it merges
// cleanly.

use crate::motion::Washed;
use std::rc::Rc;

use espalier_git::{ahead_behind, mergeability, DiffSource, pull_request_changes, ExecOptions, Mergeability, RangeChanges};
use espalier_theme::{metrics, text_style};
use gpui::{div, prelude::*, px, uniform_list, AnyElement, Context, Div};

use crate::branches::Sheet;
use crate::detail::split_path;
use crate::diff_view::DiffPlace;
use crate::icons::{icon, Icon};
use crate::new_pull_request::BasePick;
use crate::style::{card_shadow, sans, ThemeExt};
use crate::views::MainWindow;

const WIDTH: f32 = 960.;
const HEIGHT: f32 = 640.;
const PADDING: f32 = 24.;
const TILE_SIZE: f32 = 20.;

/// Whether the branches merge.
#[derive(Clone, Copy, PartialEq)]
enum Merge {
    Checking,
    Known(Mergeability),
}

#[derive(Clone)]
pub struct Preview {
    commits: u32,
    /// None when the branches have no history in common.
    changes: Option<Rc<RangeChanges>>,
}

#[derive(Clone)]
pub struct PreviewSheet {
    pub(crate) pick: BasePick,
    head: String,
    head_sha: String,
    preview: Option<Result<Preview, String>>,
    merge: Option<Merge>,
    selected: Option<usize>,
}

impl PreviewSheet {
    fn loaded(&self) -> Option<&Preview> {
        self.preview.as_ref()?.as_ref().ok()
    }

    /// The commits it would bring: none from an unrelated history.
    fn commits(&self) -> u32 {
        self.loaded().filter(|p| p.changes.is_some()).map_or(0, |p| p.commits)
    }
}

fn merge_message(merge: Merge) -> (&'static str, &'static str) {
    match merge {
        Merge::Checking => ("Checking mergeability…", "You can still create the pull request."),
        Merge::Known(Mergeability::Clean) => ("Able to merge.", "These branches can be automatically merged."),
        Merge::Known(Mergeability::Conflicts(_)) => ("Can't automatically merge.", "You can still create the pull request."),
        Merge::Known(Mergeability::Unrelated) => ("Error checking merge status.", "These branches have unrelated histories and can't be merged"),
    }
}

impl MainWindow {
    pub(crate) fn open_preview(&mut self, cx: &mut Context<Self>) {
        let (Some(runtime), Ok(s)) = (self.runtime.clone(), &self.repo.snapshot) else { return };
        let (Some(head), Some(head_sha)) = (s.status.current_branch.clone(), s.status.current_tip.clone()) else { return };
        let Some(pick) = self.base_pick(&runtime, cx) else { return };
        self.repo.sheet = Some(Sheet::PreviewPullRequest(Box::new(PreviewSheet { pick, head, head_sha, preview: None, merge: None, selected: None })));
        self.load_preview(cx);
    }

    /// Reads what the branch would bring to the base chosen, off the main
    /// thread, then whether it merges.
    pub(crate) fn load_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_diff.clear();
        let Some(runtime) = self.runtime.clone() else { return };
        let Some(Sheet::PreviewPullRequest(sheet)) = &mut self.repo.sheet else { return };
        (sheet.preview, sheet.merge, sheet.selected) = (None, None, None);
        cx.notify();
        let Some(base) = sheet.pick.sha_of(sheet.pick.base.as_ref()).map(String::from) else { return };
        let (path, head, asked) = (self.repo.path.clone(), sheet.head_sha.clone(), (sheet.pick.base.clone(), sheet.head_sha.clone()));
        let is_asked = move |sheet: &PreviewSheet| (&sheet.pick.base, &sheet.head_sha) == (&asked.0, &asked.1);
        let (git, folder, ours, theirs) = (runtime.clone(), path.clone(), base.clone(), head.clone());
        let read = cx.background_executor().spawn(async move {
            let options = ExecOptions::default();
            let (commits, _) = ahead_behind(&git, &folder, &ours, &theirs, &options)?;
            let changes = pull_request_changes(&git, &folder, &theirs, &[ours], &options)?;
            Ok::<_, espalier_git::GitError>((commits, changes))
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let checks = this.update(cx, |this, cx| {
                let Some(Sheet::PreviewPullRequest(sheet)) = &mut this.repo.sheet else { return false };
                if !is_asked(sheet) {
                    return false;
                }
                sheet.preview = Some(result.map(|(commits, changes)| Preview { commits, changes: changes.map(Rc::new) }).map_err(|e| e.to_string()));
                sheet.merge = match sheet.loaded() {
                    Some(Preview { changes: None, .. }) => Some(Merge::Known(Mergeability::Unrelated)),
                    Some(_) if sheet.commits() > 0 => Some(Merge::Checking),
                    _ => None,
                };
                let checks = sheet.merge == Some(Merge::Checking);
                this.select_preview_file(0);
                cx.notify();
                checks
            });
            if !checks.unwrap_or(false) {
                return;
            }
            let merge = cx.background_executor().spawn(async move { mergeability(&runtime, &path, &base, &head, &ExecOptions::default()) }).await;
            this.update(cx, |this, cx| {
                if let Some(Sheet::PreviewPullRequest(sheet)) = &mut this.repo.sheet {
                    if is_asked(sheet) {
                        sheet.merge = merge.ok().map(Merge::Known);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn select_preview_file(&mut self, ix: usize) {
        let Some(Sheet::PreviewPullRequest(sheet)) = &mut self.repo.sheet else { return };
        let Some(changes) = sheet.loaded().and_then(|p| p.changes.clone()) else { return };
        let Some(file) = changes.files.files.get(ix) else { return };
        sheet.selected = Some(ix);
        let source = DiffSource::Range { base: changes.base.clone(), head: changes.head.clone(), file: file.clone() };
        self.load_diff(DiffPlace::Preview, source);
    }

    pub(crate) fn can_create_from_preview(&self, sheet: &PreviewSheet) -> bool {
        self.current_pull_request().is_some() || sheet.commits() > 0
    }

    /// The Create Pull Request sheet with the base chosen here, or the
    /// branch's pull request on GitHub.
    pub(crate) fn create_from_preview(&mut self, sheet: Box<PreviewSheet>, cx: &mut Context<Self>) {
        if !self.can_create_from_preview(&sheet) {
            self.repo.sheet = Some(Sheet::PreviewPullRequest(sheet));
            return;
        }
        self.preview_diff.clear();
        match self.current_pull_request().and_then(|p| self.pull_request_url(p.number)) {
            Some(url) => cx.open_url(&url),
            None => self.create_pull_request(sheet.pick.base, cx),
        }
    }

    // MARK: - Drawing

    pub(crate) fn preview_layer(&self, sheet: &PreviewSheet, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let hairline = || div().h(px(1.)).flex_shrink_0().bg(t.col(d.line));
        let card = div()
            .id("sheet")
            .w(px(WIDTH))
            .max_w_full()
            .h(px(HEIGHT))
            .max_h_full()
            .flex()
            .flex_col()
            .rounded(px(22.))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.preview_header(sheet, cx))
            .child(hairline())
            .child(self.preview_changes(sheet, cx))
            .child(hairline())
            .child(self.preview_footer(sheet, cx));
        self.over_scrim(card, cx)
    }

    fn preview_header(&self, sheet: &PreviewSheet, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let word = |text: String| sans(div().flex_shrink_0(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child(text);
        let commits = sheet.commits();
        let plural = if commits == 1 { "" } else { "s" };
        let line = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(word(format!("Merge {} commit{plural} into", crate::formatting::count(commits as usize))))
            .child(self.base_button(&sheet.pick, cx))
            .child(word("from".into()))
            .child(div().min_w_0().flex().items_center().child(self.head_capsule(&sheet.head)).child(word(".".into())));
        let lines = sheet.loaded().filter(|_| commits > 0).and_then(|p| p.changes.as_ref()).map(|changes| {
            let count = |n: u32| crate::formatting::count(n as usize);
            let text = format!("{} added lines, {} removed lines", count(changes.files.lines_added), count(changes.files.lines_deleted));
            sans(div(), &t, text_style::SUBHEADLINE, 400).text_color(t.col(d.text3)).child(text)
        });
        div()
            .p(px(PADDING))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(sans(div(), &t, 17., 600).text_color(t.col(d.text)).child("Preview Pull Request"))
            .child(line)
            .children(lines)
    }

    fn preview_changes(&self, sheet: &PreviewSheet, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let area = div().flex_1().min_h_0().w_full().flex();
        let message = |glyph: Icon, title: &str, text: &str| {
            let tint = (glyph == Icon::StatusWarning).then_some(d.modified);
            self.plain_message(glyph, title, Some(text), tint, None).size_full()
        };
        let Some(base) = &sheet.pick.base else {
            return area.child(message(Icon::PullRequest, "Could not find a default branch to compare against.", "Select a base branch above."));
        };
        let preview = match &sheet.preview {
            None => return area.items_center().justify_center().child(self.spinner(20.)),
            Some(Err(error)) => return area.child(message(Icon::StatusWarning, "Couldn't Load Changes", error)),
            Some(Ok(preview)) => preview,
        };
        let head = &sheet.head;
        let Some(changes) = preview.changes.clone() else {
            return area.child(message(Icon::PullRequest, "There are no changes.", &format!("{base} and {head} are entirely different commit histories.")));
        };
        if sheet.commits() == 0 {
            return area.child(message(Icon::PullRequest, "There are no changes.", &format!("{base} is up to date with all commits from {head}.")));
        }
        let selected = sheet.selected;
        let heading = div()
            .h(px(d.pane_header_height()))
            .flex_shrink_0()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(sans(div(), &t, d.section_label_size, d.section_label_weight).child("Changed Files"))
            .child(sans(div(), &t, 11., 500).text_color(t.col(d.text3)).child(crate::formatting::count(changes.files.files.len())));
        let listed = changes.clone();
        let list = uniform_list(
            "preview-files",
            changes.files.files.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let t = this.theme;
                let d = &t.definition;
                range
                    .map(|ix| {
                        let file = &listed.files.files[ix];
                        let (path, opened) = (file.path.clone(), file.path.clone());
                        let is_selected = selected == Some(ix);
                        let row = div()
                            .id(("preview-file", ix))
                            .h(px(if d.is_frost() { 30. } else { 34. }))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(d.radii.row))
                            .when(is_selected, |r| r.bg(t.col(d.selection)))
                            .when(!is_selected, |r| r.row_wash(t.col(d.hover)))
                            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    return this.open_committed_file(&opened);
                }
                                this.select_preview_file(ix);
                                cx.notify();
                            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    this.select_preview_file(ix);
                    let entries = this.file_menu_in(DiffPlace::Preview, &path);
                    this.open_menu(event.position, entries, cx);
                }),
            )
                            .child(this.status_tile(file.kind, TILE_SIZE))
                            .child(sans(div().flex_1().min_w_0().truncate(), &t, 13., 500).child(split_path(&file.path).0.to_string()))
                            .child(this.line_counts(file.added, file.deleted));
                        div().w_full().px(px(8.)).child(row).into_any_element()
                    })
                    .collect()
            }),
        )
        .flex_1();
        let column = div()
            .w(px(metrics::columns::COMMIT_FILE_LIST.ideal))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(t.col(d.line))
            .child(heading)
            .child(list);
        let mut diff = div().flex_1().min_w_0().h_full().flex().flex_col();
        if let Some(file) = selected.and_then(|ix| changes.files.files.get(ix)) {
            let counts = self.count_pills(file.added.unwrap_or(0), file.deleted.unwrap_or(0)).into_any_element();
            diff = diff
                .child(self.diff_header(DiffPlace::Preview, (&file.path, file.old_path.as_deref(), file.kind), counts, None, cx))
                .child(self.diff_body(DiffPlace::Preview, None, cx));
        }
        area.child(column).child(diff)
    }

    fn preview_footer(&self, sheet: &PreviewSheet, cx: &mut Context<Self>) -> Div {
        use espalier_github::Tone;
        let t = self.theme;
        let d = &t.definition;
        let status = sheet.merge.map(|merge| {
            let glyph = match merge {
                Merge::Checking => self.spinner(14.),
                Merge::Known(Mergeability::Clean) => self.checks_glyph(Tone::Success, 14.).into_any_element(),
                Merge::Known(Mergeability::Conflicts(_)) => icon(Icon::StatusWarning, 14., t.col(d.modified)).into_any_element(),
                Merge::Known(Mergeability::Unrelated) => self.checks_glyph(Tone::Failure, 14.).into_any_element(),
            };
            let (title, text) = merge_message(merge);
            let words = div()
                .min_w_0()
                .flex()
                .flex_wrap()
                .gap_x(px(4.))
                .child(sans(div(), &t, text_style::CALLOUT, 600).text_color(t.col(d.text)).child(title))
                .child(sans(div(), &t, text_style::CALLOUT, 400).text_color(t.col(d.text2)).child(text));
            div().min_w_0().flex().items_center().gap(px(8.)).child(div().flex_shrink_0().child(glyph)).child(words)
        });
        let label = if self.current_pull_request().is_some() { "View Pull Request" } else { "Create Pull Request" };
        let can_create = self.can_create_from_preview(sheet);
        div()
            .flex_shrink_0()
            .px(px(PADDING))
            .py(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .children(status)
            .child(div().flex_1().min_w(px(12.)))
            .child(self.sheet_button("cancel-sheet", "Cancel".into(), false, cx.listener(|this, _, _, cx| this.cancel_sheet(cx))))
            .child(div().when(!can_create, |b| b.opacity(0.45)).child(self.sheet_button("confirm-sheet", label.into(), true, cx.listener(|this, _, _, cx| this.confirm_sheet(cx)))))
    }
}
