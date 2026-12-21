// The selected commit's pane (History/CommitDetail): its header on a card
// (the author's big avatar beside the title, a byline, the SHA as a pill,
// then the body), and under it the changed files beside the selected
// file's diff.

use std::rc::Rc;

use espalier_git::{AppFileStatusKind, Commit, DiffLineKind, FileDiff};
use espalier_theme::{Dynamic, Theme};
use gpui::{div, prelude::*, px, uniform_list, AnyElement, Context, Div, Hsla};

use crate::icons::{icon, Icon};
use crate::repo::RepoSnapshot;
use crate::style::{card_shadow, mono, sans, ThemeExt};
use crate::views::{relative_time, MainWindow};

/// Metrics.CommitDetail, for the card header.
pub(crate) const CARD_PADDING: f32 = 16.0;
pub(crate) const OUTER_PADDING: f32 = 12.0;
const AVATAR_SIZE: f32 = 44.0;
const AVATAR_SPACING: f32 = 14.0;
const TITLE_SPACING: f32 = 6.0;
const BODY_SPACING: f32 = 12.0;
const SHA_PILL_HEIGHT: f32 = 26.0;
/// The pane headers over the files and the diff (Default's).
pub(crate) const HEADER_HEIGHT: f32 = 46.0;
pub(crate) const HEADER_PADDING: f32 = 14.0;
/// File rows (Metrics.FileList: 34 at the default text size) and their tile.
const FILE_ROW_HEIGHT: f32 = 34.0;
pub(crate) const TILE_SIZE: f32 = 20.0;
const TILE_RADIUS: f32 = 6.5;
const TILE_LETTER: f32 = 11.0;
const TILE_TINT: (f32, f32) = (0.2, 0.28);
pub(crate) const HEADER_TILE_SIZE: f32 = 24.0;
/// The joined line count pills.
pub(crate) const COUNT_PILL_HEIGHT: f32 = 22.0;
const COUNT_PILL_PADDING: f32 = 8.0;
const COUNT_PILL_SPACING: f32 = 2.0;
/// Diffs: code at 11.5 in lines 20 high (Metrics.Diff), and the gutter.
pub(crate) const DIFF_CODE_SIZE: f32 = 11.5;
pub(crate) const DIFF_LINE_HEIGHT: f32 = 20.0;
pub(crate) const GUTTER_NUMBER_PADDING: f32 = 8.0;
pub(crate) const GUTTER_NUMBER_SCALE: f32 = 11.0 / 11.5;
pub(crate) const GUTTER_TEXT_INSET: f32 = 4.0;
/// Diff line tints (DiffColors), before the theme's strength.
pub(crate) const ADDED_LINE: (f32, f32) = (0.075, 0.08);
pub(crate) const DELETED_LINE: (f32, f32) = (0.065, 0.08);
pub(crate) const CHANGED_NUMBER: f32 = 0.7;

/// The status tile's letter and color.
pub(crate) fn status_look(t: &Theme, kind: AppFileStatusKind) -> (&'static str, Dynamic) {
    let d = &t.definition;
    match kind {
        AppFileStatusKind::New | AppFileStatusKind::Untracked => ("A", d.add),
        AppFileStatusKind::Modified => ("M", d.modified),
        AppFileStatusKind::Deleted => ("D", d.delete),
        AppFileStatusKind::Renamed => ("R", d.renamed),
        AppFileStatusKind::Copied => ("C", d.renamed),
        AppFileStatusKind::Conflicted => ("U", d.modified),
    }
}

pub(crate) fn tint(t: &Theme, color: Dynamic, (light, dark): (f32, f32)) -> Hsla {
    t.col(color.at_alpha(light, dark))
}

/// The file name and the folder it's in.
pub(crate) fn split_path(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some((dir, name)) => (name, dir),
        None => (path, ""),
    }
}

