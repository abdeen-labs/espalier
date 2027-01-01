// The selected commit's pane (History/CommitDetail): its header on a card
// (the author's big avatar beside the title, a byline, the SHA as a pill,
// then the body), and under it the changed files beside the selected
// file's diff.

use crate::motion::Washed;
use espalier_git::{AppFileStatusKind, Commit};
use espalier_theme::{Dynamic, Theme};
use gpui::{div, prelude::*, px, uniform_list, Context, Div, Hsla};

use crate::diff_view::DiffPlace;
use crate::icons::{icon, Icon};
use crate::repo::RepoSnapshot;
use crate::style::{card_shadow, mono, sans, ThemeExt};
use crate::formatting::relative_time;
use crate::views::MainWindow;

/// Metrics.CommitDetail, for the card header.
pub(crate) const CARD_PADDING: f32 = 16.0;
pub(crate) const OUTER_PADDING: f32 = 12.0;
const AVATAR_SIZE: f32 = 44.0;
const AVATAR_SPACING: f32 = 14.0;
const TITLE_SPACING: f32 = 6.0;
const BODY_SPACING: f32 = 12.0;
const SHA_PILL_HEIGHT: f32 = 26.0;
/// The pane headers over the files and the diff (Default's).
pub(crate) const HEADER_PADDING: f32 = 14.0;
/// File rows (Metrics.FileList: 34 at the default text size) and their tile.
pub(crate) const FILE_ROW_HEIGHT: f32 = 34.0;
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
const DIFF_CODE_SIZE: f32 = 11.5;
const DIFF_LINE_HEIGHT: f32 = 20.0;

/// The size of diffs' code, and its lines' height, at the size picked.
pub(crate) fn code_size(t: &Theme) -> f32 {
    DIFF_CODE_SIZE * t.code_zoom
}

pub(crate) fn line_height(t: &Theme) -> f32 {
    (DIFF_LINE_HEIGHT * t.code_zoom).round()
}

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

/// The message's body, less its co-authors' lines.
fn message_body(c: &Commit) -> String {
    espalier_git::split_co_authors(&c.body).0.trim().to_string()
}

const COPIED_CHECK: std::time::Duration = std::time::Duration::from_millis(1500);

impl MainWindow {
    /// A file's status tile: its letter, bold in the code face, on a tint
    /// of its color.
    pub(crate) fn status_tile(&self, kind: AppFileStatusKind, size: f32) -> Div {
        let t = &self.theme;
        let (letter, color) = status_look(t, kind);
        // Frost's is a smaller, fainter square.
        let is_square = t.definition.is_frost();
        let (size, radius, letter_size, fill) = if is_square { (size * 0.85, 6. / 17. * 20., 9.5 / 17. * 20., (0.15, 0.15)) } else { (size, TILE_RADIUS, TILE_LETTER, TILE_TINT) };
        let tile = div()
            .flex_shrink_0()
            .size(px(size))
            .rounded(px(radius * size / TILE_SIZE))
            .bg(tint(t, color, fill))
            .flex()
            .items_center()
            .justify_center()
            .text_color(t.col(color))
            .child(letter);
        mono(tile, t, letter_size * size / TILE_SIZE, 700)
    }

