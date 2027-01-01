// The sidebar's column (SidebarContainer): Changes and History, then the
// Branches, Tags and Stashes sections, each led by its chevron and its name
// in bold, with its count in a pill while it's collapsed; the filter field
// at the foot narrows all three.

use crate::motion::Washed;
use espalier_theme::{metrics, text_style, Dynamic};
use gpui::{div, prelude::*, px, AnyElement, Context, Div, SharedString, Stateful};

use crate::branch_list::{Content, Node, Row, Tracking};
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::repo::RepoSnapshot;
use crate::style::{mono, sans, ThemeExt};
use crate::views::{MainWindow, Place, WINDOW_EDGE};

/// Metrics.SidebarRows and Metrics.Sidebar, roomy.

/// A row's height, and the room over and under a section's header: roomy,
/// or Frost's compact.
pub(crate) fn row_height(t: &espalier_theme::Theme) -> f32 {
    if t.definition.is_frost() { 28. } else { 34. }
}

fn header_room(t: &espalier_theme::Theme) -> (f32, f32) {
    if t.definition.is_frost() { (0., 0.) } else { (8., 3.) }
}

const SYMBOL_WIDTH: f32 = 16.;
const COUNT_PILL_HEIGHT: f32 = 18.;
/// Between the branches at the top and their groups.
const GROUP_GAP: f32 = 6.;
/// How far each level of folders moves its rows in.
const INDENT: f32 = 14.;
const DISCLOSURE_WIDTH: f32 = 19.;
const DOT_HALO: f32 = 3.;
/// The places' colors (PlaceIdentity).
pub(crate) const TAGS: Dynamic = Dynamic::fixed(0xE0A21B, 0xC48A10);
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

/// Rows one under the other.
pub(crate) fn stack(rows: Vec<AnyElement>) -> Div {
    div().w_full().flex().flex_col().children(rows)
}

impl MainWindow {
    /// Goes to a place, loading what it shows.
    pub(crate) fn show_place(&mut self, place: Place, cx: &mut Context<Self>) {
        self.repo.place = place.clone();
        match place {
            Place::Tag(name) => self.reveal_tag(&name),
            Place::Branch(reference) => self.open_branch(&reference),
            Place::Stash(sha) => self.load_stash(&sha),
            Place::PullRequest(number) => self.open_pull_request(number, cx),
            Place::Changes | Place::History => {}
        }
        cx.notify();
    }

    /// Selects a tag's commit in the history and scrolls to it.
    pub(crate) fn reveal_tag(&mut self, name: &str) {
        let Some(sha) = self.repo.snapshot.as_ref().ok().and_then(|s| s.tags.iter().find(|(n, _)| n == name)).map(|(_, sha)| sha.clone()) else { return };
        self.reveal(&sha, name);
    }

    /// Whether a section shows its rows.
    pub(crate) fn section_is_open(&self, id: &str, by_default: bool) -> bool {
        // A section in the rail's popover is always open.
        if self.rail_popover.is_some() && matches!(id, "branches" | "pull-requests" | "tags" | "stashes") {
            return true;
        }
        self.store.sidebar_expanded.get(id).copied().unwrap_or(by_default)
    }

