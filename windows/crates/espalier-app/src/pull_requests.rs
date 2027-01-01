// Pull requests: their section in the sidebar, the place of one with its
// checks, description and changes, and the toolbar's chip for the current
// branch's (PullRequestsSection, PullRequestScreen, ChecksList,
// PullRequestChip).

use crate::motion::Washed;
use std::collections::HashMap;
use std::rc::Rc;

use espalier_git::{pull_request_changes, urls_match, Changeset, DiffSource, ExecOptions, RangeChanges};
use espalier_github::{checks_summary, checks_title, duration_text, group_checks, is_dot_com, is_failure, Check, CombinedChecks, PullRequest, Tone};
use espalier_theme::{metrics, text_style, Dynamic};
use gpui::{div, prelude::*, px, uniform_list, AnyElement, Context, Div, SharedString, Stateful};

use crate::detail::{split_path, TILE_SIZE};
use crate::diff_view::DiffPlace;
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::style::{card_shadow, sans, ThemeExt};
use crate::tooltip::tooltip;
use crate::views::{MainWindow, Place};

/// The places' colors: plum and blueberry.
pub(crate) const PULL_REQUESTS: Dynamic = Dynamic::fixed(0xD34B8E, 0xBA3D7C);
const BRANCHES: Dynamic = Dynamic::fixed(0x4767E0, 0x4A63D6);
const OVERVIEW_WIDTH: f32 = 440.;
const POPOVER_WIDTH: f32 = 400.;
const FILES_HEIGHT: f32 = 200.;

#[derive(Default)]
pub struct PullRequestView {
    /// The pull request and head commit whose changes are loaded.
    shown: Option<(u64, String)>,
    pub changes: Option<Result<Option<Rc<RangeChanges>>, String>>,
    pub selected: Option<usize>,
    pub(crate) diff: crate::diff_view::DiffPane,
    /// The checks opened or closed by hand.
    expanded: HashMap<u64, bool>,
    /// Where the toolbar's checks popover is open, and whose it is.
    pub(crate) popover: Option<(gpui::Pixels, u64)>,
}

fn tone_glyph(tone: Tone) -> Icon {
    match tone {
        Tone::Success => Icon::StatusClean,
        Tone::Failure => Icon::StatusInvalid,
        Tone::Pending => Icon::DetachedHead,
        Tone::Neutral => Icon::Skipped,
    }
}

impl MainWindow {
    pub(crate) fn tone_color(&self, tone: Tone) -> gpui::Hsla {
        let d = &self.theme.definition;
        self.theme.col(match tone {
            Tone::Success => d.add,
            Tone::Failure => d.delete,
            Tone::Pending => d.modified,
            Tone::Neutral => d.text2,
        })
    }

    pub(crate) fn checks_glyph(&self, tone: Tone, size: f32) -> gpui::Svg {
        icon(tone_glyph(tone), size, self.tone_color(tone))
    }

    // MARK: Loading

    /// Loads what a pull request's place shows.
    pub(crate) fn open_pull_request(&mut self, number: u64, cx: &mut Context<Self>) {
        self.load_pull_request_changes(number, cx);
        if !self.github.detailed.contains(&number) {
            self.load_checks(number, cx);
        }
    }

    /// The list was read again: one that closed keeps its place, which says
    /// it can't be loaded.
    pub(crate) fn reconcile_pull_request(&mut self) {
        let Place::PullRequest(number) = self.repo.place else { return };
        let head = self.pull_request(number).map(|p| (number, p.head.sha.clone()));
        if self.repo.pull.shown.is_some() && head.is_some() && self.repo.pull.shown != head {
            // Read again at the next draw.
            self.repo.pull.shown = None;
        }
    }

