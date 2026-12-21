// The sidebar's column (SidebarContainer): Changes and History, then the
// Branches, Tags and Stashes sections, each led by its chevron and its name
// in bold, with its count in a pill while it's collapsed; the filter field
// at the foot narrows all three.

use espalier_theme::{metrics, text_style, Dynamic};
use gpui::{div, prelude::*, px, AnyElement, Context, Div, SharedString, Stateful};

use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::repo::RepoSnapshot;
use crate::style::{mono, sans, ThemeExt};
use crate::views::{MainWindow, Place, WINDOW_EDGE};

/// Metrics.SidebarRows and Metrics.Sidebar, roomy.
const ROW_HEIGHT: f32 = 34.;
const HEADER_TOP: f32 = 8.;
const HEADER_BOTTOM: f32 = 3.;
const SYMBOL_WIDTH: f32 = 16.;
const COUNT_PILL_HEIGHT: f32 = 18.;
/// The places' colors (PlaceIdentity).
const TAGS: Dynamic = Dynamic::fixed(0xE0A21B, 0xC48A10);
pub(crate) const STASHES: Dynamic = Dynamic::fixed(0x9061D6, 0x7D52C2);

/// Names in the order Windows and the Finder sort them: runs of digits by
/// their number, letters without regard to case.
pub(crate) fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    let number = |it: &mut std::iter::Peekable<std::str::Chars>| {
        let mut digits = String::new();
        while let Some(c) = it.next_if(char::is_ascii_digit) {
            digits.push(c);
        }
        digits.trim_start_matches('0').to_string()
    };
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let (m, n) = (number(&mut x), number(&mut y));
                match m.len().cmp(&n.len()).then_with(|| m.cmp(&n)) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(p), Some(q)) => {
                match p.to_lowercase().cmp(q.to_lowercase()) {
                    Ordering::Equal => {}
                    other => return other,
                }
                x.next();
                y.next();
            }
        }
    }
}

impl MainWindow {
    /// Goes to a place, loading what it shows.
    pub(crate) fn show_place(&mut self, place: Place, cx: &mut Context<Self>) {
        self.place = place.clone();
        match place {
            Place::Tag(name) => self.reveal_tag(&name),
            Place::Stash(sha) => self.load_stash(&sha),
            Place::Changes | Place::History => {}
        }
        cx.notify();
    }

    /// Selects a tag's commit in the history and scrolls to it.
    fn reveal_tag(&mut self, name: &str) {
        let Ok(snapshot) = &self.snapshot else { return };
        let Some((_, sha)) = snapshot.tags.iter().find(|(n, _)| n == name) else { return };
        match snapshot.commits.iter().position(|c| &c.sha == sha) {
            Some(ix) => {
                self.select_commit(ix);
                self.history_scroll.scroll_to_item(ix + 1, gpui::ScrollStrategy::Center);
            }
            None => {
                self.notice = Some(crate::branches::Notice { message: format!("{name} isn't in the commits shown."), is_error: false });
            }
        }
    }

    /// Whether a section shows its rows.
    fn section_is_open(&self, id: &str, by_default: bool) -> bool {
        self.store.sidebar_expanded.get(id).copied().unwrap_or(by_default)
    }

