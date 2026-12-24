// A centered message (CenteredMessage): a symbol on a soft box of the
// message's tint, a title, a sentence, and its actions. A place's own
// message has two fainter tiles tilted behind its box. And the places that
// are one: a repository that's missing or not trusted
// (MissingRepositoryView), and Changes with nothing to commit
// (NoChangesSuggestions).

use std::path::{Path, PathBuf};

use espalier_git::{add_safe_directory, repository_type, ExecOptions, RepositoryType, SyncAction};
use espalier_theme::{metrics, text_style, Dynamic};
use gpui::{canvas, div, point, prelude::*, px, AnyElement, Context, Div, PathBuilder, PathPromptOptions, SharedString, Stateful};

use crate::branches::Notice;
use crate::commands::Command;
use crate::formatting::count;
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::protection::{Go, Run};
use crate::store::same_path;
use crate::style::{card_shadow, hsla, sans, ThemeExt};
use crate::views::MainWindow;

const BOX: f32 = 52.;
const TILE: f32 = 64.;
const RADIUS_RATIO: f32 = 0.31;
const SYMBOL_SCALE: f32 = 0.44;
const WIDTH: f32 = 620.;

/// How the tiles behind a message's box lie.
#[derive(Clone, Copy, PartialEq)]
pub enum Tiles {
    Fan,
    Hand,
    Diagonal,
    Rise,
    Drop,
}

/// A tile behind: its center from the box's and its side, in boxes, and its
/// angle.
type Ghost = (f32, f32, f32, f32);

impl Tiles {
    fn ghosts(self) -> [Ghost; 2] {
        match self {
            Tiles::Fan => [(-0.5, 0.06, 0.82, -14.), (0.5, 0.06, 0.82, 14.)],
            Tiles::Hand => [(-0.4, -0.22, 0.8, -18.), (0.4, -0.22, 0.8, 18.)],
            Tiles::Diagonal => [(-0.52, -0.2, 0.74, 12.), (0.52, 0.2, 0.74, 12.)],
            Tiles::Rise => [(-0.54, -0.14, 0.7, -16.), (0.5, -0.36, 0.54, 18.)],
            Tiles::Drop => [(-0.26, -0.4, 0.72, -12.), (0.3, -0.72, 0.5, 14.)],
        }
    }

    /// How far they reach above the box.
    fn reach(self) -> f32 {
        self.ghosts().iter().map(|(_, y, side, _)| -y + side * 0.6 - 0.5).fold(0., f32::max)
    }
}

pub struct Message {
    pub symbol: Icon,
    pub title: String,
    pub tint: Option<Dynamic>,
    pub tiles: Option<Tiles>,
    pub is_large: bool,
}

/// Why the repository can't be shown.
#[derive(Clone, Debug, PartialEq)]
pub enum Unavailable {
    Missing,
    /// Another user's: the path to trust.
    Unsafe(String),
}

/// One suggestion: what it says, and the command it runs.
struct Suggestion {
    glyph: Icon,
    row_glyph: Icon,
    title: String,
    description: Option<String>,
    button: String,
    tooltip: String,
    command: Command,
}

impl MainWindow {
    // MARK: The message