    /// Reads the changes since the pull request left its base, off the main
    /// thread; nothing when they're the ones shown.
    pub(crate) fn load_pull_request_changes(&mut self, number: u64, cx: &mut Context<Self>) {
        let (Some(runtime), Some(pull)) = (self.runtime.clone(), self.pull_request(number)) else { return };
        let shown = Some((number, pull.head.sha.clone()));
        if self.repo.pull.shown == shown {
            return;
        }
        let head = pull.head.sha.clone();
        let base_url = pull.base.repo.as_ref().map(|r| r.clone_url.clone()).unwrap_or_default();
        let mut bases: Vec<String> = self
            .github
            .remotes
            .iter()
            .filter(|(_, url)| urls_match(url, &base_url))
            .map(|(name, _)| format!("refs/remotes/{name}/{}", pull.base.name))
            .collect();
        bases.push(pull.base.sha.clone());
        if self.repo.pull.shown.as_ref().map(|(n, _)| *n) != Some(number) {
            self.repo.pull.expanded.clear();
        }
        self.repo.pull.shown = shown.clone();
        self.repo.pull.changes = None;
        self.repo.pull.selected = None;
        self.repo.pull.diff.clear();
        let path = self.repo.path.clone();
        let task = cx.background_executor().spawn(async move { pull_request_changes(&runtime, &path, &head, &bases, &ExecOptions::default()) });
        cx.spawn(async move |this, cx| {
            let read = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.repo.pull.shown != shown {
                    return;
                }
                let has_files = matches!(&read, Ok(Some(c)) if !c.files.files.is_empty());
                this.repo.pull.changes = Some(read.map(|c| c.map(Rc::new)).map_err(|e| e.to_string()));
                if has_files {
                    this.select_pull_file(0);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The files the toolbar's field leaves, by index.
    pub(crate) fn shown_pull_files(&self) -> Vec<usize> {
        let Some(Ok(Some(changes))) = &self.repo.pull.changes else { return Vec::new() };
        changes.files.files.iter().enumerate().filter(|(_, f)| espalier_core::search::fuzzy_matches(&self.repo.search.text, &f.path)).map(|(ix, _)| ix).collect()
    }

    /// Selects the first file left when the selected one isn't.
    pub(crate) fn reconcile_pull_filter(&mut self) {
        let shown = self.shown_pull_files();
        if let (Some(&first), true) = (shown.first(), self.repo.pull.selected.is_none_or(|ix| !shown.contains(&ix))) {
            self.select_pull_file(first);
        }
    }

    /// The pull request's newest commit, once its changes are read.
    pub(crate) fn shown_pull_head(&self) -> Option<String> {
        let Some(Ok(Some(changes))) = &self.repo.pull.changes else { return None };
        Some(changes.head.clone()).filter(|head| head.len() >= 40 && head.bytes().all(|b| b.is_ascii_hexdigit()))
    }

    fn select_pull_file(&mut self, ix: usize) {
        let Some(Ok(Some(changes))) = &self.repo.pull.changes else { return };
        let Some(file) = changes.files.files.get(ix) else { return };
        let source = DiffSource::Range { base: changes.base.clone(), head: changes.head.clone(), file: file.clone() };
        self.repo.pull.selected = Some(ix);
        self.load_diff(DiffPlace::PullRequest, source);
    }

    // MARK: The sidebar

    /// The Pull Requests section; nothing for a repository no account
    /// reaches on GitHub.
    pub(crate) fn pull_requests_section(&self, filter: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.github.link.as_ref().is_none_or(|l| l.account.is_none()) {
            return Vec::new();
        }
        let t = self.theme;
        let d = &t.definition;
        let number = filter.trim_start_matches('#');
        let pulls = self.github.pulls.as_deref();
        let shown: Vec<&PullRequest> = pulls
            .unwrap_or_default()
            .iter()
            .filter(|p| {
                filter.is_empty()
                    || p.title.to_lowercase().contains(filter)
                    || p.user.login.to_lowercase().contains(filter)
                    || (!number.is_empty() && p.number.to_string().contains(number))
            })
            .collect();
        let open = self.section_is_open("pull-requests", true);
        let header = self
            .section_header("pull-requests", "Pull Requests", shown.len(), open || pulls.is_none(), cx)
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    this.open_menu(event.position, vec![MenuEntry::item("Refresh Pull Requests", MenuAction::RefreshPullRequests)], cx);
                }),
            )
            .children((self.github.is_loading && pulls.is_none()).then(|| self.spinner(12.)));
        let mut section = vec![header.into_any_element()];
        let mut rows: Vec<AnyElement> = Vec::new();
        if !self.draws_section("pull-requests", open) {
            section.push(crate::motion::bar("pull-request-rows", None::<Div>).into_any_element());
            return section;
        }
        if pulls.is_some_and(|p| p.is_empty()) {
            rows.push(
                sans(div(), &t, 12., 400)
                    .px(px(metrics::sidebar::ROW_INSET + 10.))
                    .py(px(4.))
                    .text_color(t.col(d.text3))
                    .child("No pull requests are open.")
                    .into_any_element(),
            );
        }
        let current = self.current_pull_request().map(|p| p.number);
        rows.extend(shown.into_iter().map(|p| self.pull_request_row(p, current == Some(p.number), cx)));
        section.push(crate::motion::section("pull-request-rows", open, crate::sidebar::stack(rows)).into_any_element());
        section
    }

    pub(crate) fn spinner(&self, size: f32) -> AnyElement {
        self.spinner_in(size, self.theme.col(self.theme.definition.text3))
    }

    pub(crate) fn spinner_in(&self, size: f32, color: gpui::Hsla) -> AnyElement {
        use gpui::AnimationExt;
        let turn = gpui::Animation::new(std::time::Duration::from_millis(900)).repeat();
        icon(Icon::Busy, size, color)
            .with_animation("github-spinner", turn, |svg, at| svg.with_transformation(gpui::Transformation::rotate(gpui::percentage(at))))
            .into_any_element()
    }

    fn opened(&self, pull: &PullRequest) -> String {
        crate::formatting::relative_time(pull.created())
    }

    fn pull_request_row(&self, pull: &PullRequest, is_current: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let number = pull.number;
        let place = Place::PullRequest(number);
        let selected = self.repo.place == place;
        let checks = self.github.checks.get(&number).and_then(Option::as_ref);
        let glyph = match checks {
            Some(checks) if !selected => self.checks_glyph(checks.tone, 15.),
            Some(checks) => icon(tone_glyph(checks.tone), 15., t.col(d.sidebar_selection_icon)),
            None => icon(Icon::PullRequest, 15., t.col(if selected { d.sidebar_selection_icon } else if d.is_frost() { d.text2 } else { PULL_REQUESTS })),
        };
        let draft = if pull.draft { " • Draft" } else { "" };
        let mut tip = format!("#{number} opened {} by {}{draft}", self.opened(pull), pull.user.login);
        if let Some(checks) = checks {
            tip = format!("{tip}\n{}", checks.tooltip());
        }
        let weight = if is_current || (selected && d.sidebar_selection_is_bold) { 700 } else { 500 };
        div()
            .id(SharedString::from(format!("pull:{number}")))
            .mx(px(crate::views::WINDOW_EDGE - 2.))
            .h(px(crate::sidebar::row_height(&t)))
            .flex_shrink_0()
            .px(px(metrics::sidebar::ROW_INSET))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(d.radii.row))
            .cursor_pointer()
            .when(selected, |r| r.bg(t.col(d.sidebar_selection)).text_color(t.col(d.sidebar_selection_text)))
            .when(!selected, |r| r.row_wash(t.col(d.hover)))
            .when(self.menu.is_none(), |r| r.tooltip(tooltip(&t, tip)))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| match event.click_count() {
                2 => this.check_out_pull_request(number, false, cx),
                1 => this.show_place(place.clone(), cx),
                _ => {}
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let item = if this.can_check_out_pull_request(number) { MenuEntry::item } else { MenuEntry::disabled };
                    let mut entries = vec![
                        item("Check Out", MenuAction::CheckOutPullRequest(number)),
                        item("Check Out in New Worktree…", MenuAction::WorktreeForPullRequest(number)),
                    ];
                    if let Some(url) = this.pull_request_url(number) {
                        entries.extend([MenuEntry::Separator, MenuEntry::item("View Pull Request on GitHub", MenuAction::OpenUrl(url))]);
                    }
                    this.open_menu(event.position, entries, cx);
                }),
            )
            .child(div().w(px(15.)).flex_shrink_0().child(glyph))
            .child(sans(div().flex_shrink_0(), &t, 12., 500).when(!selected, |n| n.text_color(t.col(d.text2))).child(format!("#{number}")))
            .child(sans(div().flex_1().min_w_0().truncate(), &t, text_style::BODY, weight).child(pull.title.clone()))
            .children(pull.draft.then(|| self.quiet_capsule("Draft")))
            .into_any_element()
    }

    fn can_check_out_pull_request(&self, number: u64) -> bool {
        self.repo.busy.is_none()
            && self.repo.snapshot.as_ref().is_ok_and(|s| s.in_progress.is_none())
            && self.current_pull_request().is_none_or(|p| p.number != number)
    }

    pub(crate) fn quiet_capsule(&self, label: &str) -> Div {
        let t = &self.theme;
        sans(div(), t, 11., 500)
            .flex_shrink_0()
            .px(px(7.))
            .py(px(1.))
            .rounded_full()
            .bg(t.col(t.definition.field))
            .text_color(t.col(t.definition.text2))
            .child(label.to_string())
    }

    // MARK: The toolbar

    /// The current branch's pull request beside the search field.
    pub(crate) fn pull_request_chip(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let pull = self.current_pull_request()?;
        let t = self.theme;
        let d = &t.definition;
        let number = pull.number;
        let checks = self.github.checks.get(&number).and_then(Option::as_ref);
        let tip = match checks {
            Some(checks) => format!("Pull request #{number} · {}", checks.tooltip()),
            None => format!("Pull request #{number}"),
        };
        Some(
            div()
                .id("pull-request-chip")
                .flex_shrink_0()
                .mr(px(8.))
                .h(px(metrics::control::TOOLBAR))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded_full()
                .bg(t.col(d.quiet_control))
                .when(!d.is_frost(), |b| b.shadow(card_shadow(&t)))
                .cursor_pointer().button_wash(self.hover_color())
                .when(self.repo.pull.popover.is_none(), |b| b.tooltip(tooltip(&t, tip)))
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    this.repo.pull.popover = Some((event.position().x, number));
                    this.load_checks(number, cx);
                    cx.notify();
                }))
                .child(icon(Icon::PullRequest, 14., t.col(PULL_REQUESTS)))
                .child(sans(div(), &t, text_style::BODY, 600).child(format!("#{number}")))
                .children(checks.map(|c| self.checks_glyph(c.tone, 13.))),
        )
    }

    /// The checks popover under the chip (ChecksPopover).
    pub(crate) fn checks_popover(&self, window: &gpui::Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (x, number) = self.repo.pull.popover?;
        let t = self.theme;
        let d = &t.definition;
        let left = (x - px(POPOVER_WIDTH / 2.)).min(window.viewport_size().width - px(POPOVER_WIDTH + 12.)).max(px(12.));
        let card = div()
            .id("checks-popover")
            .absolute()
            .top(px(metrics::toolbar::HEIGHT))
            .left(left)
            .w(px(POPOVER_WIDTH))
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .overflow_hidden()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().id("checks-popover-list").max_h(px(480.)).overflow_y_scroll().p(px(14.)).child(self.checks_section(number, false, cx)))
            .child(div().h(px(1.)).bg(t.col(d.line)))
            .child(div().px(px(12.)).py(px(8.)).flex().justify_end().child(self.small_button("show-pull-request", "Show Pull Request").on_click(cx.listener(move |this, _, _, cx| {
                this.repo.pull.popover = None;
                this.show_place(Place::PullRequest(number), cx);
            }))));
        Some(
            div()
                .id("checks-popover-layer")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.repo.pull.popover = None;
                        cx.notify();
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }

    // MARK: The place

    pub(crate) fn pull_request_place(&self, number: u64, cx: &mut Context<Self>) -> Div {
        let Some(pull) = self.pull_request(number) else { return self.missing_pull_request(number, cx) };
        let t = self.theme;
        let d = &t.definition;
        let is_cards = !d.is_frost();
        let parts = [self.pull_request_header(pull, cx), self.checks_section(number, true, cx), self.description_section(pull)];
        let mut column = div().id(("pull-request-overview", number)).size_full().overflow_y_scroll().flex().flex_col();
        if is_cards {
            column = column.gap(px(10.)).children(parts.map(|part| self.card().flex_shrink_0().p(px(16.)).child(part)));
        } else {
            column = column.p(px(16.)).gap(px(12.));
            for (ix, part) in parts.into_iter().enumerate() {
                column = column.children((ix > 0).then(|| div().h(px(1.)).flex_shrink_0().bg(t.col(d.line)))).child(part.flex_shrink_0());
            }
        }
        let column = div().w(px(OVERVIEW_WIDTH)).flex_shrink_0().h_full().child(column);
        self.panes(vec![column, self.pull_request_changes_card(pull, cx)])
    }

    fn missing_pull_request(&self, number: u64, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let card = self.card().flex_1();
        // The first read isn't done, so nothing is known to be missing.
        if self.github.pulls.is_none() && self.github.is_loading {
            return self.panes(vec![card.items_center().justify_center().child(self.spinner(20.))]);
        }
        let open = self.pull_request_url(number).map(|url| {
            self.sheet_button("missing-on-github", "View on GitHub".into(), false, cx.listener(move |_, _, _, cx| cx.open_url(&url))).into_any_element()
        });
        let message = crate::messages::Message {
            symbol: Icon::PullRequest,
            title: format!("Pull Request #{number}"),
            tint: Some(PULL_REQUESTS),
            tiles: Some(crate::messages::Tiles::Diagonal),
            is_large: false,
        };
        let text = "Couldn't load this pull request. It may have been closed, or its branch deleted.";
        self.panes(vec![card.child(self.centered_message(message, Some(sans(div(), &t, 12., 400).child(text)), open))])
    }

    fn pull_request_header(&self, pull: &PullRequest, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let number = pull.number;
        let title = div()
            .flex()
            .items_start()
            .gap(px(8.))
            .child(sans(div().flex_1().min_w_0(), &t, if d.is_frost() { 15. } else { 17. }, if d.is_frost() { 600 } else { 700 }).child(crate::selectable::selectable(&t, "pull-title", pull.title.clone())))
            .children(pull.draft.then(|| self.quiet_capsule("Draft")));
        let strong = |text: String| sans(div(), &t, 12., if d.is_frost() { 400 } else { 600 }).when(!d.is_frost(), |s| s.text_color(t.col(d.text))).child(text);
        let opened = sans(div(), &t, 12., 400)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .text_color(t.col(d.text2))
            .child(strong(format!("#{number}")))
            .child(format!("opened {} by", self.opened(pull)))
            .child(self.github_avatar(&pull.user.login, &pull.user.avatar_url, 16.))
            .child(strong(pull.user.login.clone()));
        let name = |name: String, color: Dynamic| self.candy_pill(name, color, false).min_w_0().max_w_full().overflow_hidden();
        let branches = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(name(pull.base.name.clone(), BRANCHES))
            .child(sans(div(), &t, 12., 400).text_color(t.col(d.text3)).child("←"))
            .child(name(pull.head_label(), PULL_REQUESTS));
        let is_current = self.current_pull_request().is_some_and(|p| p.number == number);
        let can = self.can_check_out_pull_request(number);
        let check_out = if is_current {
            sans(div(), &t, text_style::BODY, 500)
                .h(px(28.))
                .flex()
                .items_center()
                .gap(px(5.))
                .text_color(t.col(d.text2))
                .child(icon(Icon::Check, 13., t.col(d.add)))
                .child("Checked Out")
                .into_any_element()
        } else {
            div()
                .when(!can, |b| b.opacity(0.45))
                .child(self.sheet_button("check-out-pull", "Check Out".into(), true, cx.listener(move |this, _, _, cx| {
                    if this.can_check_out_pull_request(number) {
                        this.check_out_pull_request(number, false, cx);
                    }
                })))
                .into_any_element()
        };
        let is_enterprise = self.github.link.as_ref().and_then(|l| l.account.as_ref()).is_some_and(|a| !is_dot_com(&a.endpoint));
        let view = if is_enterprise { "View on GitHub Enterprise" } else { "View on GitHub" };
        let buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(check_out)
            .children(can.then(|| self.sheet_button("pull-worktree", "New Worktree…".into(), false, cx.listener(move |this, _, _, cx| this.check_out_pull_request(number, true, cx)))))
            .children(self.pull_request_url(number).map(|url| self.sheet_button("pull-on-github", view.into(), false, cx.listener(move |_, _, _, cx| cx.open_url(&url)))));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().flex().flex_col().gap(px(8.)).child(title).child(opened).child(branches))
            .child(buttons)
    }

    fn overview_heading(&self, title: &str) -> Div {
        let t = &self.theme;
        sans(div(), t, 11., if t.definition.is_frost() { 600 } else { 700 }).text_color(t.col(t.definition.text3)).child(title.to_string())
    }

    fn description_section(&self, pull: &PullRequest) -> Div {
        let t = &self.theme;
        let body = if pull.body.trim().is_empty() {
            sans(div(), t, text_style::BODY, 400).text_color(t.col(t.definition.text2)).child("No description provided.")
        } else {
            crate::markdown::document(t, &pull.body)
        };
        div().flex().flex_col().gap(px(8.)).child(self.overview_heading("Description")).child(body)
    }

    // MARK: Checks

    fn checks_section(&self, number: u64, has_heading: bool, cx: &mut Context<Self>) -> Div {
        let section = div().flex().flex_col().gap(px(10.)).children(has_heading.then(|| self.overview_heading("Checks")));
        let t = self.theme;
        let d = &t.definition;
        let quiet = |text: &str| sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child(text.to_string());
        match self.github.checks.get(&number) {
            None => section.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .py(px(8.))
                    .child(sans(div(), &t, 13., 700).child("Stand By"))
                    .child(quiet("Check runs incoming!")),
            ),
            Some(None) => section.child(quiet("There are no checks for this pull request.")),
            Some(Some(checks)) => {
                let is_loading = !self.github.detailed.contains(&number);
                section.child(self.checks_header(number, checks, cx)).children(group_checks(&checks.checks).into_iter().map(|group| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(group.name.map(|name| sans(div(), &t, 12., 600).text_color(t.col(d.text2)).child(name)))
                        .children(self.check_rows(number, &group.checks, is_loading, cx))
                }))
            }
        }
    }

    fn checks_header(&self, number: u64, checks: &CombinedChecks, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let has_failures = checks.checks.iter().any(|c| is_failure(c) && c.suite.is_some());
        let can_rerun = checks.checks.iter().any(|c| c.suite.is_some());
        let rerun = can_rerun.then(|| {
            let label = if has_failures { "Re-run ⌄" } else { "Re-run Checks" };
            self.small_button("rerun-checks", label).on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if has_failures {
                    let entries = vec![
                        MenuEntry::item("Re-run Failed Checks", MenuAction::RerunChecks { number, failed_only: true }),
                        MenuEntry::item("Re-run All Checks", MenuAction::RerunChecks { number, failed_only: false }),
                    ];
                    this.open_menu(event.position(), entries, cx);
                } else {
                    this.repo.pull.popover = None;
                    this.request_rerun(number, false, None, cx);
                }
            }))
        });
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(self.checks_glyph(checks.tone, 20.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(sans(div(), &t, text_style::BODY, 600).child(checks_title(&checks.checks)))
                    .child(
                        sans(div(), &t, 12., 400)
                            .text_color(t.col(d.text2))
                            .child(checks_summary(checks.checks.iter().map(|c| (c.status, c.conclusion.as_ref())), "check")),
                    ),
            )
            .children(rerun)
    }

    fn check_rows(&self, number: u64, checks: &[&Check], is_loading: bool, cx: &mut Context<Self>) -> Vec<Div> {
        let t = self.theme;
        let d = &t.definition;
        let mut first_failure = checks.iter().find(|c| is_failure(c)).map(|c| c.id);
        checks
            .iter()
            .map(|check| {
                let id = check.id;
                let by_default = first_failure.take_if(|f| *f == id).is_some();
                let open = self.repo.pull.expanded.get(&id).copied().unwrap_or(by_default);
                let tone = Tone::of(check.status, check.conclusion.as_ref());
                let row = div()
                    .id(("check", id))
                    .group("check")
                    .min_h(px(30.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(d.radii.row))
                    .cursor_pointer()
                    .button_wash(t.col(d.hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.repo.pull.expanded.insert(id, !open);
                        cx.notify();
                    }))
                    .child(self.checks_glyph(tone, 14.))
                    .child(sans(div().min_w_0().truncate(), &t, text_style::BODY, 500).child(check.name.clone()))
                    .child(sans(div().flex_1().min_w_0().truncate(), &t, 12., 400).text_color(t.col(d.text2)).child(check.description.clone()))
                    .children(check.suite.is_some().then(|| {
                        div()
                            .id(("rerun-check", id))
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .invisible()
                            .group_hover("check", |s| s.visible())
                            .button_wash(t.col(d.field))
                            .tooltip(tooltip(&t, format!("Re-run {}", check.name)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.repo.pull.popover = None;
                                this.request_rerun(number, false, Some(id), cx);
                            }))
                            .child(icon(Icon::Fetch, 12., t.col(d.text2)))
                    }))
                    .child(crate::motion::chevron("chevron", open, 12., t.col(d.text3)));
                div().flex().flex_col().child(row).children(open.then(|| self.check_steps(check, is_loading, cx)))
            })
            .collect()
    }

    fn check_steps(&self, check: &Check, is_loading: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let list = div().pl(px(28.)).pr(px(6.)).pt(px(2.)).pb(px(6.)).flex().flex_col().gap(px(2.));
        let steps = check.steps.as_deref().unwrap_or_default();
        if steps.is_empty() {
            if is_loading {
                return list.child(self.spinner(12.));
            }
            let url = check.url.clone();
            return list
                .gap(px(6.))
                .child(sans(div(), &t, 12., 400).text_color(t.col(d.text2)).child("There are no steps to display for this check."))
                .children(url.map(|url| {
                    div().flex().child(
                        self.small_button("check-details", "View Check Details")
                            .id(("check-details", check.id))
                            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                    )
                }));
        }
        list.children(steps.iter().map(|step| {
            let tone = Tone::of(step.status, step.conclusion.as_ref());
            let url = check.url.as_ref().map(|url| format!("{url}#step:{}:1", step.number));
            div()
                .id(SharedString::from(format!("step-{}-{}", check.id, step.number)))
                .group("step")
                .h(px(24.))
                .px(px(4.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(d.radii.small))
                .child(self.checks_glyph(tone, 12.))
                .child(sans(div().flex_1().min_w_0().truncate(), &t, 12., 400).child(step.name.clone()))
                .child(sans(div().flex_shrink_0(), &t, 11., 400).text_color(t.col(d.text2)).child(duration_text(step.started_at.as_deref(), step.completed_at.as_deref())))
                .child(div().invisible().group_hover("step", |s| s.visible()).child(icon(Icon::OpenLink, 11., t.col(d.text3))))
                .when_some(url, |row, url| {
                    row.cursor_pointer()
                        .button_wash(t.col(d.hover))
                        .tooltip(tooltip(&t, format!("View {} on GitHub", step.name)))
                        .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
                })
        }))
    }

    // MARK: Changes

    fn pull_request_changes_card(&self, pull: &PullRequest, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let number = pull.number;
        let card = self.card().flex_1().min_w_0();
        let changes = match &self.repo.pull.changes {
            None => return card.items_center().justify_center().child(self.spinner(20.)),
            Some(Err(error)) => return card.child(self.plain_message(Icon::StatusWarning, "Couldn't Load Changes", Some(error), Some(d.modified), None)),
            Some(Ok(None)) => {
                let button = self.can_check_out_pull_request(number).then(|| {
                    self.sheet_button("check-out-for-changes", "Check Out".into(), true, cx.listener(move |this, _, _, cx| this.check_out_pull_request(number, false, cx)))
                });
                let button = button.map(|b| b.into_any_element());
                return card.child(self.plain_message(Icon::FileSearch, "Changes Not Available", Some("Check out this pull request to see its changes."), None, button));
            }
            Some(Ok(Some(changes))) => changes.clone(),
        };
        let files = &changes.files.files;
        if files.is_empty() {
            return card.child(self.plain_message(Icon::FileSearch, "No Changes", Some("This pull request doesn't change any files."), None, None));
        }
        let (added, deleted) = files.iter().fold((0, 0), |(a, d), f| (a + f.added.unwrap_or(0), d + f.deleted.unwrap_or(0)));
        let heading = div()
            .h(px(d.pane_header_height()))
            .flex_shrink_0()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(sans(div(), &t, text_style::BODY, 700).child("Changed Files"))
            .child(sans(div(), &t, 12., 500).text_color(t.col(d.text3)).child(crate::formatting::count(files.len())))
            .child(div().flex_1())
            .child(self.row_count_pills(added, deleted));
        let row = crate::changes::row_height(&t);
        let shown = self.shown_pull_files();
        let count = shown.len();
        let list_files = changes.clone();
        let list = uniform_list(
            "pull-request-files",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| range.map(|at| this.pull_file_row(&list_files.files, shown[at], cx)).collect()),
        )
        .h(px((count as f32 * row).min(FILES_HEIGHT)))
        .flex_shrink_0();
        if count == 0 {
            return card.child(heading).child(self.no_matching_files(format!("No changed files match \u{201c}{}\u{201d}.", self.repo.search.text), cx));
        }
        let card = card.child(heading).child(list).child(div().mt(px(8.)).h(px(1.)).flex_shrink_0().bg(t.col(d.line)));
        let Some(file) = self.repo.pull.selected.and_then(|ix| files.get(ix)) else { return card };
        let counts = self.count_pills(file.added.unwrap_or(0), file.deleted.unwrap_or(0)).into_any_element();
        let header = self.diff_header(DiffPlace::PullRequest, (&file.path, file.old_path.as_deref(), file.kind), counts, None, cx);
        card.child(header).child(self.diff_body(DiffPlace::PullRequest, None, cx))
    }

    fn pull_file_row(&self, files: &Changeset, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let file = &files.files[ix];
        let (name, dir) = split_path(&file.path);
        let selected = self.repo.pull.selected == Some(ix);
        let (path, opened) = (file.path.clone(), file.path.clone());
        let row = div()
            .id(("pull-file", ix))
            .h(px(crate::changes::row_height(&t)))
            .px(px(crate::changes::ROW_PADDING))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(d.radii.row))
            .when(selected, |r| r.bg(t.col(d.selection)))
            .when(!selected, |r| r.row_wash(t.col(d.hover)))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    return this.open_committed_file(&opened);
                }
                this.select_pull_file(ix);
                cx.notify();
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    this.select_pull_file(ix);
                    let entries = this.file_menu_in(DiffPlace::PullRequest, &path);
                    this.open_menu(event.position, entries, cx);
                }),
            )
            .child(self.status_tile(file.kind, TILE_SIZE))
            .child(sans(div().flex_shrink_0().max_w(px(260.)).truncate(), &t, 13., crate::changes::row_name_weight(&t)).child(name.to_string()))
            .child(sans(div().flex_1().min_w_0().truncate(), &t, 12., 400).text_color(t.col(d.text3)).child(dir.to_string()))
            .child(self.row_count_pills(file.added.unwrap_or(0), file.deleted.unwrap_or(0)));
        div().w_full().px(px(crate::changes::row_inset(&t))).child(row).into_any_element()
    }
}