    /// A section's header: its chevron, its name in bold, and its count
    /// while it's collapsed.
    fn section_header(&self, id: &'static str, title: &str, count: usize, open: bool, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let head = div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.store.sidebar_expanded.insert(id.into(), !open);
                this.store.save();
                cx.notify();
            }))
            .child(icon(if open { Icon::ChevronDown } else { Icon::ChevronRight }, 12., t.col(d.text3)))
            .child(sans(div(), t, 14., 700).text_color(t.col(d.text)).child(title.to_string()))
            .children((!open).then(|| self.count_pill(count)));
        div()
            .mx(px(WINDOW_EDGE - 2.))
            .pt(px(HEADER_TOP))
            .pb(px(HEADER_BOTTOM))
            .h(px(28. + HEADER_TOP + HEADER_BOTTOM))
            .flex_shrink_0()
            .pl(px(metrics::sidebar::ROW_INSET - 6.))
            .pr(px(metrics::sidebar::ROW_INSET))
            .flex()
            .items_center()
            .child(head)
            .child(div().flex_1())
    }

    /// A count on the field's fill (CountPill).
    fn count_pill(&self, count: usize) -> Div {
        let t = &self.theme;
        sans(div(), t, 11., 700)
            .h(px(COUNT_PILL_HEIGHT))
            .min_w(px(COUNT_PILL_HEIGHT))
            .px(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(t.col(t.definition.field))
            .text_color(t.col(t.definition.text2))
            .child(count.to_string())
    }

    /// A row: its symbol in the place's color (the selection's when it's
    /// selected), and its title.
    fn place_row(&self, id: String, glyph: Icon, tint: Option<Dynamic>, title: String, place: Place, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = &self.theme;
        let d = &t.definition;
        let selected = self.place == place;
        let color = match tint {
            _ if selected => d.palette.accent,
            Some(tint) => tint,
            None => d.text2,
        };
        let weight = if selected && d.sidebar_selection_is_bold { 700 } else { 500 };
        div()
            .id(SharedString::from(id))
            .mx(px(WINDOW_EDGE - 2.))
            .h(px(ROW_HEIGHT))
            .flex_shrink_0()
            .px(px(metrics::sidebar::ROW_INSET))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(d.radii.row))
            .when(selected, |row| row.bg(t.col(d.sidebar_selection)).text_color(t.col(d.sidebar_selection_text)))
            .when(!selected, |row| row.hover(|s| s.bg(t.col(d.hover))))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                // A double-click restores a stash.
                if let (Place::Stash(sha), true) = (&place, event.click_count() == 2) {
                    this.restore_stash(sha.clone(), cx);
                } else if event.click_count() < 2 {
                    this.show_place(place.clone(), cx);
                }
            }))
            .child(div().w(px(SYMBOL_WIDTH)).flex().justify_center().child(icon(glyph, SYMBOL_WIDTH, t.col(color))))
            .child(sans(div().flex_1().min_w_0().truncate(), t, text_style::BODY, weight).child(title))
    }

    pub(crate) fn sidebar(&self, s: &RepoSnapshot, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let filter = self.sidebar_filter.read(cx).text().trim().to_lowercase();
        let matches = |name: &str| filter.is_empty() || name.to_lowercase().contains(&filter);

        let changes = s.status.files.len();
        let changes_count = (changes > 0).then(|| {
            mono(div(), t, 11.0, 500)
                .text_color(t.col(t.definition.text3))
                .child(if changes > 999 { "999+".to_string() } else { changes.to_string() })
        });
        let places = div()
            .flex_shrink_0()
            .pt(px(4.))
            .child(
                self.place_row("place-Changes".into(), Icon::Changes, None, "Changes".into(), Place::Changes, cx)
                    .children(changes_count)
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                            let item = if changes > 0 { MenuEntry::item } else { MenuEntry::disabled };
                            let entries = vec![item("Stash All Changes", MenuAction::StashAll), item("Discard All Changes…", MenuAction::DiscardAll)];
                            this.open_menu(event.position, entries, cx);
                        }),
                    ),
            )
            .child(self.place_row("place-History".into(), Icon::History, None, "History".into(), Place::History, cx));

        let open_branches = self.section_is_open("branches", true);
        let mut column = div().id("sidebar-sections").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().pb(px(8.)).child(places).child(
            self.section_header("branches", "Branches", s.branches.iter().filter(|b| matches(&b.name)).count(), open_branches, cx).child(
                div()
                    .id("new-branch")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| this.open_new_branch(window, cx)))
                    .child(icon(Icon::Plus, 14., t.col(t.definition.text3))),
            ),
        );
        for branch in s.branches.iter().filter(|b| open_branches && matches(&b.name)) {
            let dot_color = s.branch_color(&branch.name).unwrap_or(t.definition.trunk());
            let target = branch.name.clone();
            let mut row = div()
                .id(SharedString::from(format!("branch:{}", branch.name)))
                .mx(px(WINDOW_EDGE - 2.))
                .rounded(px(t.definition.radii.row))
                .when(!branch.is_current, |row| row.cursor_pointer().hover(|s| s.bg(t.col(t.definition.hover))))
                .on_click(cx.listener(move |this, _, _, cx| this.request_switch(target.clone(), cx)))
                .on_mouse_down(gpui::MouseButton::Right, {
                    let name = branch.name.clone();
                    let is_current = branch.is_current;
                    let current = s.status.current_branch.clone();
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        use crate::menu::{MenuAction, MenuEntry};
                        let mut entries = Vec::new();
                        match (&current, is_current) {
                            (Some(current), false) => {
                                entries.push(MenuEntry::item(format!("Merge into {current}"), MenuAction::Merge { branch: name.clone(), squash: false }));
                                entries.push(MenuEntry::item(format!("Squash and Merge into {current}"), MenuAction::Merge { branch: name.clone(), squash: true }));
                                entries.push(MenuEntry::item(format!("Rebase {current} onto {name}"), MenuAction::Rebase { branch: name.clone() }));
                                entries.push(MenuEntry::Separator);
                                entries.push(MenuEntry::item("Switch to Branch", MenuAction::SwitchBranch(name.clone())));
                            }
                            _ => {}
                        }
                        entries.push(MenuEntry::item("Copy Branch Name", MenuAction::Copy(name.clone())));
                        this.open_menu(event.position, entries, cx);
                    })
                })
                .h(px(ROW_HEIGHT))
                .px(px(metrics::sidebar::ROW_INSET))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().size(px(metrics::sidebar::DOT_SIZE)).rounded_full().bg(t.col(dot_color)));
            row = if branch.is_current {
                row.child(self.candy_pill(branch.name.clone(), t.definition.palette.accent, false))
            } else {
                row.child(sans(div().flex_1().truncate(), t, text_style::BODY, 500).child(branch.name.clone()))
            };
            if let Some(n) = branch.ahead.filter(|n| *n > 0) {
                row = row.child(div().flex_1()).child(self.candy_pill(format!("↑{n}"), t.definition.palette.accent, false));
            }
            column = column.child(row);
        }

        if !s.tags.is_empty() {
            let tags: Vec<&(String, String)> = s.tags.iter().filter(|(name, _)| matches(name)).collect();
            let open = self.section_is_open("tags", false);
            column = column.child(self.section_header("tags", "Tags", tags.len(), open, cx));
            for (name, sha) in tags.into_iter().filter(|_| open) {
                column = column.child(self.tag_row(name, sha, cx));
            }
        }
        if !s.stashes.is_empty() {
            let stashes: Vec<_> = s.stashes.iter().filter(|e| matches(e.title())).collect();
            let open = self.section_is_open("stashes", true);
            column = column.child(self.section_header("stashes", "Stashes", stashes.len(), open, cx));
            for entry in stashes.into_iter().filter(|_| open) {
                column = column.child(self.stash_row(entry, cx));
            }
        }

        let filter = div()
            .id("sidebar-filter")
            .mx(px(WINDOW_EDGE - 2.))
            .mt(px(8.))
            .mb(px(WINDOW_EDGE))
            .flex_shrink_0()
            .h(px(metrics::control::REGULAR))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded_full()
            .bg(t.col(t.definition.quiet_control))
            .child(icon(Icon::Filter, 14., t.col(t.definition.text3)))
            .child(div().flex_1().min_w_0().child(self.sidebar_filter.clone()))
            .children((!filter.is_empty()).then(|| {
                div()
                    .id("clear-sidebar-filter")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.sidebar_filter.update(cx, |f, cx| f.set_text("", cx))))
                    .child(icon(Icon::Close, 12., t.col(t.definition.text3)))
            }));
        div().w(px(metrics::columns::SIDEBAR.ideal)).flex_shrink_0().flex().flex_col().child(column).child(filter)
    }

    fn tag_row(&self, name: &str, sha: &str, cx: &mut Context<Self>) -> AnyElement {
        let (menu_name, menu_sha) = (name.to_string(), sha.to_string());
        self.place_row(format!("tag:{name}"), Icon::Tag, Some(TAGS), name.to_string(), Place::Tag(name.to_string()), cx)
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let entries = vec![
                        MenuEntry::item("Create Branch from Tag…", MenuAction::BranchFromCommit(menu_sha.clone())),
                        MenuEntry::item("Copy Tag Name", MenuAction::Copy(menu_name.clone())),
                        MenuEntry::Separator,
                        MenuEntry::item("Delete Tag…", MenuAction::DeleteTag(menu_name.clone())),
                    ];
                    this.open_menu(event.position, entries, cx);
                }),
            )
            .into_any_element()
    }

    fn stash_row(&self, entry: &espalier_git::StashEntry, cx: &mut Context<Self>) -> AnyElement {
        let sha = entry.sha.clone();
        self.place_row(format!("stash:{sha}"), Icon::Stashes, Some(STASHES), entry.title().to_string(), Place::Stash(sha.clone()), cx)
            .children(self.stash.counts.get(&sha).map(|n| self.count_pill(*n)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let item = if this.stash_refusal().is_none() { MenuEntry::item } else { MenuEntry::disabled };
                    let entries = vec![
                        item("Restore", MenuAction::RestoreStash(sha.clone())),
                        item("Apply", MenuAction::ApplyStash(sha.clone())),
                        MenuEntry::item("Discard…", MenuAction::DiscardStash(sha.clone())),
                    ];
                    this.open_menu(event.position, entries, cx);
                }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::natural_cmp;

    #[test]
    fn sorts_versions_by_their_numbers() {
        let mut tags = vec!["v1.10.0", "v1.2.0", "V1.9", "v2", "beta", "v1.02.0"];
        tags.sort_by(|a, b| natural_cmp(b, a));
        assert_eq!(tags, ["v2", "v1.10.0", "V1.9", "v1.2.0", "v1.02.0", "beta"]);
    }
}
