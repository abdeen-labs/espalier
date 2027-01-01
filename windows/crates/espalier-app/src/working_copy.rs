// The working copy in History (WorkingCopyDetail): its row above the
// commits, and the uncommitted changes shown read-only with Review Changes.

use crate::motion::Washed;
use espalier_theme::{metrics, text_style};
use gpui::{div, prelude::*, px, uniform_list, Context, Div, Stateful};

use crate::commands::Command;
use crate::detail::split_path;
use crate::diff_view::DiffPlace;
use crate::formatting::count;
use crate::icons::{icon, Icon};
use crate::menu::MenuEntry;
use crate::style::{card_shadow, mono, sans, ThemeExt};
use crate::views::{MainWindow, Place};

impl MainWindow {
    pub(crate) fn select_working_copy(&mut self, cx: &mut Context<Self>) {
        self.repo.reorder = None;
        self.repo.is_working_copy_selected = true;
        self.repo.selected_commit = None;
        self.repo.chosen_commits.clear();
        self.repo.commit_anchor = None;
        self.repo.reachability = None;
        self.repo.changeset = None;
        self.repo.selected_file = None;
        self.repo.diff.clear();
        self.history_scroll.scroll_to_item(0, gpui::ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Goes to Changes, with the keys in the commit's summary.
    pub(crate) fn review_changes(&mut self, cx: &mut Context<Self>) {
        self.show_place(Place::Changes, cx);
        self.pending_focus = Some(gpui::Focusable::focus_handle(self.repo.changes.summary.read(cx), cx));
    }

    pub(crate) fn working_copy_menu(&self) -> Vec<MenuEntry> {
        let entry = |command: Command, label: String| MenuEntry::Command { label, shortcut: None, is_on: false, enabled: self.can_run(command), command };
        vec![
            entry(Command::ReviewChanges, "Review Changes".into()),
            MenuEntry::Separator,
            entry(Command::StashAll, self.command_title(Command::StashAll)),
            entry(Command::DiscardAll, self.command_title(Command::DiscardAll)),
        ]
    }

    /// A key in the history's list, for the working copy's row. Whether it
    /// was one.
    pub(crate) fn working_copy_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.first_commit_row() == 0 {
            return false;
        }
        if !self.repo.is_working_copy_selected {
            let is_first = self.repo.selected_commit == Some(0) && self.repo.chosen_commits.is_empty();
            let goes = key == "home" || (is_first && matches!(key, "up" | "pageup"));
            if goes {
                self.select_working_copy(cx);
            }
            return goes;
        }
        match key {
            "enter" => self.review_changes(cx),
            "down" => self.click_commit(0, gpui::Modifiers::default()),
            "up" | "home" | "pageup" => {}
            _ => return false,
        }
        true
    }

    pub(crate) fn working_copy_detail(&self, card: Div, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let is_frost = d.is_frost();
        let files = self.changed_files();
        let conflicted = files.iter().filter(|f| f.status.kind() == espalier_git::AppFileStatusKind::Conflicted).count();
        let title = if files.is_empty() { "No Uncommitted Changes" } else { "Uncommitted Changes" };
        let (size, weight) = (d.commit_title_size, d.commit_title_weight);
        let detail = match (files.len(), conflicted) {
            (0, _) => None,
            (1, 0) => Some("1 changed file".to_string()),
            (n, 0) => Some(format!("{} changed files", count(n))),
            (_, 1) => Some("1 conflicted file".into()),
            (_, n) => Some(format!("{} conflicted files", count(n))),
        };
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(sans(div(), &t, size, weight).text_color(t.col(if files.is_empty() { d.text3 } else { d.text })).child(title))
            .children(detail.map(|detail| {
                sans(div(), &t, 12., 400)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(t.col(if is_frost { d.text3 } else { d.text2 }))
                    .children((conflicted > 0).then(|| icon(Icon::StatusWarning, 12., t.col(d.modified))))
                    .child(detail)
            }));
        let label = "Review Changes";
        let button = if is_frost { self.small_button("review-changes", label) } else { self.quiet_button("review-changes", label) };
        let button = button.tooltip(crate::tooltip::tooltip(&t, "Review Changes (Ctrl+1)")).on_click(cx.listener(|this, _, _, cx| this.review_changes(cx)));
        let header = div().w_full().flex().gap(px(12.)).child(text).child(button);
        let header = if is_frost {
            div().px(px(16.)).pt(px(16.)).pb(px(14.)).border_b_1().border_color(t.col(d.line)).child(header)
        } else {
            let inner = div().w_full().p(px(crate::detail::CARD_PADDING)).rounded(px(d.radii.card)).bg(t.col(d.quiet)).shadow(card_shadow(&t));
            div().p(px(crate::detail::OUTER_PADDING)).child(inner.child(header.items_center()))
        };
        let card = card.child(header.w_full().flex_shrink_0());
        if files.is_empty() {
            return card.child(self.plain_message(Icon::Check, "No Local Changes", Some("There are no uncommitted changes in this repository."), Some(d.add), None));
        }
        card.child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .child(self.working_copy_files(files.len(), cx))
                .child(div().w(px(1.)).h_full().bg(t.col(d.line)))
                .child(self.working_copy_diff(cx)),
        )
    }

