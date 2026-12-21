// The main window in the floating cards layout (Default's): the toolbar
// and sidebar on the oat backdrop, and History's two panes as cream cards
// floating on it, 10 apart, 4 after the sidebar and 12 from the window's
// edges (Shell/FloatingPanes.swift).

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use espalier_git::{get_changed_files, get_commit_diff, Changeset, Commit, FileDiff, GitRuntime};
use espalier_theme::{metrics, orchard, text_style, Dynamic, Theme};
use gpui::{
    div, prelude::*, px, uniform_list, AnyElement, Context, Div, SharedString, Window,
    WindowControlArea,
};

use crate::icons::{icon, Icon};
use crate::repo::RepoSnapshot;
use crate::style::{card_shadow, hsla, mono, sans, ThemeExt};

/// Card spacing (PaneCards).
const CARD_GAP: f32 = 10.0;
const WINDOW_EDGE: f32 = 12.0;
const AFTER_SIDEBAR: f32 = 4.0;
/// Default's pane header and History row heights (roomy rows).
const PANE_HEADER_HEIGHT: f32 = 46.0;
const HISTORY_ROW_HEIGHT: f32 = 42.0;
const HISTORY_AVATAR: f32 = 22.0;
/// Default's ref tags are pills (Metrics.Pill when not mono).
const REF_CAPSULE_HEIGHT: f32 = 20.0;
const REF_CAPSULE_PADDING: f32 = 8.0;
const REF_CAPSULE_SYMBOL: f32 = 9.0;

pub struct MainWindow {
    pub(crate) theme: Theme,
    runtime: Option<GitRuntime>,
    path: PathBuf,
    snapshot: Result<Rc<RepoSnapshot>, String>,
    pub(crate) selected_commit: Option<usize>,
    /// The selected commit's files, and the selected file's diff.
    pub(crate) changeset: Option<Result<Rc<Changeset>, String>>,
    pub(crate) selected_file: Option<usize>,
    pub(crate) diff: Option<Result<Rc<FileDiff>, String>>,
}

impl MainWindow {
    pub fn new(theme: Theme, runtime: Option<GitRuntime>, path: PathBuf, snapshot: Result<RepoSnapshot, String>) -> Self {
        let mut window = Self {
            theme,
            runtime,
            path,
            snapshot: snapshot.map(Rc::new),
            selected_commit: None,
            changeset: None,
            selected_file: None,
            diff: None,
        };
        if window.snapshot.as_ref().is_ok_and(|s| !s.commits.is_empty()) {
            window.select_commit(0);
        }
        window
    }

    /// Selects a commit, loads its files, and selects its first.
    fn select_commit(&mut self, ix: usize) {
        self.selected_commit = Some(ix);
        self.changeset = None;
        self.selected_file = None;
        self.diff = None;
        let (Ok(snapshot), Some(runtime)) = (&self.snapshot, &self.runtime) else { return };
        let Some(commit) = snapshot.commits.get(ix) else { return };
        let changeset = get_changed_files(runtime, &self.path, &commit.sha).map(Rc::new).map_err(|e| e.to_string());
        let has_files = changeset.as_ref().is_ok_and(|c| !c.files.is_empty());
        self.changeset = Some(changeset);
        if has_files {
            self.select_file(0);
        }
    }

    /// Selects a file of the selected commit and loads its diff.
    pub(crate) fn select_file(&mut self, ix: usize) {
        self.selected_file = Some(ix);
        let (Ok(snapshot), Some(runtime), Some(Ok(changeset)), Some(commit_ix)) =
            (&self.snapshot, &self.runtime, &self.changeset, self.selected_commit)
        else {
            return;
        };
        let (Some(commit), Some(file)) = (snapshot.commits.get(commit_ix), changeset.files.get(ix)) else { return };
        self.diff = Some(get_commit_diff(runtime, &self.path, &commit.sha, file).map(Rc::new).map_err(|e| e.to_string()));
    }
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.col(t.definition.backdrop))
            .text_color(t.col(t.definition.text));
        let root = sans(root, &t, text_style::BODY, 400);

        let snapshot = match &self.snapshot {
            Ok(s) => s.clone(),
            Err(message) => {
                return root
                    .child(self.toolbar(None))
                    .child(div().flex_1().flex().items_center().justify_center().child(message.clone()));
            }
        };

        root.child(self.toolbar(Some(&snapshot))).child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(self.sidebar(&snapshot))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .gap(px(CARD_GAP))
                        .pl(px(AFTER_SIDEBAR))
                        .pr(px(WINDOW_EDGE))
                        .pb(px(WINDOW_EDGE))
                        .child(self.history_card(&snapshot, cx))
                        .child(self.detail_card(&snapshot, cx)),
                ),
        )
    }
}