    /// The box with the message's symbol, and the tiles behind it.
    pub(crate) fn message_symbol(&self, symbol: Icon, tint: Option<Dynamic>, tiles: Option<Tiles>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let side = if tiles.is_some() { TILE } else { BOX };
        // Frost has the box alone.
        let tiles = tiles.filter(|_| !d.is_frost());
        let fill = |opacity: f32| tint.map_or(t.col(d.field), |c| hsla(t.c(c.at_alpha(opacity, opacity))));
        let behind = tiles.map(|tiles| {
            let color = fill(0.08);
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let center = bounds.center();
                    for (x, y, scale, angle) in tiles.ghosts() {
                        let half = side * scale / 2.;
                        let radius = side * scale * RADIUS_RATIO;
                        let (sin, cos) = angle.to_radians().sin_cos();
                        let at = |px_: f32, py: f32| point(center.x + px(side * x + px_ * cos - py * sin), center.y + px(side * y + px_ * sin + py * cos));
                        let mut path = PathBuilder::fill();
                        path.move_to(at(-half + radius, -half));
                        for (dx, dy) in [(1., 0.), (0., 1.), (-1., 0.), (0., -1.)] {
                            // Along a side, then around the corner after it.
                            let (cx, cy) = ((dx + dy) * half, (dy - dx) * half);
                            path.line_to(at(cx - dx * radius, cy - dy * radius));
                            path.curve_to(at(cx - dy * radius, cy + dx * radius), at(cx, cy));
                        }
                        path.close();
                        if let Ok(path) = path.build() {
                            window.paint_path(path, color);
                        }
                    }
                },
            )
            .absolute()
            .size_full()
        });
        let front = div()
            .absolute()
            .size_full()
            .rounded(px(side * RADIUS_RATIO))
            .when(!d.is_frost(), |s| s.bg(t.col(d.background)))
            .child(
                div()
                    .size_full()
                    .rounded(px(side * RADIUS_RATIO))
                    .bg(fill(0.16))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(symbol, side * SYMBOL_SCALE, t.col(tint.unwrap_or(d.text2)))),
            );
        div().relative().size(px(side)).flex_shrink_0().mt(px(tiles.map_or(0., |tiles| side * tiles.reach()))).children(behind).child(front)
    }

    pub(crate) fn centered_message(&self, message: Message, description: Option<Div>, actions: Option<AnyElement>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let (size, weight) = match (d.is_frost(), message.is_large) {
            (true, false) => (text_style::TITLE3, 600),
            (true, true) => (17., 600),
            (false, false) => (17., 700),
            (false, true) => (22., 700),
        };
        div()
            .flex_1()
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p(px(metrics::INSET_LARGE))
            .child(self.message_symbol(message.symbol, message.tint, message.tiles))
            .child(
                sans(div(), &t, size, weight)
                    .mt(px(if message.tiles.is_some() { 20. } else { 16. }))
                    .max_w(px(WIDTH))
                    .text_center()
                    .text_color(t.col(d.text))
                    .child(message.title),
            )
            .children(description.map(|text| text.mt(px(6.)).max_w(px(WIDTH)).text_center().text_color(t.col(d.text2))))
            .children(actions.map(|a| div().mt(px(20.)).child(a)))
    }

    /// A message with nothing but a sentence under its title.
    pub(crate) fn plain_message(&self, symbol: Icon, title: &str, text: Option<&str>, tint: Option<Dynamic>, actions: Option<AnyElement>) -> Div {
        let text = text.map(|text| sans(div(), &self.theme, 12., 400).child(text.to_string()));
        self.centered_message(Message { symbol, title: title.into(), tint, tiles: None, is_large: false }, text, actions)
    }

    // MARK: A repository that can't be shown

    /// Looks at why the repository's state couldn't be read.
    pub(crate) fn note_availability(&mut self) {
        self.repo.unavailable = match (&self.repo.snapshot, &self.runtime) {
            (Err(_), Some(runtime)) => match repository_type(runtime, &self.repo.path, &ExecOptions::default()) {
                Ok(RepositoryType::Unsafe(path)) => Some(Unavailable::Unsafe(path)),
                Ok(RepositoryType::Missing | RepositoryType::Bare) => Some(Unavailable::Missing),
                _ => None,
            },
            _ => None,
        };
    }

    pub(crate) fn unavailable_place(&self, error: &str, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let warning = Some(t.definition.modified);
        let name = self.store.display_name(&self.repo.path);
        let path = self.repo.path.clone();
        let remove = self.sheet_button("missing-remove", "Remove".into(), false, cx.listener(move |this, _, _, cx| this.request_remove_repository(path.clone(), cx)));
        let actions = div().flex().gap(px(metrics::INSET_SMALL)).child(remove);
        let message = |symbol, title| Message { symbol, title, tint: warning, tiles: Some(Tiles::Fan), is_large: true };
        match &self.repo.unavailable {
            None => self.plain_message(Icon::StatusWarning, "Couldn't Load Repository", Some(error), warning, None),
            Some(Unavailable::Missing) => {
                let description = self.rich_line(
                    "missing-description",
                    vec![Run::Plain(format!("It was last seen at {}. ", self.repo.path.display())), Run::Link("Check again.".into(), Go::CheckAgain)],
                    text_style::BODY,
                    cx,
                );
                let again = self.store.record(&self.repo.path).and_then(|r| r.remote.clone()).filter(|url| !url.is_empty());
                let actions = actions
                    .children(again.map(|url| self.sheet_button("clone-again", "Clone Again".into(), false, cx.listener(move |this, _, _, cx| this.clone_again(url.clone(), cx)))))
                    .child(self.sheet_button("locate", "Locate…".into(), true, cx.listener(|this, _, _, cx| this.locate_repository(cx))));
                self.centered_message(message(Icon::FileSearchFolder, format!("Can't find \u{201C}{name}\u{201D}")), Some(description), Some(actions.into_any_element()))
            }
            Some(Unavailable::Unsafe(path)) => {
                let text = |s: String| sans(div(), &t, text_style::BODY, 400).child(s);
                let description = div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(text(format!(
                        "The Git repository at {} appears to belong to another user on this PC. A repository you don't trust can run files in it automatically.",
                        path.replace('/', "\\")
                    )))
                    .child(text("If you trust its owner, add an exception for this folder to continue.".into()));
                let trusted = path.clone();
                let actions = actions.child(self.sheet_button("trust", "Trust Repository".into(), true, cx.listener(move |this, _, _, cx| this.trust_repository(&trusted, cx))));
                self.centered_message(message(Icon::Untrusted, format!("{name} is potentially unsafe")), Some(description), Some(actions.into_any_element()))
            }
        }
    }

    /// Reads the repository again, and shows it if it's back.
    pub(crate) fn check_repository_again(&mut self, cx: &mut Context<Self>) {
        let path = self.repo.path.clone();
        self.show_repository(path, cx);
    }

    fn trust_repository(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(runtime) = &self.runtime else { return };
        // git starts in a folder it doesn't look for a repository in.
        let cwd = std::env::temp_dir();
        match add_safe_directory(runtime, &cwd, path, &ExecOptions::default()) {
            Ok(()) => self.check_repository_again(cx),
            Err(error) => self.fail(&error, None),
        }
        cx.notify();
    }

    fn locate_repository(&mut self, cx: &mut Context<Self>) {
        let from = self.repo.path.clone();
        let paths = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Locate".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(chosen) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| this.relocate_repository(&from, &chosen, cx)).ok();
        })
        .detach();
    }

    /// Points a repository of the list at the folder it's in now.
    fn relocate_repository(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        let Some(runtime) = &self.runtime else { return };
        let to: PathBuf = match repository_type(runtime, to, &ExecOptions::default()) {
            Ok(RepositoryType::Regular(top)) => top,
            Ok(RepositoryType::Unsafe(_)) => to.to_path_buf(),
            Ok(RepositoryType::Bare) => return self.refuse("This folder is a bare repository, which Espalier doesn't support.".into(), cx),
            _ => return self.refuse(format!("{} isn't a Git repository.", to.display()), cx),
        };
        if !same_path(from, &to) && self.store.record(&to).is_some() {
            return self.refuse(format!("{} is already in the list.", to.display()), cx);
        }
        self.store.move_repository(from, &to);
        self.show_repository(to, cx);
    }

    fn refuse(&mut self, message: String, cx: &mut Context<Self>) {
        self.repo.notice = Some(Notice::error(message));
        cx.notify();
    }

    /// Clones the missing repository into the folder it was in.
    fn clone_again(&mut self, url: String, cx: &mut Context<Self>) {
        let account = self.store.record(&self.repo.path).and_then(|r| r.account.clone()).filter(|key| !key.is_empty());
        self.begin_clone(crate::cloning::CloneRequest { url, path: self.repo.path.clone(), default_branch: None, account, link: None, is_again: true }, cx);
    }

    // MARK: Nothing to commit

    /// What to do next: the stash, publishing, pulling, pushing, or a pull
    /// request, in that order.
    fn primary_suggestion(&self) -> Option<Suggestion> {
        let s = self.repo.snapshot.as_ref().ok()?;
        let branch = s.status.current_branch.clone().filter(|_| s.status.current_tip.is_some())?;
        let is_github = self.github.link.is_some();
        let place = if is_github { "GitHub" } else { "the remote" };
        let keys = |command| crate::commands::place_of(command).1.unwrap_or_default();
        let make = |glyph, row_glyph, title: String, description: String, button: String, tooltip: String, command| {
            Some(Suggestion { glyph, row_glyph, title, description: Some(description), button, tooltip, command })
        };
        if s.current_stashes().next().is_some() {
            return make(
                Icon::Stashes,
                Icon::Stashes,
                "View your stashed changes".into(),
                "You have changes stashed on this branch that you haven't committed yet.".into(),
                "View Stash".into(),
                discoverability(Command::StashedChanges),
                Command::StashedChanges,
            );
        }
        match self.sync_action()? {
            SyncAction::NoRemote => make(
                Icon::CloudUpload,
                Icon::CloudUpload,
                "Publish your repository to GitHub".into(),
                "This repository is only on this PC. Publish it to GitHub to share it and collaborate with others.".into(),
                "Publish Repository".into(),
                format!("Always available in the toolbar for local repositories, or {}", keys(Command::Push)),
                Command::PublishRepository,
            ),
            SyncAction::PublishBranch { .. } => {
                let extra = if is_github { ", open a pull request," } else { "" };
                make(
                    Icon::ArrowUp,
                    Icon::CircleArrowUp,
                    "Publish your branch".into(),
                    format!("The current branch ({branch}) hasn't been published to {place} yet. Publish it to share it{extra} and collaborate with others."),
                    "Publish Branch".into(),
                    format!("Always available in the toolbar, or {}", keys(Command::Push)),
                    Command::Push,
                )
            }
            SyncAction::Pull { remote, behind, .. } => {
                let (commits, a_commit, verb) = if behind == 1 { ("commit", "a commit", "doesn't") } else { ("commits", "commits", "don't") };
                make(
                    Icon::ArrowDown,
                    Icon::CloneRepository,
                    format!("Pull {} {commits} from the {remote} remote", count(behind as usize)),
                    format!("The current branch ({branch}) has {a_commit} on {place} that {verb} exist on this PC."),
                    self.pull_title(&remote),
                    format!("Always available in the toolbar when there are remote changes, or {}", keys(Command::Pull)),
                    Command::Pull,
                )
            }
            SyncAction::Push { remote, ahead } => {
                let tags = self.tags_to_push().len();
                let counted = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{} {one}s", count(n)) };
                let kinds = [(ahead as usize, "commits", "local commit"), (tags, "tags", "tag")].into_iter().filter(|(n, ..)| *n > 0);
                let (kinds, counts): (Vec<_>, Vec<_>) = kinds.map(|(n, kind, one)| (kind, counted(n, one))).unzip();
                make(
                    Icon::ArrowUp,
                    Icon::CircleArrowUp,
                    format!("Push {} to the {remote} remote", kinds.join(" and ")),
                    format!("You have {} waiting to be pushed to {place}.", counts.join(" and ")),
                    format!("Push {remote}"),
                    format!("Always available in the toolbar when there are local commits waiting to be pushed, or {}", keys(Command::Push)),
                    Command::Push,
                )
            }
            SyncAction::Fetch { .. } if is_github && self.current_pull_request().is_none() && !self.is_on_default_branch() => {
                let published = format!("The current branch ({branch}) is already published to GitHub.");
                let (command, next) = if self.store.preferences.suggests_creating_pull_requests {
                    (Command::CreatePullRequest, "Create a pull request to propose and discuss your changes.")
                } else {
                    (Command::PreviewPullRequest, "Preview the changes a pull request would propose.")
                };
                make(Icon::PullRequest, Icon::PullRequest, "Open a pull request".into(), format!("{published} {next}"), pull_request_title(command).into(), discoverability(command), command)
            }
            _ => None,
        }
    }

    fn other_suggestions(&self) -> Vec<Suggestion> {
        let make = |glyph, row_glyph, button: String, description: Option<&str>, command| Suggestion {
            glyph,
            row_glyph,
            title: String::new(),
            description: description.map(String::from),
            button,
            tooltip: discoverability(command),
            command,
        };
        let editor = self.editor().map(|_| make(Icon::Code, Icon::OpenExternally, self.command_title(Command::OpenInEditor), Some("Choose your editor in Settings."), Command::OpenInEditor));
        let explorer = make(Icon::Folder, Icon::Folder, "Show in Explorer".into(), None, Command::ShowInExplorer);
        let github = self.github.link.is_some().then(|| make(Icon::Browser, Icon::Browser, "View on GitHub".into(), None, Command::ViewOnGitHub));
        editor.into_iter().chain([explorer]).chain(github).collect()
    }

    /// Changes' screen with no local changes, in place of the diff.
    pub(crate) fn no_changes_suggestions(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let d = &t.definition;
        let is_frost = d.is_frost();
        let (primary, others) = (self.primary_suggestion(), self.other_suggestions());
        let subtitle = primary.as_ref().and_then(|p| p.description.clone()).unwrap_or_else(|| {
            if is_frost {
                "There are no uncommitted changes in this repository. Here are some suggestions for what to do next.".into()
            } else {
                "Everything here is committed. Here's what you could do next.".into()
            }
        });
        let subtitle = sans(div(), &t, text_style::BODY, 400).text_center().text_color(t.col(d.text2)).child(subtitle);
        let column = div().w_full().flex().flex_col().items_center();
        let column = if is_frost {
            let circle = div().size(px(56.)).flex_shrink_0().rounded_full().bg(t.col(d.field)).flex().items_center().justify_center().child(icon(Icon::Check, 22.4, t.col(d.add)));
            let mut rows = div().w_full().flex().flex_col().rounded(px(d.radii.card)).overflow_hidden().bg(t.col(d.quiet)).shadow(card_shadow(&t));
            for (ix, suggestion) in primary.iter().chain(&others).enumerate() {
                rows = rows.children((ix > 0).then(|| div().h(px(1.)).flex_shrink_0().bg(t.col(d.line)))).child(self.suggestion_row(suggestion, primary.is_some() && ix == 0, cx));
            }
            column
                .max_w(px(440. + metrics::INSET_LARGE * 2.))
                .p(px(metrics::INSET_LARGE))
                .mt(px(80.))
                .child(circle)
                .child(sans(div(), &t, 17., 600).mt(px(16.)).child("No Local Changes"))
                .child(subtitle.mt(px(4.)))
                .child(rows.mt(px(24.)))
        } else {
            let mut cards = div().w_full().flex().flex_col().gap(px(10.));
            cards = cards.children(primary.as_ref().map(|p| self.primary_card(p, cx)));
            cards = cards.child(div().w_full().flex().gap(px(10.)).children(others.iter().map(|s| self.suggestion_card(s, cx))));
            if others.iter().any(|s| s.command == Command::OpenInEditor) {
                cards = cards.child(self.editor_note("editor-note", cx).pt(px(4.)).w_full().flex().justify_center());
            }
            column
                .max_w(px(460. + metrics::INSET_LARGE * 2.))
                .px(px(metrics::INSET_LARGE))
                .pb(px(metrics::INSET_LARGE))
                .pt(px(64.))
                .child(self.message_symbol(Icon::Check, Some(d.add), Some(Tiles::Rise)))
                .child(sans(div(), &t, 22., 700).mt(px(20.)).child("Nothing to Commit"))
                .child(subtitle.mt(px(8.)))
                .child(cards.mt(px(26.)))
        };
        div().id("suggestions").size_full().overflow_y_scroll().flex().flex_col().items_center().child(column)
    }

    /// "Choose your editor in Settings.", with Settings a link.
    fn editor_note(&self, id: &'static str, cx: &mut Context<Self>) -> Div {
        self.rich_line(id, vec![Run::Plain("Choose your editor in ".into()), Run::Link("Settings".into(), Go::Integrations), Run::Plain(".".into())], 12., cx)
            .text_color(self.theme.col(self.theme.definition.text3))
    }

    fn suggestion_keys(&self, command: Command) -> Option<Div> {
        crate::commands::place_of(command).1.map(|keys| self.key_cap(&keys))
    }

    fn primary_card(&self, s: &Suggestion, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let d = &t.definition;
        div()
            .id("primary-suggestion")
            .w_full()
            .p(px(14.))
            .flex()
            .items_center()
            .gap(px(metrics::INSET_MEDIUM))
            .rounded(px(d.radii.card))
            .bg(t.col(d.field))
            .tooltip(crate::tooltip::tooltip(&t, s.tooltip.clone()))
            .child(div().w(px(22.)).flex_shrink_0().child(icon(s.glyph, 17., t.col(d.text2))))
            .child(sans(div().flex_1().min_w_0(), &t, text_style::BODY, 600).child(s.title.clone()))
            .child(self.primary_button(s, cx))
            .children(self.suggestion_keys(s.command))
    }

    /// The suggestion's button; a pull request's has a menu to choose which
    /// of its two it is.
    fn primary_button(&self, s: &Suggestion, cx: &mut Context<Self>) -> Div {
        let command = s.command;
        let enabled = self.can_run(command);
        let run = cx.listener(move |this, _, window, cx| this.run_command(command, window, cx));
        let button = div().flex().flex_shrink_0().gap(px(4.)).when(!enabled, |b| b.opacity(0.5)).child(self.sheet_button("run-suggestion", s.button.clone(), true, run));
        if !matches!(command, Command::PreviewPullRequest | Command::CreatePullRequest) {
            return button;
        }
        let choose = cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
            let choices = [Command::PreviewPullRequest, Command::CreatePullRequest];
            let entries = choices.map(|c| MenuEntry::Choice {
                label: pull_request_title(c).into(),
                description: None,
                checked: c == command,
                action: MenuAction::SuggestCreatingPullRequests(c == Command::CreatePullRequest),
            });
            this.open_menu(event.position(), entries.into(), cx);
        });
        button.child(self.sheet_button("suggestion-options", "⌄".into(), true, choose))
    }

    fn suggestion_card(&self, s: &Suggestion, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let d = &t.definition;
        let command = s.command;
        let enabled = self.can_run(command);
        div()
            .id(SharedString::from(format!("suggest-{}", s.button)))
            .flex_1()
            .min_w_0()
            .p(px(14.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(metrics::INSET_SMALL))
            .rounded(px(d.radii.card))
            .bg(t.col(d.field))
            .tooltip(crate::tooltip::tooltip(&t, s.tooltip.clone()))
            .when(!enabled, |c| c.opacity(0.5))
            .when(enabled, |c| c.cursor_pointer().hover(|h| h.bg(t.col(d.hover))).on_click(cx.listener(move |this, _, window, cx| this.run_command(command, window, cx))))
            .child(icon(s.glyph, 17., t.col(d.text2)))
            .child(sans(div(), &t, text_style::BODY, 600).child(s.button.clone()))
            .child(div().flex_1())
            .children(self.suggestion_keys(command))
    }

    /// Frost's: a row of the one card they're all in.
    fn suggestion_row(&self, s: &Suggestion, is_primary: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let d = &t.definition;
        let command = s.command;
        let enabled = self.can_run(command);
        let glyph = icon(s.row_glyph, 15., t.col(if is_primary { d.palette.accent } else { d.text2 }));
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(sans(div(), &t, text_style::BODY, if is_primary { 600 } else { 400 }).child(if is_primary { s.title.clone() } else { s.button.clone() }))
            .children((command == Command::OpenInEditor).then(|| self.editor_note("editor-row-note", cx)));
        div()
            .id(SharedString::from(format!("suggest-row-{}", s.button)))
            .w_full()
            .min_h(px(48.))
            .px(px(14.))
            .py(px(metrics::INSET_SMALL))
            .flex()
            .items_center()
            .gap(px(metrics::INSET_MEDIUM))
            .tooltip(crate::tooltip::tooltip(&t, s.tooltip.clone()))
            .when(!is_primary && !enabled, |r| r.opacity(0.5))
            .when(!is_primary && enabled, |r| {
                r.cursor_pointer().hover(|h| h.bg(t.col(d.hover))).on_click(cx.listener(move |this, _, window, cx| this.run_command(command, window, cx)))
            })
            .child(div().w(px(18.)).flex_shrink_0().flex().justify_center().child(glyph))
            .child(text)
            .children(is_primary.then(|| self.primary_button(s, cx)))
            .children(self.suggestion_keys(command))
    }
}

fn pull_request_title(command: Command) -> &'static str {
    if command == Command::CreatePullRequest { "Create Pull Request" } else { "Preview Pull Request" }
}

/// Where else a command is: "View menu or Ctrl+H".
fn discoverability(command: Command) -> String {
    match crate::commands::place_of(command) {
        (menu, Some(keys)) => format!("{menu} menu or {keys}"),
        (menu, None) => format!("{menu} menu"),
    }
}