    /// A section's header: its chevron, its name in bold, and its count
    /// while it's collapsed.
    pub(crate) fn section_header(&self, id: &'static str, title: &str, count: usize, open: bool, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let head = div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(6.))
            .when(self.rail_popover.is_none(), |head| {
                head.cursor_pointer().dims()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.closing = open.then(|| (id.to_string(), std::time::Instant::now()));
                        this.store.sidebar_expanded.insert(id.into(), !open);
                        this.store.save();
                        cx.notify();
                    }))
                    .child(crate::motion::chevron("chevron", open, 12., t.col(d.text3)))
            })
            .child(if d.is_frost() {
                sans(div(), t, d.section_label_size, d.section_label_weight).text_color(t.col(d.text2)).child(title.to_string())
            } else {
                sans(div(), t, 14., 700).text_color(t.col(d.text)).child(title.to_string())
            })
            .children((!open).then(|| self.count_pill(count)));
        let (top, bottom) = header_room(t);
        div()
            .mx(px(WINDOW_EDGE - 2.))
            .pt(px(top))
            .pb(px(bottom))
            .h(px(28. + top + bottom))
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
        if t.definition.is_frost() {
            return mono(div(), t, 11., 500).text_color(t.col(t.definition.text3)).child(count.to_string());
        }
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
        let selected = self.repo.place == place;
        let color = match tint {
            _ if selected => d.sidebar_selection_icon,
            // Frost's symbols are plain.
            Some(tint) if !d.is_frost() => tint,
            _ => d.text2,
        };
        let weight = if selected && d.sidebar_selection_is_bold { 700 } else { 500 };
        div()
            .id(SharedString::from(id))
            .mx(px(WINDOW_EDGE - 2.))
            .h(px(row_height(&self.theme)))
            .flex_shrink_0()
            .px(px(metrics::sidebar::ROW_INSET))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(d.radii.row))
            .when(selected, |row| row.bg(t.col(d.sidebar_selection)).text_color(t.col(d.sidebar_selection_text)))
            .when(!selected, |row| row.row_wash(t.col(d.hover)))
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

        let column = div()
            .id("sidebar-sections")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .pb(px(8.))
            .child(places)
            .children(self.branches_section(s, &filter, cx))
            .children(self.pull_requests_section(&filter, cx))
            .children(self.tags_section(s, &filter, cx))
            .children(self.stashes_section(s, &filter, cx));
        div().w(px(metrics::columns::SIDEBAR.ideal)).flex_shrink_0().flex().flex_col().child(column).child(self.sidebar_filter_field(cx))
    }

    pub(crate) fn sidebar_filter_field(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = &self.theme;
        let filter = self.sidebar_filter.read(cx).text().trim().to_string();
        div()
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
                    .cursor_pointer().icon_wash(self.hover_color())
                    .on_click(cx.listener(|this, _, _, cx| this.sidebar_filter.update(cx, |f, cx| f.set_text("", cx))))
                    .child(icon(Icon::Close, 12., t.col(t.definition.text3)))
            }))
    }

    /// The Branches section: its header and, while it's open, its rows.
    pub(crate) fn branches_section(&self, s: &RepoSnapshot, filter: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = &self.theme;
        let matches = |name: &str| filter.is_empty() || name.to_lowercase().contains(filter);
        let open_branches = self.section_is_open("branches", true);
        let content = Content::of(s, filter);
        let is_filtering = !filter.is_empty();
        let header = self.section_header("branches", "Branches", content.branch_count(), open_branches, cx).children(self.pruned_menu().map(|entries| {
            let menu = entries.clone();
            div()
                .id("more-branch-actions")
                .mr(px(8.))
                .cursor_pointer().icon_wash(self.hover_color())
                .tooltip(crate::tooltip::tooltip(t, "More"))
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| this.open_menu(event.position(), menu.clone(), cx)))
                .child(icon(Icon::Ellipsis, 14., t.col(t.definition.text3)))
        })).on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                if let Some(entries) = this.pruned_menu() {
                    this.open_menu(event.position, entries, cx);
                }
            }),
        ).child(
            div()
                .id("new-branch")
                .cursor_pointer().icon_wash(self.hover_color())
                .on_click(cx.listener(|this, _, window, cx| this.open_new_branch(window, cx)))
                .child(icon(Icon::Plus, 14., t.col(t.definition.text3))),
        );
        let mut section = vec![header.into_any_element()];
        if self.draws_section("branches", open_branches) {
            let mut rows: Vec<AnyElement> = Vec::new();
            match (&s.status.current_branch, &s.status.current_tip) {
                (None, Some(tip)) if matches("Detached HEAD") => {
                    let title = format!("Detached HEAD ({})", &tip[..tip.len().min(7)]);
                    rows.push(self.label_row(0, Icon::DetachedHead, title).into_any_element());
                }
                // A branch with no commits yet isn't a ref git lists.
                (Some(name), None) if matches(name) => rows.push(
                    self.row_frame(0)
                        .child(self.branch_dot(t.definition.palette.accent, true))
                        .child(if t.definition.is_frost() {
                            sans(div(), t, text_style::BODY, 600).child(name.clone())
                        } else {
                            self.candy_pill(name.clone(), t.definition.palette.accent, false)
                        })
                        .into_any_element(),
                ),
                _ => {}
            }
            rows.extend(self.new_branch_drop_row(cx));
            rows.extend(content.leading.iter().map(|row| self.branch_row(s, row, 0, cx)));
            if !rows.is_empty() && !(content.other.is_empty() && content.remotes.is_empty()) {
                rows.push(if t.definition.is_frost() {
                    div().mx(px(WINDOW_EDGE)).my(px(4.)).h(px(1.)).flex_shrink_0().bg(t.col(t.definition.line)).into_any_element()
                } else {
                    div().h(px(GROUP_GAP)).flex_shrink_0().into_any_element()
                });
            }
            if !content.other.is_empty() {
                let open = is_filtering || self.section_is_open("branches.other", true);
                let count = crate::branch_list::count(&content.other);
                rows.push(self.group_row("branches.other".into(), Icon::Branch, "Other Branches", Some(count), open, 0, cx));
                rows.push(self.group_rows(s, "branches.other", &content.other, 1, (open, is_filtering), cx));
            }
            if !content.remotes.is_empty() {
                let open = is_filtering || self.section_is_open("branches.remote", false);
                rows.push(self.group_row("branches.remote".into(), Icon::RemoteBranches, "Remote Branches", Some(content.remote_count()), open, 0, cx));
                for (name, nodes) in content.remotes.iter().filter(|_| open) {
                    let id = format!("branches.remote.{name}");
                    let open = is_filtering || self.section_is_open(&id, false);
                    let key = id.clone();
                    rows.push(self.group_row(id, Icon::Remotes, name, None, open, 1, cx));
                    rows.push(self.group_rows(s, &key, nodes, 2, (open, is_filtering), cx));
                }
            }
            section.push(crate::motion::section("branches-rows", open_branches, stack(rows)).into_any_element());
        } else {
            section.push(crate::motion::bar("branches-rows", None::<Div>).into_any_element());
        }
        section
    }

    pub(crate) fn tags_section(&self, s: &RepoSnapshot, filter: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if s.tags.is_empty() {
            return Vec::new();
        }
        let tags: Vec<&(String, String)> = s.tags.iter().filter(|(name, _)| filter.is_empty() || name.to_lowercase().contains(filter)).collect();
        let open = self.section_is_open("tags", false);
        let mut section = vec![self.section_header("tags", "Tags", tags.len(), open, cx).into_any_element()];
        self.follow_rows("tags", filter, tags.iter().map(|(name, _)| name.as_str()));
        let draws = self.draws_section("tags", open);
        let height = row_height(&self.theme);
        let rows = tags.into_iter().enumerate().filter(|_| draws).map(|(ix, (name, sha))| self.moving_row("tags", name, ix, height, self.tag_row(name, sha, cx).into_any_element())).collect();
        section.push(crate::motion::section("tags-rows", open, stack(rows)).into_any_element());
        section
    }

    pub(crate) fn stashes_section(&self, s: &RepoSnapshot, filter: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if s.stashes.is_empty() {
            return Vec::new();
        }
        let stashes: Vec<_> = s.stashes.iter().filter(|e| filter.is_empty() || e.title().to_lowercase().contains(filter)).collect();
        let open = self.section_is_open("stashes", true);
        let mut section = vec![self.section_header("stashes", "Stashes", stashes.len(), open, cx).into_any_element()];
        self.follow_rows("stashes", filter, stashes.iter().map(|e| e.sha.as_str()));
        let draws = self.draws_section("stashes", open);
        let height = row_height(&self.theme);
        let rows = stashes.into_iter().enumerate().filter(|_| draws).map(|(ix, entry)| self.moving_row("stashes", &entry.sha, ix, height, self.stash_row(entry, cx).into_any_element())).collect();
        section.push(crate::motion::section("stashes-rows", open, stack(rows)).into_any_element());
        section
    }

    /// A group's rows, which close up under its own.
    fn group_rows(&self, s: &RepoSnapshot, id: &str, nodes: &[Node], depth: usize, (open, is_filtering): (bool, bool), cx: &mut Context<Self>) -> AnyElement {
        let mut rows = Vec::new();
        if self.draws_section(id, open) {
            self.push_nodes(s, nodes, depth, is_filtering, &mut rows, cx);
        }
        let name = SharedString::from(format!("rows:{id}"));
        crate::motion::section(name, open, stack(rows)).into_any_element()
    }

    fn push_nodes(&self, s: &RepoSnapshot, nodes: &[Node], depth: usize, is_filtering: bool, rows: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        for node in nodes {
            match node {
                Node::Branch(row) => rows.push(self.branch_row(s, row, depth, cx)),
                Node::Folder { id, name, children } => {
                    let key = format!("branches.folder.{id}");
                    let open = is_filtering || self.section_is_open(&key, false);
                    rows.push(self.group_row(key.clone(), Icon::Folder, name, None, open, depth, cx));
                    rows.push(self.group_rows(s, &key, children, depth + 1, (open, is_filtering), cx));
                }
            }
        }
    }

    /// A row's box, `depth` levels in.
    fn row_frame(&self, depth: usize) -> Div {
        div()
            .mx(px(WINDOW_EDGE - 2.))
            .h(px(row_height(&self.theme)))
            .flex_shrink_0()
            .pl(px(metrics::sidebar::ROW_INSET + INDENT * depth as f32))
            .pr(px(metrics::sidebar::ROW_INSET))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(self.theme.definition.radii.row))
    }

    pub(crate) fn label_row(&self, depth: usize, glyph: Icon, title: String) -> Div {
        let t = &self.theme;
        self.row_frame(depth)
            .child(div().w(px(SYMBOL_WIDTH)).flex().justify_center().child(icon(glyph, SYMBOL_WIDTH, t.col(t.definition.text2))))
            .child(sans(div().flex_1().min_w_0().truncate(), t, text_style::BODY, 500).child(title))
    }

    /// A group of branches: its chevron, its symbol, its name, and its count
    /// while it's closed.
    #[allow(clippy::too_many_arguments)]
    fn group_row(&self, id: String, glyph: Icon, title: &str, count: Option<usize>, open: bool, depth: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let d = &t.definition;
        let key = id.clone();
        self.row_frame(depth)
            .id(SharedString::from(id))
            .cursor_pointer()
            .button_wash(t.col(d.hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                // The filter opens every group; it leaves what's remembered.
                if this.sidebar_filter.read(cx).text().trim().is_empty() {
                    this.closing = open.then(|| (key.clone(), std::time::Instant::now()));
                    this.store.sidebar_expanded.insert(key.clone(), !open);
                    this.store.save();
                    cx.notify();
                }
            }))
            // In the margin before the symbol, which lines up with the rows'.
            .child(
                div()
                    .ml(px(-DISCLOSURE_WIDTH))
                    .w(px(DISCLOSURE_WIDTH - 8.))
                    .child(crate::motion::chevron("chevron", open, 10., t.col(d.text3))),
            )
            .child(div().w(px(SYMBOL_WIDTH)).flex().justify_center().child(icon(glyph, SYMBOL_WIDTH, t.col(d.text2))))
            .child(sans(div().flex_1().min_w_0().truncate(), t, text_style::BODY, 500).child(title.to_string()))
            .children(count.filter(|_| !open).map(|n| sans(div(), t, 11., 500).text_color(t.col(d.text3)).child(n.to_string())))
            .into_any_element()
    }

    /// A branch's dot, haloed for the one you're on.
    pub(crate) fn branch_dot(&self, color: Dynamic, is_current: bool) -> Div {
        let t = &self.theme;
        let dot = div().size(px(metrics::sidebar::DOT_SIZE)).rounded_full().bg(t.col(color));
        let halo = div().p(px(DOT_HALO)).rounded_full().when(is_current && !t.definition.is_frost(), |h| h.bg(crate::style::hsla(t.ref_tag_fill(color)))).child(dot);
        div().w(px(SYMBOL_WIDTH)).flex().justify_center().child(halo)
    }

    /// A branch's row: a click goes to its place, a double-click checks it
    /// out (BranchRow).
    fn branch_row(&self, s: &RepoSnapshot, row: &Row, depth: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let d = &t.definition;
        let color = if row.is_remote { s.remote_branch_color(&row.name) } else { s.branch_color(&row.name).unwrap_or(d.trunk()) };
        let place = Place::Branch(row.reference.clone());
        let selected = self.repo.place == place;
        let weight = if selected && d.sidebar_selection_is_bold { 700 } else { 500 };
        let count_color = t.col(if selected { d.sidebar_selection_text } else { d.text3 });
        let (reference, menu_reference) = (row.reference.clone(), row.reference.clone());
        let name = if row.is_current && d.is_frost() {
            sans(div().flex_1().min_w_0().truncate(), t, text_style::BODY, 600).child(row.title.clone())
        } else if row.is_current {
            div().flex_1().min_w_0().overflow_hidden().flex().child(self.candy_pill(row.title.clone(), color, false))
        } else {
            sans(div().flex_1().min_w_0().truncate(), t, text_style::BODY, weight).child(row.title.clone())
        };
        let tracking = match row.tracking {
            Tracking::None | Tracking::AheadBehind(0, 0) => None,
            Tracking::AheadBehind(ahead, behind) => Some(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap(px(4.))
                    .children((ahead > 0).then(|| self.tracking_count(format!("↑{ahead}"), d.palette.accent, 600)))
                    .children((behind > 0).then(|| self.tracking_count(format!("↓{behind}"), d.text2, 500))),
            ),
            Tracking::NotPublished => Some(div().child(icon(Icon::NoUpstream, 12., count_color))),
            Tracking::UpstreamGone => Some(div().child(icon(Icon::UpstreamGone, 12., count_color))),
        };
        let framed = self.row_frame(depth).id(SharedString::from(format!("branch:{}", row.reference)));
        self.commit_drop_target(framed, row.reference.clone(), row.is_current, cx)
            .when(selected, |r| r.bg(t.col(d.sidebar_selection)).text_color(t.col(d.sidebar_selection_text)))
            .when(!selected, |r| r.row_wash(t.col(d.hover)))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| match event.click_count() {
                2 => this.request_switch(&reference, cx),
                1 => this.show_place(place.clone(), cx),
                _ => {}
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let entries = this.branch_menu(&menu_reference);
                    this.open_menu(event.position, entries, cx);
                }),
            )
            .child(self.branch_dot(color, row.is_current))
            .child(name)
            .children(tracking)
            .into_any_element()
    }

    /// Commits ahead or behind: in a pill, or as text in Frost.
    pub(crate) fn tracking_count(&self, text: String, color: Dynamic, weight: espalier_theme::Weight) -> Div {
        let t = &self.theme;
        if t.definition.is_frost() { mono(div(), t, 11., weight).text_color(t.col(color)).child(text) } else { self.candy_pill(text, color, false) }
    }

    fn tag_row(&self, name: &str, sha: &str, cx: &mut Context<Self>) -> AnyElement {
        let (menu_name, menu_sha) = (name.to_string(), sha.to_string());
        let is_waiting = self.is_waiting_to_be_pushed(name) && self.repo.snapshot.as_ref().is_ok_and(|s| !s.remotes.is_empty());
        let arrow = is_waiting.then(|| {
            div()
                .id(SharedString::from(format!("not-pushed-{name}")))
                .flex_shrink_0()
                .tooltip(crate::tooltip::tooltip(&self.theme, "This tag hasn't been pushed yet"))
                .child(icon(Icon::CircleArrowUp, 14., self.theme.col(self.theme.definition.text3)))
        });
        self.place_row(format!("tag:{name}"), Icon::Tag, Some(TAGS), name.to_string(), Place::Tag(name.to_string()), cx)
            .children(arrow)
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let delete = if this.is_waiting_to_be_pushed(&menu_name) { MenuEntry::item } else { MenuEntry::disabled };
                    let entries = vec![
                        MenuEntry::item("Create Branch from Tag…", MenuAction::BranchFromCommit(menu_sha.clone())),
                        MenuEntry::item("Copy Tag Name", MenuAction::Copy(menu_name.clone())),
                        MenuEntry::Separator,
                        delete("Delete Tag…", MenuAction::DeleteTag(menu_name.clone())),
                    ];
                    this.open_menu(event.position, entries, cx);
                }),
            )
            .into_any_element()
    }

    fn stash_row(&self, entry: &espalier_git::StashEntry, cx: &mut Context<Self>) -> AnyElement {
        let sha = entry.sha.clone();
        self.place_row(format!("stash:{sha}"), Icon::Stashes, Some(STASHES), entry.title().to_string(), Place::Stash(sha.clone()), cx)
            .children(self.repo.stash.counts.get(&sha).map(|n| self.count_pill(*n)))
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
