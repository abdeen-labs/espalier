// The sidebar's icons style (SidebarRail.swift): a rail at the window's
// left edge, below the toolbar, in place of the sidebar's column. Changes
// and History come first, then a symbol for each section the repository
// has, which opens the section in a popover beside it, under the sidebar's
// filter. Also Changes | History in the toolbar (PlaceSwitcher.swift),
// which shows while the sidebar is hidden.

use crate::motion::Washed;
use espalier_theme::{metrics, text_style, Theme};
use gpui::{div, prelude::*, px, AnyElement, Context, Div, MouseButton, SharedString, Stateful, Window};
use serde::{Deserialize, Serialize};

use crate::icons::{icon, Icon};
use crate::repo::RepoSnapshot;
use crate::style::{card_shadow, mono, sans, ThemeExt};
use crate::tooltip::tooltip;
use crate::views::{MainWindow, Place};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SidebarStyle {
    /// The full sidebar, hidden as each window opens.
    #[default]
    Hidden,
    /// The rail.
    Icons,
}

/// A section the rail opens beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailSection {
    Branches,
    PullRequests,
    Tags,
    Stashes,
}

impl RailSection {
    fn title(self) -> &'static str {
        match self {
            Self::Branches => "Branches",
            Self::PullRequests => "Pull Requests",
            Self::Tags => "Tags",
            Self::Stashes => "Stashes",
        }
    }

    fn glyph(self) -> Icon {
        match self {
            Self::Branches => Icon::Branch,
            Self::PullRequests => Icon::PullRequest,
            Self::Tags => Icon::Tag,
            Self::Stashes => Icon::Stashes,
        }
    }

    fn contains(self, place: &Place) -> bool {
        matches!(
            (self, place),
            (Self::Branches, Place::Branch(_)) | (Self::PullRequests, Place::PullRequest(_)) | (Self::Tags, Place::Tag(_)) | (Self::Stashes, Place::Stash(_))
        )
    }
}

const SPACING: f32 = 4.;
const TOP_INSET: f32 = 8.;
const POPOVER_MAX_HEIGHT: f32 = 440.;

struct Sizes {
    width: f32,
    item: f32,
    symbol: f32,
    /// What parts History from the sections, its room included.
    group: f32,
}

/// Roomy, or Frost's compact.
fn sizes(t: &Theme) -> Sizes {
    if t.definition.is_frost() {
        Sizes { width: 52., item: 36., symbol: 15., group: 1. + 2. * SPACING }
    } else {
        Sizes { width: 56., item: 40., symbol: 17., group: 10. }
    }
}

impl MainWindow {
    pub(crate) fn is_sidebar_hidden(&self) -> bool {
        match self.store.preferences.sidebar_style {
            SidebarStyle::Hidden => !self.shows_sidebar,
            SidebarStyle::Icons => self.store.sidebar_hidden,
        }
    }

    pub(crate) fn shows_rail(&self) -> bool {
        self.store.preferences.sidebar_style == SidebarStyle::Icons && !self.store.sidebar_hidden
    }

    pub(crate) fn toggle_sidebar(&mut self) {
        match self.store.preferences.sidebar_style {
            SidebarStyle::Hidden => {
                self.closing = self.shows_sidebar.then(|| ("sidebar".to_string(), std::time::Instant::now()));
                self.shows_sidebar = !self.shows_sidebar;
            }
            SidebarStyle::Icons => {
                self.rail_popover = None;
                self.store.sidebar_hidden = !self.store.sidebar_hidden;
                self.store.save();
            }
        }
    }

    /// Shows the sidebar's filter, in the rail's first popover in the icons
    /// style, and types there.
    pub(crate) fn filter_sidebar(&mut self, cx: &mut Context<Self>) {
        match self.store.preferences.sidebar_style {
            SidebarStyle::Hidden => self.shows_sidebar = true,
            SidebarStyle::Icons => {
                self.store.sidebar_hidden = false;
                self.store.save();
                self.rail_popover = Some(RailSection::Branches);
            }
        }
        self.pending_focus = Some(gpui::Focusable::focus_handle(self.sidebar_filter.read(cx), cx));
    }

    /// Closes the rail's popover, and clears its filter.
    pub(crate) fn close_rail_popover(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = self.rail_popover.take().is_some();
        if was_open {
            self.sidebar_filter.update(cx, |f, cx| f.set_text("", cx));
        }
        was_open
    }