    fn working_copy_files(&self, total: usize, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let header = div()
            .h(px(d.pane_header_height()))
            .flex_shrink_0()
            .px(px(crate::detail::HEADER_PADDING))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(sans(div(), &t, d.section_label_size, d.section_label_weight).child("Changed Files"))
            .child(mono(div(), &t, 11., 500).text_color(t.col(d.text3)).child(count(total)));
        let list = uniform_list(
            "working-copy-files",
            total,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let files = this.changed_files();
                range.filter_map(|ix| files.get(ix)).map(|file| this.working_copy_file(&file.path, file.status.kind(), cx)).collect()
            }),
        )
        .flex_1();
        div().w(px(metrics::columns::COMMIT_FILE_LIST.ideal)).flex_shrink_0().h_full().flex().flex_col().child(header).child(list)
    }

    fn working_copy_file(&self, path: &str, kind: espalier_git::AppFileStatusKind, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let d = &t.definition;
        let is_selected = self.repo.changes.selected.as_deref() == Some(path);
        let chosen = path.to_string();
        let row = div().id("row")
            .h(px(if d.is_frost() { 30. } else { crate::detail::FILE_ROW_HEIGHT }))
            .w_full()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(d.radii.row))
            .child(self.status_tile(kind, crate::detail::TILE_SIZE))
            .child(sans(div().flex_1().min_w_0().truncate(), &t, text_style::BODY, 500).child(split_path(path).0.to_string()));
        let row = if is_selected { row.bg(t.col(d.selection)) } else { row.row_wash(t.col(d.hover)) };
        div()
            .id(gpui::SharedString::from(format!("working-copy:{path}")))
            .w_full()
            .px(px(8.))
            .on_click(cx.listener(move |this, _, _, cx| this.select_change(&chosen, cx)))
            .child(row)
    }

    /// The selected file's diff, with nothing to stage.
    fn working_copy_diff(&self, cx: &mut Context<Self>) -> Div {
        let column = div().flex_1().min_w_0().h_full().flex().flex_col();
        let files = self.changed_files();
        let Some(file) = self.repo.changes.selected.as_ref().and_then(|p| files.iter().find(|f| &f.path == p)) else { return column };
        let (added, deleted) = self.repo.snapshot.as_ref().ok().and_then(|s| s.line_counts.get(&file.path)).copied().unwrap_or((0, 0));
        let counts = self.count_pills(added, deleted).into_any_element();
        let full = self.repo.path.join(&file.path);
        let open = full.exists().then_some(full);
        let header = self.diff_header(DiffPlace::Changes, (&file.path, file.old_path.as_deref(), file.status.kind()), counts, open, cx);
        column.child(header).child(self.diff_body(DiffPlace::Changes, None, cx))
    }
}
