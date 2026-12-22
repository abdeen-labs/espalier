// Home, an overview of the work in every repository (HomeScreen, HomeView,
// HomeCards), and the shelf of it above an open repository (WorkShelf).
// Cards in Default; Frost lists them as rows between hairlines.

use espalier_core::work::{self, Arrangement, Board, Head, Headline, Operation, Phase, Piece};
use espalier_theme::{metrics, text_style, BranchColors, Dynamic};
use gpui::{div, prelude::*, px, AnyElement, Context, Div, MouseButton, SharedString, Stateful};

use crate::formatting::{self, relative_time};
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::pull_requests::PULL_REQUESTS;
use crate::style::{card_shadow, hsla, mono, sans, ThemeExt};
use crate::tooltip::tooltip;
use crate::views::{MainWindow, AFTER_SIDEBAR, WINDOW_EDGE};
use crate::work::{counted, head_name, kind_of, short_path, step, Route, Step};

// Metrics.Home.
const PAGE_INSET: f32 = 14.;
const PAGE_TOP: f32 = 8.;
const PAGE_BOTTOM: f32 = 20.;
const LABEL_INSET: f32 = 6.;
const HEADING_BOTTOM: f32 = 16.;
const SECTION_SPACING: f32 = 18.;
const CARD_SPACING: f32 = 12.;
const CARD_MIN_WIDTH: f32 = 300.;
const CARD_MIN_HEIGHT: f32 = 196.;
const PEEK_TILE: f32 = 19.;
const UNSEEN_DOT: f32 = 8.;
const OWNER_MAX_WIDTH: f32 = 160.;
const PROGRESS_ROW: f32 = 40.;
const QUIET_HEADER: f32 = 34.;
const QUIET_ROW: f32 = 30.;
const JUMP_FIELD: f32 = 280.;

const CHANGES: Dynamic = Dynamic::fixed(0xF0862A, 0xD9741A);
const SUCCESS: Dynamic = Dynamic::fixed(0x3E9A57, 0x338448);

/// How many cards a row of `width` holds.
fn columns(width: f32) -> usize {
    (((width + CARD_SPACING) / (CARD_MIN_WIDTH + CARD_SPACING)).floor() as usize).max(1)
}

/// What a piece of work says: its mark and color, its few words, and more.
struct Wording {
    glyph: Icon,
    color: Dynamic,
    title: String,
    detail: Option<String>,
}

/// A card at `target` cards from the one at `at`, if there is one there.
fn moved(at: usize, key: &str, columns: usize, count: usize) -> Option<usize> {
    let to = match key {
        "left" if !at.is_multiple_of(columns) => at - 1,
        "right" if (at + 1) % columns != 0 => at + 1,
        "up" => at.checked_sub(columns)?,
        // The last row may be short of a card below.
        "down" if at / columns < (count - 1) / columns => (at + columns).min(count - 1),
        _ => return None,
    };
    (to < count).then_some(to)
}

impl MainWindow {
    fn wording(&self, piece: &Piece) -> Option<Wording> {
        let d = &self.theme.definition;
        let (warning, error) = (d.modified, d.destructive[1]);
        let changed = piece.state.as_ref().and_then(|s| s.last_changed).map(|at| format!("last changed {}", relative_time(at)));
        let say = |glyph, color, title: String, detail: Option<String>| Some(Wording { glyph, color, title, detail });
        match piece.phase {
            Phase::ChangingNow(files) => return say(Icon::ChangingNow, d.palette.accent, "Changing now".into(), Some(format!("{} so far", counted(files, "file", "files")))),
            Phase::WaitingOnChecks(number) => return say(Icon::Waiting, d.text3, "Waiting on checks".into(), Some(format!("#{number}"))),
            _ => {}
        }
        match piece.headline.as_ref()? {
            Headline::OperationStopped(operation, conflicts) => {
                let name = match operation {
                    Operation::Rebase => "Rebase",
                    Operation::Merge => "Merge",
                    Operation::CherryPick => "Cherry-pick",
                    Operation::Revert => "Revert",
                };
                let detail = (*conflicts > 0).then(|| format!("{} conflicts", counted(*conflicts, "file has", "files have")));
                say(Icon::StatusWarning, warning, format!("{name} stopped"), detail)
            }
            Headline::ChecksFailing(p) => say(Icon::StatusInvalid, error, "Checks failing".into(), Some(format!("on #{}, {}", p.number, relative_time(p.updated)))),
            Headline::ChangesRequested(p) => say(Icon::Prompts, PULL_REQUESTS, "Changes requested".into(), Some(format!("on #{}, {}", p.number, relative_time(p.updated)))),
            Headline::FilesChanged(n) => say(Icon::Changes, CHANGES, format!("{} changed", counted(*n, "file", "files")), changed),
            Headline::CommitsToPush(n) => say(Icon::ArrowUp, d.palette.accent, format!("{} to push", counted(*n as usize, "commit", "commits")), changed),
            Headline::Merged(p) => say(Icon::Merge, SUCCESS, "Merged".into(), Some(match p.merged {
                Some(at) => format!("#{} into {}, {}", p.number, p.base, relative_time(at)),
                None => format!("#{} into {}", p.number, p.base),
            })),
            Headline::CommitsToPull(n) => say(Icon::ArrowDown, d.text2, format!("{} to pull", counted(*n as usize, "commit", "commits")), changed),
            Headline::PushedWithoutPullRequest => say(Icon::PullRequest, d.text2, "No pull request yet".into(), None),
        }
    }