    /// "+12 −4", bold counts in the add and delete colors.
    pub(crate) fn line_counts(&self, added: Option<u32>, deleted: Option<u32>) -> Div {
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
        if self.theme.definition.is_frost() {
            return self.line_counts(Some(added), Some(deleted));
        }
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
        if self.repo.is_working_copy_selected {
            return self.working_copy_detail(card, cx);
        }
        let Some(commit) = self.selected_commit_in(s) else {
            return card.items_center().justify_center().text_color(t.col(t.definition.text2)).child("No Commit Selected");
        };

        let range = self.range_header(cx);
        if range.is_none() && !self.repo.chosen_commits.is_empty() {
            return card.child(self.apart_note());
        }
        let files = self.files_column(cx);
        let diff = self.diff_column(cx);
        let is_range = range.is_some();
        let header = if let Some(header) = range.filter(|_| t.definition.is_frost()) {
            div().px(px(16.)).pt(px(16.)).pb(px(14.)).border_b_1().border_color(t.col(t.definition.line)).child(header)
        } else if is_range {
            let header = self.range_header(cx).unwrap_or_else(div);
            let inner = div().w_full().p(px(CARD_PADDING)).rounded(px(t.definition.radii.card)).bg(t.col(t.definition.quiet)).shadow(card_shadow(t));
            div().p(px(OUTER_PADDING)).child(inner.child(header))
        } else if t.definition.is_frost() {
            div()
                .px(px(16.))
                .pt(px(16.))
                .pb(px(14.))
                .border_b_1()
                .border_color(t.col(t.definition.line))
                .child(self.plain_commit_header(commit, cx))
        } else {
            div().p(px(OUTER_PADDING)).child(self.commit_header(commit, cx))
        };
        card.child(header.w_full().flex_shrink_0())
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

    /// Copies the text, and shows a check on its button for a moment.
    pub(crate) fn copy_and_check(&mut self, button: impl Into<gpui::SharedString>, text: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
        let copy = self.copied.as_ref().map_or(0, |(_, n)| n + 1);
        self.copied = Some((button.into(), copy));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_CHECK).await;
            let _ = this.update(cx, |this, cx| {
                // Another copy shows its own check.
                if this.copied.as_ref().is_some_and(|(_, n)| *n == copy) {
                    this.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The copy symbol, fading to a check and back.
    pub(crate) fn copy_mark(&self, button: &str, size: f32, color: gpui::Hsla) -> impl IntoElement + use<> {
        let glyph = self.copy_glyph(button);
        crate::motion::swapped("copy-mark", format!("{glyph:?}"), crate::motion::LEAVE, div().child(icon(glyph, size, color)))
    }

    pub(crate) fn copy_glyph(&self, button: &str) -> Icon {
        if self.copied.as_ref().is_some_and(|(b, _)| b == button) { Icon::Check } else { Icon::Copy }
    }

    pub(crate) fn selected_commit_in<'a>(&'a self, s: &'a RepoSnapshot) -> Option<&'a Commit> {
        self.repo.selected_commit.and_then(|ix| self.listed_commits(s).get(ix))
    }

    /// Frost's header, straight on the pane: the title, who wrote it and
    /// when beside the SHA's chip, then the body.
    fn plain_commit_header(&self, c: &Commit, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let sha = c.sha.clone();
        let chip = mono(div(), t, 11., 400)
            .id("copy-sha")
            .cursor_pointer().dims()
            .on_click(cx.listener(move |this, _, _, cx| this.copy_and_check("copy-sha", &sha, cx)))
            .flex_shrink_0()
            .px(px(8.))
            .py(px(2.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded_full()
            .bg(t.col(d.field))
            .text_color(t.col(d.text2))
            .child(c.short_sha.clone())
            .child(self.copy_mark("copy-sha", 10., t.col(d.text2)));
        let metadata = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.avatar(&c.author.name, &c.author.email, 18.))
            .child(sans(div().flex_shrink_0(), t, 12., 500).child(c.author.name.clone()))
            .child(sans(div().min_w_0().truncate(), t, 12., 400).text_color(t.col(d.text3)).child(format!("authored {}", relative_time(c.author.seconds))))
            .children(self.header_tags(c))
            .child(div().flex_1())
            .child(chip);
        let title = sans(div(), t, d.commit_title_size, d.commit_title_weight).w_full().line_clamp(3);
        let title = if c.summary.is_empty() { title.text_color(t.col(d.text3)).child("Empty commit message") } else { title.child(self.rich_text("commit-title", &c.summary)) };
        let body = message_body(c);
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(title)
            .child(metadata.pt(px(8.)))
            .children((!body.is_empty()).then(|| div().w_full().mt(px(10.)).flex().child(self.commit_body(&body, cx))))
    }

    /// The header card: avatar, title and byline, the SHA pill, then the
    /// body indented under the title.
    fn commit_header(&self, c: &Commit, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let byline = div()
            .w_full()
            .flex()
            .min_w_0()
            .whitespace_nowrap()
            .overflow_hidden()
            .child(sans(div(), t, 12.0, 600).child(c.author.name.clone()))
            .child(sans(div(), t, 12.0, 400).text_color(t.col(t.definition.text3)).child("\u{a0}authored this\u{a0}"))
            .child(sans(div(), t, 12.0, 400).text_color(t.col(t.definition.text2)).child(relative_time(c.author.seconds)));
        let title = sans(div(), t, t.definition.commit_title_size, t.definition.commit_title_weight)
            .w_full()
            .line_clamp(3)
            .map(|title| {
                if c.summary.is_empty() {
                    title.text_color(t.col(t.definition.text3)).child("Empty commit message")
                } else {
                    title.child(self.rich_text("commit-title", &c.summary))
                }
            });
        let sha = c.sha.clone();
        let sha_pill = mono(div(), t, 11.0, 600)
            .id("copy-sha")
            .cursor_pointer().dims()
            .on_click(cx.listener(move |this, _, _, cx| this.copy_and_check("copy-sha", &sha, cx)))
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
            .child(self.copy_mark("copy-sha", 11., t.col(t.definition.text2)));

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
        let indent = || div().w(px(AVATAR_SIZE + AVATAR_SPACING)).flex_shrink_0();
        let tags = self.header_tags(c);
        if !tags.is_empty() {
            header = header.child(div().w_full().pt(px(BODY_SPACING)).flex().child(indent()).child(div().flex_1().min_w_0().flex().flex_wrap().gap(px(4.)).children(tags)));
        }
        let body = message_body(c);
        if !body.is_empty() {
            // The indent is a spacer beside the text, so the text wraps at
            // its own width.
            header = header.child(
                div().w_full().pt(px(BODY_SPACING)).flex().child(indent()).child(self.commit_body(&body, cx)),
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
        let Some(changeset) = &self.repo.changeset else { return column };
        let changeset = match changeset {
            Ok(c) => c.clone(),
            Err(e) => return column.p(px(HEADER_PADDING)).text_color(t.col(t.definition.text2)).child(e.clone()),
        };
        let header = div()
            .h(px(t.definition.pane_header_height()))
            .flex_shrink_0()
            .px(px(HEADER_PADDING))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(sans(div(), &t, t.definition.section_label_size, t.definition.section_label_weight).child("Changed Files"))
            .child(mono(div(), &t, 11.0, 500).text_color(t.col(t.definition.text3)).child(changeset.files.len().to_string()))
            .child(div().flex_1())
            .child(self.line_counts(Some(changeset.lines_added), Some(changeset.lines_deleted)));

        let selected = self.repo.selected_file;
        let list = uniform_list(
            "commit-files",
            changeset.files.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let t = this.theme;
                range
                    .map(|ix| {
                        let file = &changeset.files[ix];
                        let (name, _) = split_path(&file.path);
                        let (path, opened) = (file.path.clone(), file.path.clone());
                        let mut row = div()
                            .id(("file", ix))
                            .h(px(if t.definition.is_frost() { 30. } else { FILE_ROW_HEIGHT }))
                            .w_full()
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(t.definition.radii.row))
                            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    return this.open_committed_file(&opened);
                }
                                this.select_file(ix);
                                cx.notify();
                            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    this.select_file(ix);
                    let entries = this.file_menu_in(DiffPlace::History, &path);
                    this.open_menu(event.position, entries, cx);
                }),
            )
                            .child(this.status_tile(file.kind, TILE_SIZE))
                            .child(sans(div().flex_1().min_w_0().truncate(), &t, 13.0, 500).child(name.to_string()))
                            .child(this.line_counts(file.added, file.deleted));
                        row = if selected == Some(ix) {
                            row.bg(t.col(t.definition.selection))
                        } else {
                            row.row_wash(t.col(t.definition.hover))
                        };
                        div().w_full().px(px(8.)).child(row).into_any_element()
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.files_scroll)
        .flex_1();
        column.child(header).child(
            div()
                .id("commit-files-list")
                .track_focus(&self.lists.files)
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| this.commit_files_key(event, cx)))
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(list),
        )
    }

    /// The selected file's header (its tile, name, folder, and line count
    /// pills) over its diff.
    fn diff_column(&self, cx: &mut Context<Self>) -> Div {
        let column = div().flex_1().min_w_0().h_full().flex().flex_col();
        let (Some(Ok(changeset)), Some(ix)) = (&self.repo.changeset, self.repo.selected_file) else { return column };
        let Some(file) = changeset.files.get(ix) else { return column };
        let counts = self.count_pills(file.added.unwrap_or(0), file.deleted.unwrap_or(0)).into_any_element();
        let header = self.diff_header(DiffPlace::History, (&file.path, file.old_path.as_deref(), file.kind), counts, None, cx);
        column.child(header).child(self.diff_body(DiffPlace::History, None, cx))
    }
}