// MARK: - Pieces

impl MainWindow {
    /// A cream card floating on the backdrop.
    pub(crate) fn card(&self) -> Div {
        let t = &self.theme;
        div()
            .bg(t.col(t.definition.background))
            .rounded(px(t.definition.radii.card))
            .shadow(card_shadow(t))
            .overflow_hidden()
            .flex()
            .flex_col()
    }

    /// A candy pill: a fully rounded tint of `color` with its name.
    fn candy_pill(&self, label: impl Into<SharedString>, color: Dynamic, filled: bool) -> Div {
        self.candy_pill_with(None, label, color, filled)
    }

    /// A candy pill led by `glyph`, 3 before its name (RefCapsule).
    fn candy_pill_with(&self, glyph: Option<Icon>, label: impl Into<SharedString>, color: Dynamic, filled: bool) -> Div {
        let t = &self.theme;
        let (fill, text) = if filled {
            (t.col(t.definition.palette.prominent), t.col(t.definition.palette.prominent_text))
        } else {
            (hsla(t.ref_tag_fill(color)), hsla(t.ref_tag_text(color)))
        };
        let pill = div()
            .flex_shrink_0()
            .h(px(REF_CAPSULE_HEIGHT))
            .px(px(REF_CAPSULE_PADDING))
            .flex()
            .items_center()
            .rounded_full()
            .gap(px(3.))
            .bg(fill)
            .text_color(text)
            .children(glyph.map(|g| icon(g, REF_CAPSULE_SYMBOL, text)))
            .child(label.into());
        // Typography.namePill: the sans at the subheadline size, bold.
        sans(pill, t, 11.0, 700)
    }

    /// The round monogram standing in for an author's avatar, in a tone
    /// chosen by their email.
    pub(crate) fn avatar(&self, name: &str, email: &str, size: f32) -> Div {
        let t = &self.theme;
        let tones = t.definition.tones;
        let palette = [tones.cyan, tones.orange, tones.pink, tones.violet, tones.blue, tones.green];
        let hash = email.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
        let tone = palette[hash as usize % palette.len()];
        let initials: String = name
            .split_whitespace()
            .filter_map(|w| w.chars().next())
            .take(2)
            .flat_map(char::to_uppercase)
            .collect();
        let el = div()
            .flex_shrink_0()
            .size(px(size))
            .rounded_full()
            .bg(t.col(tone))
            .flex()
            .items_center()
            .justify_center()
            .text_color(t.col(t.definition.palette.prominent_text))
            .child(initials);
        sans(el, t, size * 0.4, 700)
    }