    // MARK: Home

    pub(crate) fn home_screen(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        if !self.store.preferences.shows_status_icons {
            return div().flex_1().min_h_0().flex().items_center().justify_center().child(self.status_off(cx));
        }
        let pieces = self.pieces();
        let board = work::board(&pieces, self.work.pinned());
        let focused = board.needs_you.iter().position(|p| Some(&p.worktree) == self.work.focused.as_ref()).unwrap_or(0);
        let is_cards = !t.definition.is_frost();
        let columns = if is_cards { columns(self.window_width - 2. * PAGE_INSET) } else { 1 };

        let mut page = div().w_full().flex().flex_col().px(px(PAGE_INSET)).pt(px(PAGE_TOP)).pb(px(PAGE_BOTTOM)).child(self.home_heading(&pieces, &board, cx));
        if !board.needs_you.is_empty() {
            page = page.child(if is_cards {
                let cards = board.needs_you.iter().enumerate().map(|(ix, p)| self.home_card(p, ix == focused, cx).into_any_element()).collect();
                grid(cards, columns)
            } else {
                self.rows(board.needs_you.iter().enumerate().map(|(ix, p)| self.home_row(p, ix == focused, cx)).collect())
            });
        }
        if !board.in_progress.is_empty() {
            let label = sans(div(), &t, t.definition.section_label_size, t.definition.section_label_weight).text_color(t.col(t.definition.text2)).pl(px(LABEL_INSET)).pb(px(9.)).child("In Progress");
            let rows: Vec<AnyElement> = board.in_progress.iter().map(|p| self.progress_card(p, cx).into_any_element()).collect();
            let list = if is_cards { grid(rows, columns) } else { self.rows(rows) };
            page = page.child(div().pt(px(SECTION_SPACING)).flex().flex_col().child(label).child(list));
        }
        if !board.quiet.is_empty() {
            page = page.child(div().pt(px(SECTION_SPACING)).child(self.quiet_section(&board, columns, cx)));
        }
        let count = board.needs_you.len();
        let needs_you = board.needs_you;
        div().flex_1().min_h_0().flex().child(
            div()
                .id("home")
                .flex_1()
                .min_w_0()
                .overflow_y_scroll()
                .track_focus(&self.work_focus)
                .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                    let key = event.keystroke.key.as_str();
                    if event.keystroke.modifiers.modified() || count == 0 {
                        return;
                    }
                    if key == "enter" {
                        this.take_step(&needs_you[focused], cx);
                    } else if let Some(to) = moved(focused, key, columns, count) {
                        this.work.focused = Some(needs_you[to].worktree.clone());
                    } else {
                        return;
                    }
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(page),
        )
    }

    /// Home while nothing says what repositories are up to.
    fn status_off(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        div()
            .max_w(px(380.))
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .gap(px(8.))
            .child(icon(Icon::Hidden, 30., t.col(d.text3)))
            .child(sans(div().pt(px(6.)), &t, 15., 700).child("Status Icons Are Off"))
            .child(
                sans(div(), &t, 12., 400)
                    .text_color(t.col(d.text2))
                    .child("Home shows what needs you from each repository's status, which Espalier keeps up to date while status icons are on."),
            )
            .child(div().pt(px(8.)).child(self.sheet_button(
                "turn-on-status",
                "Turn On Status Icons".into(),
                true,
                cx.listener(|this, _, _, cx| this.set_status_icons(true, cx)),
            )))
    }

    pub(crate) fn set_status_icons(&mut self, is_on: bool, cx: &mut Context<Self>) {
        self.change_preferences(|p| p.shows_status_icons = is_on, cx);
        if is_on {
            for path in self.store.repositories.iter().map(|r| r.path.clone()).collect::<Vec<_>>() {
                self.read_soon(&path, false, cx);
            }
        }
        cx.notify();
    }