impl MainWindow {
    /// A file's status tile: its letter, bold in the code face, on a tint
    /// of its color.
    pub(crate) fn status_tile(&self, kind: AppFileStatusKind, size: f32) -> Div {
        let t = &self.theme;
        let (letter, color) = status_look(t, kind);
        let tile = div()
            .flex_shrink_0()
            .size(px(size))
            .rounded(px(TILE_RADIUS * size / TILE_SIZE))
            .bg(tint(t, color, TILE_TINT))
            .flex()
            .items_center()
            .justify_center()
            .text_color(t.col(color))
            .child(letter);
        mono(tile, t, TILE_LETTER * size / TILE_SIZE, 700)
    }

    /// "+12 −4", bold counts in the add and delete colors.
    fn line_counts(&self, added: Option<u32>, deleted: Option<u32>) -> Div {
        let t = &self.theme;
        let mut row = div().flex().gap(px(6.)).flex_shrink_0();
        if let Some(a) = added.filter(|a| *a > 0) {
            row = row.child(mono(div(), t, 11.0, 600).text_color(t.col(t.definition.add)).child(format!("+{a}")));
        }
        if let Some(d) = deleted.filter(|d| *d > 0) {
            row = row.child(mono(div(), t, 11.0, 600).text_color(t.col(t.definition.delete)).child(format!("−{d}")));
        }
        row
    }

    /// The joined pills over the diff: added on the leading end, deleted
    /// on the trailing.
    pub(crate) fn count_pills(&self, added: u32, deleted: u32) -> Div {
        let t = &self.theme;
        let part = |text: String, color: Dynamic| {
            mono(div(), t, 11.0, 700)
                .h(px(COUNT_PILL_HEIGHT))
                .px(px(COUNT_PILL_PADDING))
                .flex()
                .items_center()
                .rounded(px(6.))
                .bg(tint(t, color, (0.14, 0.2)))
                .text_color(t.col(color))
                .child(text)
        };
        let mut pills = div().flex().gap(px(COUNT_PILL_SPACING)).flex_shrink_0();
        if added > 0 {
            pills = pills.child(part(format!("+{added}"), t.definition.add));
        }
        if deleted > 0 {
            pills = pills.child(part(format!("−{deleted}"), t.definition.delete));
        }
        pills
    }