    fn toolbar(&self, snapshot: Option<&RepoSnapshot>) -> Div {
        let t = &self.theme;
        let mut bar = div()
            .h(px(metrics::toolbar::HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .pl(px(WINDOW_EDGE))
            .child(
                // The sidebar's width, where the Mac's window buttons sit.
                div()
                    .w(px(metrics::columns::SIDEBAR.ideal - WINDOW_EDGE))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .pr(px(14.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(icon(Icon::Sidebar, 17., t.col(t.definition.text3))),
            );

        if let Some(s) = snapshot {
            let branch = s.status.current_branch.clone().unwrap_or_else(|| "Detached HEAD".into());
            // The location control: the repository, then its branch.
            let location = div()
                .h(px(metrics::control::TOOLBAR))
                .px(px(14.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_full()
                .bg(t.col(t.definition.quiet_control))
                .shadow(card_shadow(t))
                .child(icon(Icon::Folder, 15., t.col(t.definition.text2)))
                .child(sans(div(), t, text_style::BODY, 700).child(s.name.clone()))
                .child(icon(Icon::ChevronRight, 12., t.col(t.definition.text3)))
                .child(icon(Icon::Branch, 15., t.col(t.definition.palette.accent)))
                .child(sans(div(), t, text_style::BODY, 700).child(branch))
                .child(icon(Icon::ChevronDown, 12., t.col(t.definition.text3)));
            bar = bar.child(location);
        }

        bar = bar.child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag));

        if let Some(s) = snapshot {
            let search = div()
                .w(px(metrics::toolbar::SEARCH_WIDTH))
                .h(px(metrics::control::TOOLBAR))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded_full()
                .bg(t.col(t.definition.quiet_control))
                .gap(px(8.))
                .shadow(card_shadow(t))
                .text_color(t.col(t.definition.text3))
                .child(icon(Icon::Search, 14., t.col(t.definition.text3)))
                .child("Search Commits");
            let ahead = s.status.ahead_behind.map(|(a, _)| a).unwrap_or(0);
            let (glyph, label, count) = match (&s.status.current_upstream_branch, ahead) {
                (None, _) => (Icon::ArrowUp, "Publish Branch".to_string(), None),
                (Some(up), n) if n > 0 => {
                    (Icon::ArrowUp, format!("Push {}", up.split('/').next().unwrap_or("origin")), Some(n))
                }
                (Some(up), _) => (Icon::Fetch, format!("Fetch {}", up.split('/').next().unwrap_or("origin")), None),
            };
            // The prominent capsule standing on its lip.
            let lip = t.c(t.definition.palette.prominent).blended(0.25, espalier_theme::Color::BLACK);
            let mut push = div()
                .h(px(metrics::control::TOOLBAR))
                .px(px(16.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_full()
                .bg(t.col(t.definition.palette.prominent))
                .border_b(px(t.definition.control_lip))
                .border_color(hsla(lip))
                .text_color(t.col(t.definition.palette.prominent_text))
                .child(icon(glyph, 15., t.col(t.definition.palette.prominent_text)))
                .child(sans(div(), t, text_style::BODY, t.definition.prominent_button_weight).child(label));
            if let Some(n) = count {
                push = push.child(
                    mono(div(), t, 11.0, 600)
                        .px(px(6.))
                        .rounded_full()
                        .bg(hsla(t.c(t.definition.palette.prominent_text).with_alpha(0.22)))
                        .child(format!("↑{n}")),
                );
            }
            bar = bar
                .child(search)
                .child(div().w(px(metrics::toolbar::SEARCH_SPACING)))
                .child(push)
                .child(div().w(px(14.)))
                .child(icon(Icon::Info, 17., t.col(t.definition.text2)))
                .child(div().w(px(12.)))
                .child(icon(Icon::More, 17., t.col(t.definition.text2)))
                .child(div().w(px(WINDOW_EDGE)));
        }

        // Windows' caption buttons, quiet glyphs at the toolbar's end.
        let caption = |glyph: Icon, area: WindowControlArea| {
            div()
                .id(glyph.path())
                .w(px(46.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.col(t.definition.text2))
                .hover(|s| s.bg(t.col(t.definition.hover)))
                .window_control_area(area)
                .child(icon(glyph, if glyph == Icon::Maximize { 12. } else { 15. }, t.col(t.definition.text2)))
        };
        bar.child(caption(Icon::Minimize, WindowControlArea::Min))
            .child(caption(Icon::Maximize, WindowControlArea::Max))
            .child(caption(Icon::Close, WindowControlArea::Close))
    }

    fn sidebar(&self, s: &RepoSnapshot) -> Div {
        let t = &self.theme;
        let place = |glyph: Icon, label: &str, count: Option<usize>, selected: bool| {
            let mut row = div()
                .mx(px(WINDOW_EDGE - 2.))
                .h(px(32.))
                .px(px(metrics::sidebar::ROW_INSET))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(t.definition.radii.row));
            if selected {
                row = row
                    .bg(t.col(t.definition.sidebar_selection))
                    .text_color(t.col(t.definition.sidebar_selection_text));
            }
            let weight = if selected && t.definition.sidebar_selection_is_bold { 700 } else { 500 };
            let tint = if selected { t.definition.palette.accent } else { t.definition.text2 };
            row = row.child(icon(glyph, metrics::sidebar::GLYPH_SIZE - 2., t.col(tint)));
            row = row.child(sans(div().flex_1(), t, text_style::BODY, weight).child(label.to_string()));
            if let Some(n) = count {
                row = row.child(mono(div(), t, 11.0, 500).text_color(t.col(t.definition.text3)).child(n.to_string()));
            }
            row
        };
        let section = |label: &str, count: Option<usize>, open: bool, add: bool| {
            let mut head = div()
                .mx(px(WINDOW_EDGE - 2.))
                .mt(px(14.))
                .h(px(28.))
                .px(px(metrics::sidebar::ROW_INSET - 6.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(icon(if open { Icon::ChevronDown } else { Icon::ChevronRight }, 12., t.col(t.definition.text3)))
                .child(sans(div(), t, t.definition.section_label_size + 2.0, t.definition.section_label_weight).child(label.to_string()));
            if let Some(n) = count {
                head = head.child(mono(div(), t, 11.0, 500).text_color(t.col(t.definition.text3)).child(n.to_string()));
            }
            if add {
                head = head.child(div().flex_1()).child(icon(Icon::Plus, 14., t.col(t.definition.text3)));
            }
            head
        };

        let changes = s.status.files.len();
        let mut column = div()
            .w(px(metrics::columns::SIDEBAR.ideal))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .pt(px(4.))
            .child(place(Icon::Changes, "Changes", Some(changes), false))
            .child(place(Icon::History, "History", None, true))
            .child(section("Branches", None, true, true));

        for branch in &s.branches {
            let dot_color = if branch.is_current { t.definition.palette.accent } else { orchard::LEAF };
            let mut row = div()
                .mx(px(WINDOW_EDGE - 2.))
                .h(px(32.))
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
        // The sidebar's filter field, at its foot.
        let filter = div()
            .mx(px(WINDOW_EDGE - 2.))
            .mb(px(WINDOW_EDGE))
            .h(px(metrics::control::REGULAR))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded_full()
            .bg(t.col(t.definition.quiet_control))
            .text_color(t.col(t.definition.text3))
            .child(icon(Icon::Filter, 14., t.col(t.definition.text3)))
            .child("Filter");
        column
            .child(section("Tags", Some(s.tag_count), false, false))
            .child(div().flex_1())
            .child(filter)
    }

    fn history_card(&self, s: &RepoSnapshot, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let header = div()
            .h(px(PANE_HEADER_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .px(px(14.))
            .gap(px(10.))
            .child(
                // The Simple and Graph segments, Graph chosen.
                div()
                    .h(px(metrics::control::REGULAR))
                    .p(px(2.))
                    .flex()
                    .rounded_full()
                    .bg(t.col(t.definition.field))
                    .child(
                        sans(div(), &t, text_style::BODY, 600)
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_color(t.col(t.definition.text2))
                            .child(icon(Icon::SimpleList, 13., t.col(t.definition.text2)))
                            .child("Simple"),
                    )
                    .child(
                        sans(div(), &t, text_style::BODY, 600)
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon(Icon::Graph, 13., t.col(t.definition.text)))
                            .rounded_full()
                            .bg(t.col(t.definition.segment_selection))
                            .shadow(card_shadow(&t))
                            .child("Graph"),
                    ),
            )
            .child(
                // A small quiet capsule (12 in the quiet weight, 26 high)
                // with its chevron at 9 in tertiary text, 6 after the title.
                sans(div(), &t, 12.0, t.definition.quiet_button_weight)
                    .flex_shrink_0()
                    .h(px(metrics::control::SMALL))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .gap(px(6.))
                    // Default's quiet capsules are flat: the field fill.
                    .bg(t.col(t.definition.field))
                    .child("Local Branches")
                    .child(icon(Icon::ChevronUpDown, 9., t.col(t.definition.text3))),
            )
            // Shown whole or not at all: after an empty first item, a count
            // without room wraps to a second line, which the one-line box
            // clips.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(20.))
                    .overflow_hidden()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .child(div().w(px(0.)).h(px(20.)))
                    .child(
                        div()
                            .flex_shrink_0()
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .text_size(px(12.0 * t.definition.fonts.text_scale))
                            .text_color(t.col(t.definition.text3))
                            .child(format!("{} commits", s.commits.len())),
                    ),
            );

        let commits = s.commits.clone();
        let changed = s.status.files.len();
        let selected = self.selected_commit;
        let list = uniform_list(
            "history",
            commits.len() + usize::from(changed > 0),
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|ix| {
                        let row = if changed > 0 && ix == 0 {
                            this.uncommitted_row(changed)
                        } else {
                            let commit_ix = ix - usize::from(changed > 0);
                            this.commit_row(&commits[commit_ix], commit_ix, selected == Some(commit_ix), cx)
                        };
                        div().w_full().px(px(8.)).child(row).into_any_element()
                    })
                    .collect()
            }),
        )
        .flex_1();

        self.card()
            .flex_basis(px(metrics::columns::GRAPH_LIST.ideal))
            .flex_shrink(1.)
            .min_w(px(metrics::columns::GRAPH_LIST.min))
            .child(header)
            .child(list)
    }

    /// The graph's lane: a line through a node, the trunk's color.
    fn graph_cell(&self, hollow: bool) -> Div {
        let t = &self.theme;
        let lane = t.col(t.definition.palette.accent);
        let width = t.definition.graph.line_width;
        let node = div().size(px(12.)).rounded_full().border(px(width)).border_color(lane);
        let node = if hollow { node.bg(t.col(t.definition.background)) } else { node.bg(lane) };
        div()
            .w(px(metrics::graph::LEADING_INSET + t.definition.graph.lane_pitch + metrics::graph::TRAILING_INSET))
            .h_full()
            .flex_shrink_0()
            .relative()
            .child(
                div()
                    .absolute()
                    .left(px(metrics::graph::LEADING_INSET + 6. - width / 2.))
                    .top_0()
                    .bottom_0()
                    .w(px(width))
                    .bg(lane),
            )
            .child(div().absolute().left(px(metrics::graph::LEADING_INSET)).top(px(HISTORY_ROW_HEIGHT / 2. - 6.)).child(node))
    }

    fn uncommitted_row(&self, changed: usize) -> AnyElement {
        let t = &self.theme;
        div()
            .id("uncommitted")
            .h(px(HISTORY_ROW_HEIGHT))
            .w_full()
            .flex()
            .items_center()
            .gap(px(metrics::graph::SPACING))
            .child(self.graph_cell(true))
            .child(sans(div(), t, text_style::BODY, 500).child("Uncommitted Changes"))
            .child(self.candy_pill(
                format!("{changed} changed file{}", if changed == 1 { "" } else { "s" }),
                t.definition.palette.accent,
                false,
            ))
            .into_any_element()
    }

    fn commit_row(&self, c: &Commit, ix: usize, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let mut row = div()
            .id(("commit", ix))
            .h(px(HISTORY_ROW_HEIGHT))
            .w_full()
            .pr(px(metrics::graph::TRAILING_PADDING))
            .flex()
            .items_center()
            .gap(px(metrics::graph::SPACING))
            .rounded(px(t.definition.radii.row))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.selected_commit != Some(ix) {
                    this.select_commit(ix);
                }
                cx.notify();
            }))
            .child(self.graph_cell(false))
            .child(self.avatar(&c.author.name, &c.author.email, HISTORY_AVATAR));
        if selected {
            row = row.bg(t.col(t.definition.selection));
        } else {
            row = row.hover(|s| s.bg(t.col(t.definition.hover)));
        }
        for tag in c.tags.iter().take(1) {
            row = row.child(self.candy_pill_with(Some(Icon::Tag), tag.clone(), orchard::HONEY, false));
        }
        // Medium titles; bold for HEAD's commit, the first in the log.
        let weight = if ix == 0 { 700 } else { 500 };
        let summary = sans(div().flex_1().min_w_0().truncate(), t, text_style::BODY, weight);
        let summary = if c.is_merge_commit() { summary.text_color(t.col(t.definition.text2)) } else { summary };
        row.child(summary.child(c.summary.clone()))
            .child(div().flex_shrink_0().text_color(t.col(t.definition.text3)).child(short_time(c.author.seconds)))
            .into_any_element()
    }
}

// MARK: - Times

fn now_seconds() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// A month and day from Unix seconds (UTC).
fn month_day(seconds: i64) -> (usize, i64) {
    // Howard Hinnant's civil-from-days.
    let z = seconds.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (month as usize, day)
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// History's time column: "2h" today, then "Nov 23".
pub(crate) fn short_time(seconds: i64) -> String {
    let elapsed = now_seconds() - seconds;
    match elapsed {
        e if e < 60 => "now".into(),
        e if e < 3600 => format!("{}m", e / 60),
        e if e < 86_400 => format!("{}h", e / 3600),
        _ => {
            let (m, d) = month_day(seconds);
            format!("{} {d}", MONTHS[m - 1])
        }
    }
}

/// "2 hours ago", as the commit header says it.
pub(crate) fn relative_time(seconds: i64) -> String {
    let elapsed = (now_seconds() - seconds).max(0);
    let (n, unit) = match elapsed {
        e if e < 60 => return "just now".into(),
        e if e < 3600 => (e / 60, "minute"),
        e if e < 86_400 => (e / 3600, "hour"),
        e if e < 30 * 86_400 => (e / 86_400, "day"),
        e if e < 365 * 86_400 => (e / (30 * 86_400), "month"),
        e => (e / (365 * 86_400), "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}