    fn home_heading(&self, pieces: &[Piece], board: &Board, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let count = board.needs_you.len();
        let title = match count {
            0 => "Nothing needs you".to_string(),
            1 => "1 thing needs you".into(),
            n => format!("{} things need you", formatting::count(n)),
        };
        let mut summary = Vec::new();
        let unseen = pieces.iter().filter(|p| p.is_unseen).count();
        if unseen > 0 {
            summary.push(format!("{} changed since you last looked.", formatting::count(unseen)));
        }
        let going = board.in_progress.len();
        if going > 0 {
            let more = if count > 0 { " more" } else { "" };
            summary.push(format!("{}{more} {} in progress.", formatting::count(going), if going == 1 { "is" } else { "are" }));
        }
        if self.work.is_scanning {
            summary.push("Looking for repositories…".into());
        } else if board.checking > 0 {
            summary.push(format!("Checking {}…", counted(board.checking, "repository", "repositories")));
        } else if count == 0 && going == 0 && !board.quiet.iter().any(|q| q.is_dismissed) {
            summary.push("Everything is clean and in sync.".into());
        }
        let (size, weight) = if d.is_frost() { (20., 600) } else { (26., 800) };
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(sans(div(), &t, size, weight).when(count == 0 && board.checking > 0, |h| h.invisible()).child(title))
            .child(sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child(summary.join(" ")));

        let mut buttons = div().flex_shrink_0().flex().items_center().gap(px(9.));
        if let Some(all) = &self.work.fetch_all {
            let label = if all.done == 0 { "Fetching…".into() } else { format!("Fetching {} of {}", formatting::count(all.done), formatting::count(all.total)) };
            buttons = buttons
                .child(self.spinner(14.))
                .child(sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child(label))
                .child(self.large_button("stop-fetch-all", None, "Stop", "Stop Fetch All").on_click(cx.listener(|this, _, _, cx| this.stop_fetch_all(cx))));
        } else {
            buttons = buttons.child(
                self.large_button("fetch-all", Some(Icon::Fetch), "Fetch All", "Fetch every repository").on_click(cx.listener(|this, _, _, cx| this.fetch_all(cx))),
            );
        }
        let pushes = board.push_all.len();
        if self.work.is_pushing_all {
            buttons = buttons.child(self.large_button("push-all", None, "Pushing…", "Push every branch with commits to push").opacity(0.5).child(self.spinner(13.)));
        } else if pushes > 0 {
            buttons = buttons.child(
                self.large_button("push-all", Some(Icon::ArrowUp), "Push All", "Push every branch with commits to push")
                    .child(self.count_label(formatting::count(pushes), None))
                    .on_click(cx.listener(|this, _, _, cx| this.request_push_all(cx))),
            );
        }
        div().px(px(LABEL_INSET)).pb(px(HEADING_BOTTOM)).flex().items_center().gap(px(16.)).child(text).child(buttons)
    }

    fn large_button(&self, id: &'static str, glyph: Option<Icon>, label: &str, help: &str) -> Stateful<Div> {
        let t = &self.theme;
        let d = &t.definition;
        sans(div(), t, text_style::BODY, d.quiet_button_weight)
            .id(id)
            .h(px(metrics::control::TOOLBAR))
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded_full()
            .cursor_pointer()
            .bg(t.col(d.quiet_control))
            .when(!d.is_frost(), |b| b.shadow(card_shadow(t)))
            .hover(|s| s.bg(t.col(d.hover)))
            .when(self.sheet.is_none(), |b| b.tooltip(tooltip(t, help.to_string())))
            .children(glyph.map(|g| icon(g, 14., t.col(d.text2))))
            .child(label.to_string())
    }

    /// A count: a pill, tinted when it has a color, or Frost's plain text.
    fn count_label(&self, text: String, color: Option<Dynamic>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        if d.is_frost() {
            return mono(div().flex_shrink_0(), t, 11., 500).text_color(t.col(color.unwrap_or(d.text3))).child(text);
        }
        let (fill, ink) = match color {
            Some(color) => (hsla(t.ref_tag_fill(color)), hsla(t.ref_tag_text(color))),
            None => (t.col(d.field), t.col(d.text2)),
        };
        sans(div(), t, 11., 700).flex_shrink_0().h(px(18.)).min_w(px(18.)).px(px(6.)).flex().items_center().justify_center().rounded_full().bg(fill).text_color(ink).child(text)
    }

    /// The changed files, then the commits ahead and behind.
    fn pending_counts(&self, piece: &Piece) -> Vec<Div> {
        let Some(state) = &piece.state else { return Vec::new() };
        let accent = self.theme.definition.palette.accent;
        let mut counts = Vec::new();
        if state.changed_files > 0 {
            let text = if state.changed_files > 999 { "999+".into() } else { state.changed_files.to_string() };
            counts.push(self.count_label(text, Some(accent)));
        }
        let (ahead, behind) = state.ahead_behind.unwrap_or_default();
        if ahead > 0 {
            counts.push(self.count_label(format!("↑{ahead}"), Some(accent)));
        }
        if behind > 0 {
            counts.push(self.count_label(format!("↓{behind}"), None));
        }
        counts
    }

    /// A branch in the color its name has everywhere, or a detached
    /// HEAD's commit.
    fn work_branch(&self, piece: &Piece) -> Option<AnyElement> {
        let t = &self.theme;
        let head = piece.state.as_ref()?.head.as_ref()?;
        let name = head_name(head);
        let is_branch = !matches!(head, Head::Detached(_));
        if !is_branch || t.definition.is_frost() {
            return Some(mono(div().min_w_0().truncate(), t, 11., 500).text_color(t.col(t.definition.text2)).child(name).into_any_element());
        }
        let colors = BranchColors::new(&t.definition, std::slice::from_ref(&name), None, None);
        let color = colors.color_for_branch(&name).unwrap_or_else(|| colors.trunk());
        Some(div().min_w_0().overflow_hidden().flex().child(self.candy_pill(name, color, false)).into_any_element())
    }

    fn unseen_dot(&self, piece: &Piece, size: f32) -> Option<Stateful<Div>> {
        let t = &self.theme;
        piece.is_unseen.then(|| {
            div()
                .id(SharedString::from(format!("unseen:{}", piece.worktree)))
                .flex_shrink_0()
                .size(px(size))
                .rounded_full()
                .bg(t.col(t.definition.palette.accent))
                .tooltip(tooltip(t, "Changed since you last looked"))
        })
    }