    fn rail_sections(&self, s: &RepoSnapshot) -> Vec<RailSection> {
        let mut sections = vec![RailSection::Branches];
        if self.github.link.as_ref().is_some_and(|l| l.account.is_some()) {
            sections.push(RailSection::PullRequests);
        }
        if !s.tags.is_empty() {
            sections.push(RailSection::Tags);
        }
        if !s.stashes.is_empty() {
            sections.push(RailSection::Stashes);
        }
        sections
    }

    /// The rail. On Home, with no repository, it shows the icons every
    /// repository has, faded.
    pub(crate) fn icon_rail(&self, snapshot: Option<&RepoSnapshot>, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let sizes = sizes(t);
        let is_enabled = snapshot.is_some();
        let place_button = |title: &'static str, glyph: Icon, place: Place, keys: &str, cx: &mut Context<Self>| {
            let selected = is_enabled && self.repo.place == place;
            self.rail_button(title, glyph, format!("{title} ({keys})"), selected, false, is_enabled)
                .when(is_enabled, |b| b.on_click(cx.listener(move |this, _, _, cx| this.show_place(place.clone(), cx))))
        };
        let badge = snapshot.and_then(|s| self.rail_badge(s));
        let changes = place_button("Changes", Icon::Changes, Place::Changes, "Ctrl+1", cx).children(badge);
        let history = place_button("History", Icon::History, Place::History, "Ctrl+2", cx);
        let group = if t.definition.is_frost() {
            div().w(px(20.)).h(px(1.)).my(px(SPACING)).bg(t.col(t.definition.line))
        } else {
            div().h(px(sizes.group))
        };
        let sections = snapshot.map_or(vec![RailSection::Branches], |s| self.rail_sections(s));
        let buttons: Vec<_> = sections
            .into_iter()
            .map(|section| {
                let is_open = self.rail_popover == Some(section);
                let selected = is_enabled && section.contains(&self.repo.place);
                self.rail_button(section.title(), section.glyph(), section.title().into(), selected, is_open, is_enabled).when(is_enabled, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        this.rail_popover = Some(section);
                        this.pending_focus = Some(gpui::Focusable::focus_handle(this.sidebar_filter.read(cx), cx));
                        cx.notify();
                    }))
                })
            })
            .collect();
        div()
            .w(px(sizes.width))
            .flex_shrink_0()
            .pt(px(TOP_INSET))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(SPACING))
            .when(!is_enabled, |rail| rail.opacity(0.45))
            .child(changes)
            .child(history)
            .child(group.flex_shrink_0())
            .children(buttons)
    }

    fn rail_button(&self, title: &'static str, glyph: Icon, tip: String, selected: bool, is_open: bool, is_enabled: bool) -> Stateful<Div> {
        let t = &self.theme;
        let d = &t.definition;
        let sizes = sizes(t);
        div()
            .id(SharedString::from(format!("rail-{title}")))
            .relative()
            .flex_shrink_0()
            .size(px(sizes.item))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(d.radii.row))
            .when(selected, |b| b.bg(t.col(d.sidebar_selection)))
            .when(!selected && is_open, |b| b.bg(t.col(d.hover)))
            .when(is_enabled, |b| {
                b.cursor_pointer().when(!selected, |b| b.button_wash(t.col(d.hover))).when(self.rail_popover.is_none(), |b| b.tooltip(tooltip(t, tip)))
            })
            .child(icon(glyph, sizes.symbol, t.col(if selected { d.sidebar_selection_icon } else { d.text2 })))
    }

    /// Changes' count at its icon's corner, or a warning while files
    /// conflict.
    fn rail_badge(&self, s: &RepoSnapshot) -> Option<Div> {
        let t = &self.theme;
        let d = &t.definition;
        let (right, top) = if d.is_frost() { (-4., -4.) } else { (-6., -3.) };
        let corner = div().absolute().right(px(right)).top(px(top));
        if has_conflicts(s) {
            return Some(corner.child(icon(Icon::StatusWarning, 11., t.col(d.modified))));
        }
        let count = s.status.files.len();
        (count > 0).then(|| {
            let label = count_label(count);
            corner.child(if d.is_frost() {
                mono(div(), t, 10., 500)
                    .px(px(4.))
                    .min_w(px(16.))
                    .h(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(t.col(d.quiet))
                    .border_1()
                    .border_color(t.col(d.line))
                    .text_color(t.col(d.text2))
                    .child(label)
            } else {
                let accent = d.palette.accent;
                div().rounded_full().bg(t.col(d.sidebar)).child(
                    sans(div(), t, 11., 700)
                        .h(px(18.))
                        .min_w(px(18.))
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(crate::style::hsla(t.c(accent).with_alpha(0.16)))
                        .text_color(t.col(accent))
                        .child(label),
                )
            })
        })
    }

    /// The open section's list beside its icon.
    pub(crate) fn rail_popover_layer(&self, s: &RepoSnapshot, cx: &mut Context<Self>) -> Option<AnyElement> {
        let section = self.rail_popover.filter(|_| self.shows_rail())?;
        let ix = self.rail_sections(s).iter().position(|shown| *shown == section)?;
        let t = &self.theme;
        let d = &t.definition;
        let sizes = sizes(t);
        let filter = self.sidebar_filter.read(cx).text().trim().to_lowercase();
        let rows = match section {
            RailSection::Branches => self.branches_section(s, &filter, cx),
            RailSection::PullRequests => self.pull_requests_section(&filter, cx),
            RailSection::Tags => self.tags_section(s, &filter, cx),
            RailSection::Stashes => self.stashes_section(s, &filter, cx),
        };
        let step = sizes.item + SPACING;
        let icon_top = metrics::toolbar::HEIGHT + TOP_INSET + 2. * step + sizes.group + SPACING + ix as f32 * step;
        // Room for the filter, one row and the card's padding stays below.
        let top = (icon_top - 6.).min(self.window_height - 160.).max(metrics::toolbar::HEIGHT);
        let room = (self.window_height - top - 80.).clamp(60., POPOVER_MAX_HEIGHT);
        let card = div()
            .id("rail-popover")
            .absolute()
            .left(px(sizes.width + 2.))
            .top(px(top))
            .w(px(metrics::columns::SIDEBAR.ideal + 40.))
            .flex()
            .flex_col()
            .pb(px(8.))
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .shadow(card_shadow(t))
            .border_1()
            .border_color(t.col(d.line))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.sidebar_filter_field(cx))
            .child(div().id("rail-list").max_h(px(room)).overflow_y_scroll().flex().flex_col().children(rows));
        Some(
            div()
                .id("rail-popover-layer")
                .occlude()
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_rail_popover(cx);
                        cx.notify();
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }

    // MARK: Changes | History in the toolbar

    pub(crate) fn place_switcher(&self, s: &RepoSnapshot, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let is_segmented = d.is_frost();
        let height = if is_segmented { metrics::control::REGULAR - 4. } else { 30. };
        let count = s.status.files.len();
        let accessory = if has_conflicts(s) {
            Some(div().child(icon(Icon::StatusWarning, 11., t.col(d.modified))))
        } else {
            (count > 0).then(|| mono(div(), t, if is_segmented { 10. } else { 11. }, 500).text_color(t.col(d.text3)).child(count_label(count)))
        };
        let tab = |title: &'static str, glyph: Icon, place: Place, keys: &str, cx: &mut Context<Self>| {
            let selected = self.repo.place == place;
            let (text, glyph_color) = match (is_segmented, selected) {
                (true, true) => (d.text, d.text),
                (false, true) => (d.sidebar_selection_text, d.sidebar_selection_icon),
                _ => (d.text2, d.text2),
            };
            let (size, weight) = if is_segmented { (12., d.quiet_button_weight) } else { (text_style::BODY, if selected { 600 } else { 500 }) };
            sans(div(), t, size, weight)
                .id(SharedString::from(format!("switch-{title}")))
                .h(px(height))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(if is_segmented { 5. } else { 7. }))
                .rounded_full()
                .cursor_pointer()
                .text_color(t.col(text))
                .map(|b| match (is_segmented, selected) {
                    (true, true) => b.bg(t.col(d.segment_selection)).shadow(card_shadow(t)),
                    (false, true) => b.bg(t.col(d.sidebar_selection)),
                    _ => b.button_wash(t.col(d.hover)),
                })
                .tooltip(tooltip(t, format!("{title} ({keys})")))
                .on_click(cx.listener(move |this, _, _: &mut Window, cx| this.show_place(place.clone(), cx)))
                .child(icon(glyph, if is_segmented { 11. } else { 15. }, t.col(glyph_color)))
                .child(title)
        };
        div()
            .flex_shrink_0()
            .p(px(2.))
            .flex()
            .gap(px(2.))
            .rounded_full()
            .bg(t.col(if is_segmented { d.field } else { d.hover }))
            .child(tab("Changes", Icon::Changes, Place::Changes, "Ctrl+1", cx).children(accessory))
            .child(tab("History", Icon::History, Place::History, "Ctrl+2", cx))
    }
}

fn has_conflicts(s: &RepoSnapshot) -> bool {
    s.status.files.iter().any(|f| f.status.kind() == espalier_git::AppFileStatusKind::Conflicted)
}

fn count_label(count: usize) -> String {
    if count > 999 { "999+".into() } else { count.to_string() }
}