    pub(crate) fn detail_card(&self, s: &RepoSnapshot, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let card = self.card().flex_1().min_w_0();
        let Some(commit) = self.selected_commit_in(s) else {
            return card.items_center().justify_center().text_color(t.col(t.definition.text2)).child("No Commit Selected");
        };

        let files = self.files_column(cx);
        let diff = self.diff_column();
        card.child(div().w_full().flex_shrink_0().p(px(OUTER_PADDING)).child(self.commit_header(commit)))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .child(files)
                    .child(div().w(px(1.)).h_full().bg(t.col(t.definition.line)))
                    .child(diff),
            )
    }

    fn selected_commit_in<'a>(&'a self, s: &'a RepoSnapshot) -> Option<&'a Commit> {
        self.selected_commit.and_then(|ix| self.listed_commits(s).get(ix))
    }

    /// The header card: avatar, title and byline, the SHA pill, then the
    /// body indented under the title.
    fn commit_header(&self, c: &Commit) -> Div {
        let t = &self.theme;
        let byline = div()
            .flex()
            .min_w_0()
            .whitespace_nowrap()
            .overflow_hidden()
            .child(sans(div(), t, 12.0, 600).child(c.author.name.clone()))
            .child(sans(div(), t, 12.0, 400).text_color(t.col(t.definition.text3)).child("\u{a0}authored this\u{a0}"))
            .child(sans(div(), t, 12.0, 400).text_color(t.col(t.definition.text2)).child(relative_time(c.author.seconds)));
        let title = sans(div(), t, t.definition.commit_title_size, t.definition.commit_title_weight)
            .line_clamp(3)
            .child(if c.summary.is_empty() { "No message".to_string() } else { c.summary.clone() });
        let sha_pill = mono(div(), t, 11.0, 600)
            .flex_shrink_0()
            .h(px(SHA_PILL_HEIGHT))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded_full()
            .bg(t.col(t.definition.field))
            .text_color(t.col(t.definition.text2))
            .child(c.short_sha.clone())
            .child(icon(Icon::Copy, 11., t.col(t.definition.text2)));

        let mut header = div()
            .w_full()
            .p(px(CARD_PADDING))
            .rounded(px(t.definition.radii.card))
            .bg(t.col(t.definition.quiet))
            .shadow(card_shadow(t))
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(AVATAR_SPACING))
                    .child(self.avatar(&c.author.name, &c.author.email, AVATAR_SIZE))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(TITLE_SPACING)).child(title).child(byline))
                    .child(sha_pill),
            );
        let body = c.body.trim();
        if !body.is_empty() {
            // Two lines until expanded.
            // The indent is a spacer beside the text, so the text wraps at
            // its own width.
            header = header.child(
                div().w_full().pt(px(BODY_SPACING)).flex().child(div().w(px(AVATAR_SIZE + AVATAR_SPACING)).flex_shrink_0()).child(
                    // 18-point lines, two of them until expanded.
                    sans(div().flex_1().min_w_0(), t, 12.0, 400)
                        .line_height(px(18.))
                        .max_h(px(36.))
                        .overflow_hidden()
                        .text_color(t.col(t.definition.text2))
                        .line_clamp(2)
                        .child(body.to_string()),
                ),
            );
        }
        header
    }

    /// "Changed Files 2   +33 −4" over the commit's files.
    fn files_column(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let column = div()
            .w(px(espalier_theme::metrics::columns::COMMIT_FILE_LIST.ideal))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col();
        let Some(changeset) = &self.changeset else { return column };
        let changeset = match changeset {
            Ok(c) => c.clone(),
            Err(e) => return column.p(px(HEADER_PADDING)).text_color(t.col(t.definition.text2)).child(e.clone()),
        };
        let header = div()
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(HEADER_PADDING))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(sans(div(), &t, t.definition.section_label_size, t.definition.section_label_weight).child("Changed Files"))
            .child(mono(div(), &t, 11.0, 500).text_color(t.col(t.definition.text3)).child(changeset.files.len().to_string()))
            .child(div().flex_1())
            .child(self.line_counts(Some(changeset.lines_added), Some(changeset.lines_deleted)));

        let selected = self.selected_file;
        let list = uniform_list(
            "commit-files",
            changeset.files.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let t = this.theme;
                range
                    .map(|ix| {
                        let file = &changeset.files[ix];
                        let (name, _) = split_path(&file.path);
                        let mut row = div()
                            .id(("file", ix))
                            .h(px(FILE_ROW_HEIGHT))
                            .w_full()
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(t.definition.radii.row))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_file(ix);
                                cx.notify();
                            }))
                            .child(this.status_tile(file.kind, TILE_SIZE))
                            .child(sans(div().flex_1().min_w_0().truncate(), &t, 13.0, 500).child(name.to_string()))
                            .child(this.line_counts(file.added, file.deleted));
                        row = if selected == Some(ix) {
                            row.bg(t.col(t.definition.selection))
                        } else {
                            row.hover(|s| s.bg(t.col(t.definition.hover)))
                        };
                        div().w_full().px(px(8.)).child(row).into_any_element()
                    })
                    .collect()
            }),
        )
        .flex_1();
        column.child(header).child(list)
    }

    /// The selected file's header (its tile, name, folder, and line count
    /// pills) over its diff.
    fn diff_column(&self) -> Div {
        let t = self.theme;
        let column = div().flex_1().min_w_0().h_full().flex().flex_col();
        let (Some(Ok(changeset)), Some(ix)) = (&self.changeset, self.selected_file) else { return column };
        let Some(file) = changeset.files.get(ix) else { return column };
        let (name, dir) = split_path(&file.path);
        let header = div()
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(HEADER_PADDING))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(self.status_tile(file.kind, HEADER_TILE_SIZE))
            .child(sans(div().flex_shrink_0(), &t, 15.0, 700).child(name.to_string()))
            .child(sans(div().min_w_0().truncate(), &t, 13.0, 400).text_color(t.col(t.definition.text3)).child(dir.to_string()))
            .child(div().flex_1())
            .child(self.count_pills(file.added.unwrap_or(0), file.deleted.unwrap_or(0)))
            .child(icon(Icon::OpenExternally, 15., t.col(t.definition.text2)))
            .child(icon(Icon::More, 15., t.col(t.definition.text2)));
        column.child(header).children(self.diff.as_ref().map(|diff| self.read_only_diff(diff)))
    }

    /// A diff that can't be staged from: its lines, or why there are none.
    pub(crate) fn read_only_diff(&self, diff: &Result<Rc<FileDiff>, String>) -> AnyElement {
        let t = self.theme;
        match diff {
            Ok(diff) if diff.is_binary => {
                div().flex_1().flex().items_center().justify_center().text_color(t.col(t.definition.text2)).child("Binary File").into_any_element()
            }
            Ok(diff) => self.diff_lines(diff.clone()).into_any_element(),
            Err(e) => div().p(px(HEADER_PADDING)).text_color(t.col(t.definition.text2)).child(e.clone()).into_any_element(),
        }
    }

    /// The diff's lines: full-width bands for changes, numbers in the
    /// gutter (old, new), and the hunk's own "@@" line on the hunk fill.
    fn diff_lines(&self, diff: Rc<FileDiff>) -> impl IntoElement {
        let t = self.theme;
        let (strength_l, strength_d) = t.definition.diff_line_strength;
        let added_band = tint(&t, t.definition.add, (ADDED_LINE.0 * strength_l, ADDED_LINE.1 * strength_d));
        let deleted_band = tint(&t, t.definition.delete, (DELETED_LINE.0 * strength_l, DELETED_LINE.1 * strength_d));
        let added_number = tint(&t, t.definition.add, (CHANGED_NUMBER, CHANGED_NUMBER));
        let deleted_number = tint(&t, t.definition.delete, (CHANGED_NUMBER, CHANGED_NUMBER));
        // Numbers are as wide as the largest, at least two digits.
        let digits = diff
            .lines
            .iter()
            .filter_map(|l| l.old_number.max(l.new_number))
            .max()
            .unwrap_or(0)
            .to_string()
            .len()
            .max(2) as f32;
        let number_width = digits * DIFF_CODE_SIZE * GUTTER_NUMBER_SCALE * 0.62 + GUTTER_NUMBER_PADDING * 2.0;

        uniform_list("diff", diff.lines.len(), move |range, _, _| {
            range
                .map(|ix| {
                    let line = &diff.lines[ix];
                    if line.kind == DiffLineKind::Hunk {
                        return mono(div(), &t, DIFF_CODE_SIZE, 400)
                            .h(px(DIFF_LINE_HEIGHT))
                            .w_full()
                            .pl(px(number_width * 2.0 + GUTTER_TEXT_INSET + 12.))
                            .flex()
                            .items_center()
                            .bg(t.col(t.definition.hunk))
                            .text_color(t.col(t.definition.text2))
                            .whitespace_nowrap()
                            .child(line.display_text().to_string())
                            .into_any_element();
                    }
                    let (band, number_color, marker) = match line.kind {
                        DiffLineKind::Add => (Some(added_band), added_number, "+"),
                        DiffLineKind::Delete => (Some(deleted_band), deleted_number, "−"),
                        _ => (None, t.col(t.definition.text3), ""),
                    };
                    let number = |n: Option<u32>| {
                        mono(div(), &t, DIFF_CODE_SIZE * GUTTER_NUMBER_SCALE, 400)
                            .w(px(number_width))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .px(px(GUTTER_NUMBER_PADDING))
                            .text_color(number_color)
                            .children(n.map(|n| n.to_string()))
                    };
                    let mut row = mono(div(), &t, DIFF_CODE_SIZE, 400)
                        .h(px(DIFF_LINE_HEIGHT))
                        .w_full()
                        .flex()
                        .items_center()
                        .whitespace_nowrap()
                        .child(number(line.old_number))
                        .child(number(line.new_number))
                        .child(div().w(px(12.)).flex_shrink_0().text_color(number_color).child(marker))
                        .child(div().pl(px(GUTTER_TEXT_INSET)).child(line.display_text().replace('\t', "    ")));
                    if let Some(band) = band {
                        row = row.bg(band);
                    }
                    row.into_any_element()
                })
                .collect()
        })
        .flex_1()
    }
}