    fn dismiss_button(&self, piece: &Piece, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = &self.theme;
        let dismissed = piece.clone();
        div()
            .id(SharedString::from(format!("dismiss:{}", piece.worktree)))
            .flex_shrink_0()
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .hover(|s| s.bg(t.col(t.definition.hover)))
            .tooltip(tooltip(t, "Dismiss until it changes"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.dismiss_work(&dismissed, cx);
            }))
            .child(icon(Icon::Close, 10., t.col(t.definition.text3)))
    }

    fn owner_label(&self, piece: &Piece) -> Option<Div> {
        let t = &self.theme;
        let path = self.listed(&piece.repository).filter(|_| piece.needs_owner)?;
        Some(sans(div().max_w(px(OWNER_MAX_WIDTH)).truncate(), t, 12., 400).text_color(t.col(t.definition.text3)).child(self.owner_of(&path)))
    }

    /// The card's button, prominent on the card with the keyboard.
    fn step_button(&self, piece: &Piece, is_focused: bool, is_small: bool, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let t = self.theme;
        let d = &t.definition;
        let (label, action) = step(piece)?;
        let is_running = self.work.running.contains(&piece.worktree);
        let label = match action {
            Step::Push if is_running => "Pushing…",
            Step::CleanUp(_) if is_running => "Cleaning Up…",
            _ => label,
        };
        let height = if is_small { metrics::control::SMALL } else { metrics::control::REGULAR };
        let weight = if is_focused { d.prominent_button_weight } else { d.quiet_button_weight };
        let button = sans(div(), &t, if is_small { 12. } else { text_style::BODY }, weight)
            .id(SharedString::from(format!("step:{}", piece.worktree)))
            .flex_shrink_0()
            .h(px(height))
            .px(px(if is_small { 12. } else { 14. }))
            .flex()
            .items_center()
            .rounded_full()
            .map(|b| {
                if is_focused {
                    let lip = t.c(d.palette.prominent).blended(0.25, espalier_theme::Color::BLACK);
                    b.bg(t.col(d.palette.prominent)).border_b(px(d.control_lip)).border_color(hsla(lip)).text_color(t.col(d.palette.prominent_text))
                } else {
                    b.bg(t.col(d.field)).hover(|s| s.bg(t.col(d.hover)))
                }
            })
            .child(label);
        if is_running {
            return Some(button.opacity(0.5));
        }
        let piece = piece.clone();
        Some(button.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.take_step(&piece, cx);
        })))
    }

    /// Opens the work on a click, and its menu on a right click.
    fn opens(&self, element: Stateful<Div>, piece: &Piece, cx: &mut Context<Self>) -> Stateful<Div> {
        let (opened, asked) = (piece.clone(), piece.clone());
        element
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let route = match step(&opened) {
                    Some((_, Step::Go(route @ (Route::Changes | Route::Checks(_) | Route::PullRequest(_))))) => route,
                    _ => Route::Open,
                };
                this.open_work(&opened.repository, &opened.worktree, route, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let entries = this.work_menu(&asked);
                    this.open_menu(event.position, entries, cx);
                }),
            )
    }

    fn work_menu(&self, piece: &Piece) -> Vec<MenuEntry> {
        let mut entries = Vec::new();
        if self.is_on_home() && piece.phase == Phase::NeedsYou {
            entries.push(MenuEntry::item("Dismiss", MenuAction::DismissWork(Box::new(piece.clone()))));
        }
        let is_pinned = self.work.pinned().contains(&piece.repository);
        entries.push(MenuEntry::item(if is_pinned { "Unpin Repository" } else { "Pin Repository" }, MenuAction::TogglePin(piece.repository.clone())));
        if let Some(path) = self.listed(&piece.repository) {
            entries.push(MenuEntry::Separator);
            entries.extend(self.repository_menu(&path));
        }
        if let Some(path) = self.worktree_path(&piece.worktree).filter(|_| !piece.is_current) {
            entries.push(MenuEntry::Separator);
            entries.extend([
                MenuEntry::item("Copy Worktree Name", MenuAction::Copy(crate::home::repository_name(&path))),
                MenuEntry::item("Copy Worktree Path", MenuAction::Copy(path.display().to_string())),
                MenuEntry::item("Show Worktree in Explorer", MenuAction::ShowInExplorer(path)),
            ]);
        }
        entries
    }

    fn home_card(&self, piece: &Piece, is_focused: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let d = &t.definition;
        let words = self.wording(piece);
        let head = div()
            .flex()
            .items_center()
            .gap(px(7.))
            .child(sans(div().min_w_0().truncate(), &t, 15., 700).child(piece.title.clone()))
            .children(self.owner_label(piece))
            .children(self.work_branch(piece))
            .child(div().flex_1())
            .children(self.unseen_dot(piece, UNSEEN_DOT))
            .child(self.dismiss_button(piece, cx));
        let line = words.map(|w| {
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(icon(w.glyph, 14., t.col(w.color)).flex_shrink_0())
                .child(sans(div().flex_shrink_0(), &t, text_style::BODY, 600).child(w.title.clone()))
                .children(w.detail.map(|detail| sans(div().min_w_0().truncate(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child(detail)))
        });
        let ring = gpui::BoxShadow {
            color: hsla(t.accent().with_alpha(0.55)),
            offset: gpui::point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(2.),
            inset: false,
        };
        let card = div()
            .id(SharedString::from(format!("card:{}", piece.worktree)))
            .size_full()
            .min_h(px(CARD_MIN_HEIGHT))
            .pt(px(15.))
            .pl(px(16.))
            .pb(px(12.))
            .pr(px(16.))
            .flex()
            .flex_col()
            .gap(px(9.))
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .shadow(if is_focused { [vec![ring], card_shadow(&t)].concat() } else { card_shadow(&t) })
            .child(head)
            .children(line)
            .child(self.peek(piece))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .children(self.step_button(piece, is_focused, false, cx))
                    .children(is_focused.then(|| sans(div(), &t, 12., 400).text_color(t.col(d.text3)).child("Enter")))
                    .child(div().flex_1())
                    .children(self.pending_counts(piece)),
            );
        self.opens(card, piece, cx)
    }

    /// A few of the files, commits, or the pull request the headline is
    /// about.
    fn peek(&self, piece: &Piece) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let list = div().flex().flex_col().gap(px(5.));
        let line = |text: String| sans(div().min_w_0().truncate(), t, 12., 400).text_color(t.col(d.text2)).child(text);
        let Some(state) = &piece.state else { return list };
        let more = |list: Div, count: usize| if count > 0 { list.child(line(format!("and {} more", formatting::count(count))).text_color(t.col(d.text3))) } else { list };
        match &piece.headline {
            Some(Headline::ChecksFailing(p) | Headline::ChangesRequested(p)) => {
                list.child(sans(div().line_clamp(2), t, 12., 400).text_color(t.col(d.text2)).child(p.title.clone()))
            }
            Some(Headline::Merged(_)) => {
                let what = if piece.is_current { "Its branch is" } else { "Its worktree and branch are" };
                list.child(sans(div(), t, 12., 400).text_color(t.col(d.text2)).child(format!("{what} still on this PC.")))
            }
            Some(Headline::CommitsToPush(n)) => {
                let rows = state.unpushed.iter().take(3).map(|subject| {
                    let bullet = div().size(px(7.)).rounded_full().border(px(1.5)).border_color(t.col(d.text3));
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(div().w(px(PEEK_TILE)).h(px(PEEK_TILE)).flex_shrink_0().flex().items_center().justify_center().child(bullet))
                        .child(line(subject.clone()))
                });
                more(list.children(rows), (*n as usize).saturating_sub(state.unpushed.len().min(3)))
            }
            Some(Headline::OperationStopped(..) | Headline::FilesChanged(_)) => {
                let rows = state.sample.iter().take(3).map(|(path, letter)| {
                    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path).to_string();
                    div().flex().items_center().gap(px(7.)).child(self.status_tile(kind_of(*letter), PEEK_TILE)).child(line(name))
                });
                more(list.children(rows), state.changed_files.saturating_sub(state.sample.len().min(3)))
            }
            _ => list,
        }
    }

    /// Frost's rows, with hairlines between them.
    fn rows(&self, rows: Vec<AnyElement>) -> Div {
        let line = self.theme.col(self.theme.definition.line);
        let rows = rows.into_iter().enumerate().map(|(ix, row)| div().when(ix > 0, |r| r.border_t_1().border_color(line)).child(row));
        div().flex().flex_col().border_y_1().border_color(line).children(rows)
    }

    fn home_row(&self, piece: &Piece, is_focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let small = |text: String, color: Dynamic| sans(div().min_w_0().truncate(), &t, 12., 400).text_color(t.col(color)).child(text);
        let peek = piece.state.as_ref().and_then(|s| match &piece.headline {
            Some(Headline::CommitsToPush(_)) => s.unpushed.first().cloned(),
            Some(Headline::ChecksFailing(p) | Headline::ChangesRequested(p)) => Some(p.title.clone()),
            Some(Headline::OperationStopped(..) | Headline::FilesChanged(_)) => {
                let names: Vec<&str> = s.sample.iter().take(3).map(|(p, _)| p.trim_end_matches('/').rsplit('/').next().unwrap_or(p)).collect();
                (!names.is_empty()).then(|| names.join(", "))
            }
            _ => None,
        });
        let line = self.wording(piece).map(|w| {
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(icon(w.glyph, 12., t.col(w.color)).flex_shrink_0())
                .child(sans(div().flex_shrink_0(), &t, 12., 500).child(w.title.clone()))
                .children(w.detail.map(|detail| small(detail, d.text2)))
                .children(peek.map(|peek| small(peek, d.text3)))
        });
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(sans(div().min_w_0().truncate(), &t, 13., 600).child(piece.title.clone()))
                    .children(self.owner_label(piece))
                    .children(self.work_branch(piece))
                    .children(self.unseen_dot(piece, UNSEEN_DOT)),
            )
            .children(line);
        let row = div()
            .id(SharedString::from(format!("card:{}", piece.worktree)))
            .px(px(10.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(9.))
            .map(|r| if is_focused { r.bg(t.col(d.selection)) } else { r.hover(|s| s.bg(t.col(d.hover))) })
            .child(text)
            .children(self.pending_counts(piece))
            .children(self.step_button(piece, is_focused, true, cx))
            .child(self.dismiss_button(piece, cx));
        self.opens(row, piece, cx).into_any_element()
    }

    fn progress_card(&self, piece: &Piece, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let d = &t.definition;
        let is_row = d.is_frost();
        let words = self.wording(piece).map(|w| {
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(icon(w.glyph, 13., t.col(w.color)).flex_shrink_0())
                .child(sans(div().flex_shrink_0(), &t, text_style::BODY, 500).child(w.title.clone()))
                .children(w.detail.map(|detail| sans(div().min_w_0().truncate(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child(detail)))
        });
        let name = div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(7.))
            .child(sans(div().min_w_0().truncate(), &t, text_style::BODY, 700).child(piece.title.clone()))
            .children(self.owner_label(piece))
            .children(self.work_branch(piece));
        let card = div().id(SharedString::from(format!("progress:{}", piece.worktree))).hover(|s| s.bg(t.col(d.hover))).map(|c| {
            if is_row {
                c.h(px(PROGRESS_ROW)).px(px(10.)).flex().items_center().gap(px(12.)).child(name).children(words)
            } else {
                c.size_full()
                    .min_w_0()
                    .py(px(13.))
                    .px(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .rounded(px(d.radii.card))
                    .bg(t.col(d.background))
                    .shadow(card_shadow(&t))
                    .child(name)
                    .children(words)
            }
        });
        self.opens(card, piece, cx)
    }

    // MARK: Quiet repositories

    fn quiet_section(&self, board: &Board, columns: usize, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let dismissed = board.quiet.iter().filter(|q| q.is_dismissed).count();
        let clean = board.quiet.len() - dismissed;
        let count = formatting::count;
        let summary = match (clean, dismissed) {
            (0, 1) => "1 repository is dismissed".to_string(),
            (0, n) => format!("{} repositories are dismissed", count(n)),
            (n, dismissed) => {
                let more = if dismissed > 0 { format!(", {} dismissed", count(dismissed)) } else { String::new() };
                format!("{} clean and in sync{more}", if n == 1 { "1 repository is".into() } else { format!("{} repositories are", count(n)) })
            }
        };
        let is_open = self.work.quiet_is_open();
        let header = div()
            .id("quiet")
            .min_h(px(QUIET_HEADER))
            .px(px(LABEL_INSET))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(d.radii.row))
            .cursor_pointer()
            .hover(|s| s.bg(t.col(d.hover)))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_quiet(cx)))
            .child(icon(if is_open { Icon::ChevronDown } else { Icon::ChevronRight }, 11., t.col(d.text3)))
            .child(sans(div().flex_shrink_0(), &t, text_style::BODY, 700).child("Quiet"))
            .child(sans(div().flex_shrink_0(), &t, text_style::BODY, 400).text_color(t.col(d.text2)).child(summary));
        // The owner groups the rows, and tells two of a name apart.
        let owned: Vec<(String, &work::QuietRepository, std::path::PathBuf)> =
            board.quiet.iter().filter_map(|q| self.listed(&q.repository).map(|p| (self.owner_of(&p), q, p))).collect();
        let shares_title = |q: &work::QuietRepository| board.quiet.iter().filter(|o| o.title.eq_ignore_ascii_case(&q.title)).count() > 1;
        if !is_open {
            let names: Vec<String> = owned.iter().map(|(owner, q, _)| if shares_title(q) { format!("{} ({owner})", q.title) } else { q.title.clone() }).collect();
            return div().child(header.child(sans(div().min_w_0().truncate(), &t, 12., 400).text_color(t.col(d.text3)).child(names.join(", "))));
        }
        let mut groups: Vec<(String, Vec<Stateful<Div>>)> = Vec::new();
        for (owner, quiet, path) in &owned {
            let in_group = owned.iter().filter(|(o, q, _)| o.eq_ignore_ascii_case(owner) && q.title.eq_ignore_ascii_case(&quiet.title)).count();
            let folder = (in_group > 1).then(|| short_path(path.parent().unwrap_or(path)));
            let row = self.quiet_row(quiet, folder, cx);
            match groups.iter_mut().find(|(o, _)| o.eq_ignore_ascii_case(owner)) {
                Some((_, rows)) => rows.push(row),
                None => groups.push((owner.clone(), vec![row])),
            }
        }
        groups.sort_by_key(|(owner, _)| owner.to_lowercase());
        // Each group goes in the shortest column.
        let mut heights = vec![0.; columns];
        let mut stacks: Vec<Div> = (0..columns).map(|_| div().flex_1().min_w_0().flex().flex_col().gap(px(CARD_SPACING))).collect();
        for (owner, rows) in groups {
            let shortest = (0..columns).min_by(|a, b| f32::total_cmp(&heights[*a], &heights[*b])).unwrap_or(0);
            heights[shortest] += QUIET_HEADER + rows.len() as f32 * QUIET_ROW + CARD_SPACING;
            let title = div()
                .h(px(QUIET_HEADER))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(sans(div().min_w_0().truncate(), &t, 12., 700).text_color(t.col(d.text2)).child(owner))
                .child(self.count_label(count(rows.len()), None));
            let group = div()
                .p(px(8.))
                .when(!d.is_frost(), |g| g.rounded(px(d.radii.card)).bg(t.col(d.background)).shadow(card_shadow(&t)))
                .child(title)
                .children(rows);
            let stack = std::mem::replace(&mut stacks[shortest], div());
            stacks[shortest] = stack.child(group);
        }
        div().child(header).child(div().pt(px(8.)).flex().items_start().gap(px(CARD_SPACING)).children(stacks))
    }

    fn quiet_row(&self, quiet: &work::QuietRepository, folder: Option<String>, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let d = &t.definition;
        let faint = |text: String| sans(div().min_w_0().truncate(), &t, 12., 400).text_color(t.col(d.text3)).child(text);
        let branch = quiet.head.as_ref().filter(|head| !matches!(head, Head::Branch(name) | Head::Unborn(name) if self.work.is_default_branch(&quiet.repository, name)));
        let end = if quiet.is_dismissed { Some("Dismissed".to_string()) } else { quiet.last_changed.map(relative_time) };
        let (opened, asked, is_dismissed) = (quiet.repository.clone(), quiet.repository.clone(), quiet.is_dismissed);
        div()
            .id(SharedString::from(format!("quiet:{}", quiet.repository)))
            .h(px(QUIET_ROW))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(d.radii.row))
            .cursor_pointer()
            .hover(|s| s.bg(t.col(d.hover)))
            .on_click(cx.listener(move |this, _, _, cx| this.open_work(&opened, &opened, Route::Open, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let is_pinned = this.work.pinned().contains(&asked);
                    let mut entries = Vec::new();
                    if is_dismissed {
                        entries.push(MenuEntry::item("Show in Needs You", MenuAction::UndismissWork(asked.clone())));
                    }
                    entries.push(MenuEntry::item(if is_pinned { "Unpin Repository" } else { "Pin Repository" }, MenuAction::TogglePin(asked.clone())));
                    if let Some(path) = this.listed(&asked) {
                        entries.push(MenuEntry::Separator);
                        entries.extend(this.repository_menu(&path));
                    }
                    this.open_menu(event.position, entries, cx);
                }),
            )
            .child(sans(div().min_w_0().truncate(), &t, text_style::BODY, 500).child(quiet.title.clone()))
            .children(folder.map(faint))
            .children(branch.map(|head| mono(div().min_w_0().truncate(), &t, 11., 400).text_color(t.col(d.text2)).child(head_name(head))))
            .child(div().flex_1())
            .children(end.map(|text| faint(text).flex_shrink_0()))
    }

    // MARK: The toolbar

    /// The round button that shows Home.
    pub(crate) fn home_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let t = &self.theme;
        let d = &t.definition;
        (self.store.preferences.shows_home && !self.is_on_home() && !self.store.repositories.is_empty()).then(|| {
            div()
                .id("show-home")
                .flex_shrink_0()
                .mr(px(8.))
                .size(px(metrics::control::TOOLBAR))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .bg(t.col(d.quiet_control))
                .when(!d.is_frost(), |b| b.shadow(card_shadow(t)))
                .tooltip(tooltip(t, "Home (Ctrl+Alt+H)"))
                .on_click(cx.listener(|this, _, _, cx| this.show_home(cx)))
                .child(icon(Icon::House, 15., t.col(d.text2)))
        })
    }

    /// Home's field at the toolbar's end, which finds a repository.
    pub(crate) fn jump_field(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = &self.theme;
        let d = &t.definition;
        div()
            .id("jump")
            .flex_shrink_0()
            .w(px(JUMP_FIELD))
            .h(px(metrics::control::TOOLBAR))
            .mr(px(14.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded_full()
            .cursor_pointer()
            .bg(t.col(d.quiet_control))
            .when(!d.is_frost(), |b| b.shadow(card_shadow(t)))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_repository_popover(window, cx)))
            .child(icon(Icon::Search, 14., t.col(d.text3)))
            .child(sans(div().flex_1().min_w_0().truncate(), t, text_style::BODY, 400).text_color(t.col(d.text3)).child("Jump to a repository"))
            .child(sans(div().px(px(6.)).py(px(2.)).rounded(px(5.)).bg(t.col(d.field)), t, 11., 500).text_color(t.col(d.text3)).child("Ctrl+T"))
    }

    // MARK: The shelf

    /// The work in every repository, as tabs over the open one.
    pub(crate) fn shelf(&self, cx: &mut Context<Self>) -> Option<Div> {
        let preferences = &self.store.preferences;
        if !preferences.shows_status_icons {
            return None;
        }
        let t = self.theme;
        let d = &t.definition;
        let is_frost = d.is_frost();
        let by_need = preferences.work.arrangement == Arrangement::NeedsYou;
        let (tabs, quiet) = work::shelf(&self.pieces(), self.work.pinned(), preferences.work.arrangement);
        if !tabs.iter().any(|p| !p.is_open) {
            return None;
        }
        let height = if is_frost { 40. } else { 46. };
        let open = tabs.iter().position(|p| p.is_open);
        let mut row = div().id("shelf").flex_1().min_w_0().overflow_x_scroll().track_scroll(&self.shelf_scroll).flex().items_center().gap(px(if is_frost { 4. } else { 8. })).p(px(1.));
        let mut has_compact = false;
        for (ix, piece) in tabs.iter().enumerate() {
            let is_compact = by_need && !piece.is_open && matches!(piece.phase, Phase::ChangingNow(_) | Phase::WaitingOnChecks(_));
            let starts_compact = is_compact && !has_compact;
            has_compact |= is_compact;
            let beside_open = open.is_some_and(|open| ix == open || ix == open + 1);
            if ix > 0 && (starts_compact || (is_frost && !is_compact)) {
                let hidden = !starts_compact && beside_open;
                row = row.child(div().flex_shrink_0().w(px(1.)).h(px(22.)).when(!hidden, |l| l.bg(t.col(d.line))));
            }
            row = row.child(self.shelf_tab(piece, is_compact, height, cx));
        }
        let quiet = (quiet > 0).then(|| {
            sans(div(), &t, 12.5, 600)
                .id("shelf-quiet")
                .flex_shrink_0()
                .h(px(height))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(if is_frost { d.radii.row } else { 14. }))
                .text_color(t.col(d.text2))
                .cursor_pointer()
                .hover(|s| s.bg(t.col(d.hover)))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_repository_popover(window, cx)))
                .child(format!("{} quiet", formatting::count(quiet)))
        });
        Some(
            div()
                .flex_shrink_0()
                .pl(px(AFTER_SIDEBAR))
                .pr(px(WINDOW_EDGE))
                .pb(px(if is_frost { 8. } else { 10. }))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(row)
                .children(quiet),
        )
    }

    fn shelf_tab(&self, piece: &Piece, is_compact: bool, height: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let d = &t.definition;
        let is_frost = d.is_frost();
        let words = self.wording(piece);
        // What the counts can't say.
        let has_mark = matches!(piece.phase, Phase::ChangingNow(_) | Phase::WaitingOnChecks(_))
            || matches!(piece.headline, Some(Headline::OperationStopped(..) | Headline::ChecksFailing(_) | Headline::ChangesRequested(_) | Headline::Merged(_)));
        let mark = words.as_ref().filter(|_| has_mark).map(|w| icon(w.glyph, 11., t.col(w.color)).flex_shrink_0());
        let on = piece.state.as_ref().and_then(|s| s.head.as_ref()).map(|h| format!(" on {}", head_name(h))).unwrap_or_default();
        let says = words.as_ref().map(|w| match &w.detail {
            Some(detail) => format!(": {}, {detail}.", w.title.to_lowercase()),
            None => format!(": {}.", w.title.to_lowercase()),
        });
        let tip = format!("{}{on}{}", piece.title, says.unwrap_or_default());
        let radius = if is_frost { d.radii.row } else { 14. };
        let lifted = gpui::BoxShadow {
            color: t.col(d.raised_ring),
            offset: gpui::point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: false,
        };
        let tab = div()
            .id(SharedString::from(format!("tab:{}", piece.worktree)))
            .flex_shrink_0()
            .h(px(height))
            .rounded(px(radius))
            .when(self.menu.is_none(), |tab| tab.tooltip(tooltip(&t, tip)))
            .map(|tab| match (piece.is_open, is_frost) {
                (true, true) => tab.bg(t.col(d.segment_selection)),
                (true, false) => tab.bg(t.col(d.segment_selection)).shadow([vec![lifted], card_shadow(&t)].concat()),
                (false, true) => tab.hover(|s| s.bg(t.col(d.hover))),
                (false, false) => tab.bg(t.col(d.background).opacity(0.62)).hover(|s| s.bg(t.col(d.hover))),
            });
        if is_compact {
            return self.opens(tab.w(px(40.)).flex().items_center().justify_center().children(mark), piece, cx);
        }
        let (min, max) = if is_frost { (150., 240.) } else { (154., 250.) };
        let title = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(if is_frost { sans(div(), &t, 12., 600) } else { sans(div(), &t, 12.5, 700) }.min_w_0().truncate().child(piece.title.clone()))
            .children(mark)
            .child(div().flex_1())
            .children(self.pending_counts(piece))
            .children(self.unseen_dot(piece, 7.));
        let branch = piece.state.as_ref().and_then(|s| s.head.as_ref()).map(head_name).unwrap_or_default();
        let branch = if is_frost { mono(div(), &t, 11., 400) } else { sans(div(), &t, 11.5, 500) }.min_w_0().truncate().text_color(t.col(d.text2)).child(branch);
        self.opens(tab.min_w(px(min)).max_w(px(max)).px(px(if is_frost { 10. } else { 12. })).flex().flex_col().justify_center().child(title).child(branch), piece, cx)
    }
}

/// Cards in rows of `columns`, those of a row as tall as each other.
fn grid(cards: Vec<AnyElement>, columns: usize) -> Div {
    let mut list = div().flex().flex_col().gap(px(CARD_SPACING));
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        let mut row = div().flex().gap(px(CARD_SPACING));
        for _ in 0..columns {
            row = row.child(div().flex_1().min_w_0().children(cards.next()));
        }
        list = list.child(row);
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_move_between_cards_and_stop_at_the_edges() {
        // Five cards in rows of three.
        assert_eq!(moved(0, "right", 3, 5), Some(1));
        assert_eq!(moved(2, "right", 3, 5), None);
        assert_eq!(moved(4, "right", 3, 5), None);
        assert_eq!(moved(3, "left", 3, 5), None);
        assert_eq!(moved(1, "down", 3, 5), Some(4));
        assert_eq!(moved(2, "down", 3, 5), Some(4));
        assert_eq!(moved(4, "down", 3, 5), None);
        assert_eq!(moved(4, "up", 3, 5), Some(1));
        assert_eq!(moved(0, "up", 3, 5), None);
    }
}
