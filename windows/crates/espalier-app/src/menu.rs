// Right-click menus: a card of commands at the pointer, over a layer that
// closes it on a click elsewhere. Each command is a `MenuAction` the window
// runs.

use std::path::PathBuf;

use gpui::{div, prelude::*, px, Context, MouseButton, Pixels, Point, SharedString};

use crate::branch_place::MergeMethod;
use crate::icons::{icon, Icon};
use crate::repo::HistoryScope;
use crate::style::{card_shadow, sans, ThemeExt};
use crate::views::MainWindow;
use espalier_theme::text_style;

const MENU_WIDTH: f32 = 240.;
/// A menu whose choices say what they do.
/// The app menu's list of menus, and a menu with shortcuts.
const MENUS_WIDTH: f32 = 150.;
const COMMANDS_WIDTH: f32 = 385.;
const DESCRIBED_WIDTH: f32 = 320.;
/// A choice with its description on two lines.
const DESCRIBED_HEIGHT: f32 = 62.;
const COMPACT_ITEM_HEIGHT: f32 = 24.;
const ROOMY_ITEM_HEIGHT: f32 = 30.;
const MENU_INSET: f32 = 5.;

/// What a menu command does.
#[derive(Clone, Debug)]
pub enum MenuAction {
    /// Asks, then discards these changed files.
    DiscardFiles(Vec<String>),
    /// Asks, then discards every change.
    DiscardAll,
    /// Asks, then discards these lines of the shown diff of `path`.
    DiscardLines { path: String, lines: Vec<usize> },
    /// Puts text on the clipboard.
    Copy(String),
    /// Opens Explorer with the item selected.
    ShowInExplorer(PathBuf),
    /// Starts or stops amending the last commit.
    ToggleAmend,
    ToggleCommitOption(crate::changes::CommitOption),
    /// A choice in the AI provider's sheet.
    Provider(crate::provider_sheet::ProviderChoice),
    ToggleFilter(crate::searching::FilterOption),
    ClearFilters,
    /// Asks, then undoes the last commit.
    UndoCommit(String),
    /// Checks out a branch, by its full ref.
    CheckOutBranch(String),
    /// Shows a branch compared with the current one, ready to bring it in.
    CompareBranch(String, MergeMethod),
    SetMergeMethod(MergeMethod),
    /// Opens the sheet that renames a local branch.
    RenameBranch(String),
    /// Asks, then deletes a branch, by its full ref.
    DeleteBranch(String),
    SetHistoryScope(HistoryScope),
    RenameWorktree(PathBuf),
    /// Asks, then deletes a worktree.
    DeleteWorktree(PathBuf),
    /// Opens Add Worktree: for another repository in the list, or for a
    /// branch, by its full ref.
    NewWorktree { repository: Option<PathBuf>, branch: Option<String> },
    /// Shows a repository's worktrees in the popover.
    ShowWorktrees(PathBuf),
    RepositorySettings(PathBuf),
    /// Opens the sheet that names a repository in the app.
    RepositoryAlias(PathBuf),
    RemoveAlias(PathBuf),
    ChooseTool(crate::custom_tools::ToolChoice),
    ChooseInRepositorySheet(crate::repository_settings::RepositoryChoice),
    /// Adds rules to the root .gitignore.
    Ignore(espalier_git::Ignore),
    /// Asks, then takes a repository off the list.
    RemoveRepository(PathBuf),
    DismissWork(Box<espalier_core::work::Piece>),
    UndismissWork(String),
    TogglePin(String),
    OpenUrl(String),
    CheckOutPullRequest(u64),
    WorktreeForPullRequest(u64),
    RefreshPullRequests,
    RerunChecks { number: u64, failed_only: bool },
    Fetch,
    ForcePush,
    /// Takes one side for a whole conflicted file.
    UseSide { path: String, side: espalier_git::Side },
    /// How the AI sheet settles a file: with a side, or as the model did.
    ChooseResolution { path: String, side: Option<espalier_git::Side> },
    /// Opens a file in the external editor.
    OpenInEditor(PathBuf),
    /// Opens a terminal in a folder.
    OpenInShell(PathBuf),
    /// Marks a conflicted file resolved as it is.
    MarkResolved(String),
    /// Takes back the side chosen for a file.
    UndoSide(String),
    ResetToCommit(String),
    CheckoutCommit(String),
    RevertCommit(String),
    BranchFromCommit(String),
    TagCommit(String),
    DeleteTag(String),
    CherryPick(Vec<String>),
    /// Which pull request suggestion Changes makes.
    SuggestCreatingPullRequests(bool),
    /// Edits the text with the keys, or undoes the last operation.
    Edit(crate::text_field::Edit),
    /// Opens the sheet that squashes commits into one of them, or into the
    /// oldest.
    Squash { shas: Vec<String>, onto: Option<String> },
    /// Starts moving commits with the keyboard.
    Reorder(Vec<String>),
    /// Puts changed files in the commit, or leaves them out.
    Include { paths: Vec<String>, include: bool },
    /// Stashes every change for the current branch.
    StashAll,
    RestoreStash(String),
    ApplyStash(String),
    /// Asks, then drops a stash.
    DiscardStash(String),
    SetSplitDiff(bool),
    ToggleWrapLines,
    CopyDiff(crate::diff_view::DiffPlace),
    SelectDiff(crate::diff_view::DiffPlace),
    ExpandDiff(crate::diff_view::DiffPlace),
    CollapseDiff(crate::diff_view::DiffPlace),
    ToggleHideWhitespace(crate::diff_view::DiffPlace),
    /// Opens a file in its default app.
    OpenFile(PathBuf),
    /// Settles one conflict of the shown file.
    ResolveBlock { path: String, index: usize, choice: espalier_git::BlockChoice },
}

#[derive(Clone)]
pub enum MenuEntry {
    Item { label: String, action: MenuAction, enabled: bool },
    /// One of several choices, checked when it's the one in effect.
    Choice { label: String, description: Option<String>, checked: bool, action: MenuAction },
    /// A branch or tag, only to read.
    Capsule(crate::views::Capsule),
    /// One of the app menu's commands, checked while it's on.
    Command { label: String, shortcut: Option<String>, is_on: bool, enabled: bool, command: crate::commands::Command },
    /// Opens beside its row under the pointer.
    Submenu { label: String, entries: Vec<MenuEntry> },
    Separator,
}

impl MenuEntry {
    /// A choice, with a line under it saying what it does unless that's
    /// empty.
    pub fn choice(label: &str, description: &str, checked: bool, action: MenuAction) -> Self {
        let description = (!description.is_empty()).then(|| description.to_string());
        MenuEntry::Choice { label: label.into(), description, checked, action }
    }

    pub fn item(label: impl Into<String>, action: MenuAction) -> Self {
        MenuEntry::Item { label: label.into(), action, enabled: true }
    }

    pub fn disabled(label: impl Into<String>, action: MenuAction) -> Self {
        MenuEntry::Item { label: label.into(), action, enabled: false }
    }
}

pub struct ContextMenu {
    pub position: Point<Pixels>,
    pub entries: Vec<MenuEntry>,
    /// The row whose submenu is open.
    pub submenu: Option<usize>,
    /// The submenu's row whose own submenu is open.
    pub nested: Option<usize>,
}

/// The submenu card, whose own submenus open beside it.
const SUBMENU: &str = "submenu";

impl ContextMenu {
    /// Opens the submenu of a row of the card `id`.
    fn open_row(&mut self, id: &str, ix: usize) {
        if id == SUBMENU {
            self.nested = Some(ix);
        } else if self.submenu.replace(ix) != Some(ix) {
            self.nested = None;
        }
    }
}

impl MainWindow {
    pub(crate) fn open_menu(&mut self, position: Point<Pixels>, entries: Vec<MenuEntry>, cx: &mut Context<Self>) {
        self.menu = Some(ContextMenu { position, entries, submenu: None, nested: None });
        cx.notify();
    }

    /// A menu row's height: roomy, or Frost's compact.
    fn item_height(&self) -> f32 {
        if self.theme.definition.is_frost() { COMPACT_ITEM_HEIGHT } else { ROOMY_ITEM_HEIGHT }
    }

    /// A menu's card, with its width and height.
    fn menu_card(&self, id: &'static str, entries: &[MenuEntry], open: Option<usize>, cx: &mut Context<Self>) -> (gpui::Stateful<gpui::Div>, f32, f32) {
        let t = self.theme;
        let d = &t.definition;
        let is_described = entries.iter().any(|e| matches!(e, MenuEntry::Choice { description: Some(_), .. }));
        let width = match entries.first() {
            Some(MenuEntry::Submenu { .. }) => MENUS_WIDTH,
            Some(MenuEntry::Command { .. }) if entries.iter().all(|e| matches!(e, MenuEntry::Command { shortcut: None, .. })) => MENU_WIDTH,
            Some(MenuEntry::Command { .. }) => COMMANDS_WIDTH,
            _ if is_described => DESCRIBED_WIDTH,
            // About a letter's width each, for the longer items.
            _ => {
                let longest = entries.iter().map(|e| match e {
                    MenuEntry::Item { label, .. } | MenuEntry::Submenu { label, .. } => label.chars().count(),
                    _ => 0,
                });
                (longest.max().unwrap_or(0) as f32 * 7. + 32.).clamp(MENU_WIDTH, COMMANDS_WIDTH)
            }
        };
        let mut list = div()
            .id(id)
            .absolute()
            .w(px(width))
            .p(px(MENU_INSET))
            .flex()
            .flex_col()
            .rounded(px(d.radii.small + 3.))
            .bg(t.col(d.background))
            .border_1()
            .border_color(t.col(d.line))
            .shadow(card_shadow(&t))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let mut height = MENU_INSET * 2.;
        for (ix, entry) in entries.iter().enumerate() {
            match entry {
                MenuEntry::Submenu { label, .. } => {
                    height += self.item_height();
                    list = list.child(
                        sans(div(), &t, text_style::BODY, 400)
                            .id(SharedString::from(format!("{id}-{ix}")))
                            .h(px(self.item_height()))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .rounded(px(d.radii.small))
                            .cursor_pointer()
                            .when(open == Some(ix), |r| r.bg(t.col(d.selection)))
                            .on_hover(cx.listener(move |this, is_over: &bool, _, cx| {
                                if let (true, Some(menu)) = (*is_over, &mut this.menu) {
                                    menu.open_row(id, ix);
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(menu) = &mut this.menu {
                                    menu.open_row(id, ix);
                                    cx.notify();
                                }
                            }))
                            .children((id == SUBMENU).then(|| div().w(px(20.)).flex_shrink_0()))
                            .child(div().flex_1().child(label.clone()))
                            .child(icon(Icon::ChevronRight, 11., t.col(d.text3))),
                    );
                }
                MenuEntry::Command { label, shortcut, is_on, enabled, command } => {
                    height += self.item_height();
                    let command = *command;
                    list = list.child(
                        sans(div(), &t, text_style::BODY, 400)
                            .id(SharedString::from(format!("{id}-{ix}")))
                            .h(px(self.item_height()))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(d.radii.small))
                            .text_color(t.col(if *enabled { d.text } else { d.text3 }))
                            .on_hover(cx.listener(move |this, is_over: &bool, _, cx| {
                                if let Some(menu) = this.menu.as_mut().filter(|m| *is_over && id == SUBMENU && m.nested.is_some()) {
                                    menu.nested = None;
                                    cx.notify();
                                }
                            }))
                            .when(*enabled, |r| {
                                r.cursor_pointer().hover(|s| s.bg(t.col(d.selection))).on_click(cx.listener(move |this, _, window, cx| {
                                    this.menu = None;
                                    this.run_command(command, window, cx);
                                    cx.notify();
                                }))
                            })
                            .child(div().w(px(12.)).flex_shrink_0().children(is_on.then(|| icon(Icon::Check, 12., t.col(d.palette.accent)))))
                            .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                            .children(shortcut.clone().map(|keys| sans(div(), &t, 12., 400).text_color(t.col(d.text3)).child(keys))),
                    );
                }
                MenuEntry::Separator => {
                    height += 9.;
                    list = list.child(div().my(px(4.)).mx(px(6.)).h(px(1.)).bg(t.col(d.line)));
                }
                MenuEntry::Capsule(capsule) => {
                    height += self.item_height();
                    list = list.child(div().h(px(self.item_height())).px(px(8.)).flex().items_center().child(self.capsule(capsule)));
                }
                MenuEntry::Choice { label, description, checked, action } => {
                    let row_height = if description.is_some() { DESCRIBED_HEIGHT } else { self.item_height() };
                    height += row_height;
                    let action = action.clone();
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("{id}-{ix}")))
                            .h(px(row_height))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(d.radii.small))
                            .cursor_pointer()
                            .hover(|s| s.bg(t.col(d.selection)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.menu = None;
                                this.run_menu_action(action.clone(), window, cx);
                                cx.notify();
                            }))
                            .child(div().w(px(12.)).flex_shrink_0().children(checked.then(|| icon(Icon::Check, 12., t.col(d.palette.accent)))))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text)).child(label.clone()))
                                    .children(description.clone().map(|text| sans(div(), &t, 11., 400).text_color(t.col(d.text2)).child(text))),
                            ),
                    );
                }
                MenuEntry::Item { label, action, enabled } => {
                    height += self.item_height();
                    let action = action.clone();
                    let enabled = *enabled;
                    let mut row = div()
                        .id(SharedString::from(format!("{id}-{ix}")))
                        .h(px(self.item_height()))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .rounded(px(d.radii.small))
                        .child(
                            sans(div(), &t, text_style::BODY, 400)
                                .text_color(t.col(if enabled { d.text } else { d.text3 }))
                                .child(label.clone()),
                        );
                    if enabled {
                        row = row
                            .cursor_pointer()
                            .hover(|s| s.bg(t.col(d.selection)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.menu = None;
                                this.run_menu_action(action.clone(), window, cx);
                                cx.notify();
                            }));
                    }
                    list = list.child(row);
                }
            }
        }
        (list, width, height)
    }

    pub(crate) fn menu_layer(&self, window: &gpui::Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let menu = self.menu.as_ref()?;
        let (list, width, height) = self.menu_card("context-menu", &menu.entries, menu.submenu, cx);
        // Kept inside the window, flipping up or left near an edge.
        let viewport = window.viewport_size();
        let mut x = menu.position.x;
        let mut y = menu.position.y;
        if f32::from(x) + width > f32::from(viewport.width) - 8. {
            x -= px(width);
        }
        if f32::from(y) + height > f32::from(viewport.height) - 8. {
            y -= px(height);
        }
        let list = list.left(x).top(y);
        let mut nested = None;
        let submenu = menu.submenu.and_then(|ix| {
            let MenuEntry::Submenu { entries, .. } = menu.entries.get(ix)? else { return None };
            let (card, card_width, height) = self.menu_card(SUBMENU, entries, menu.nested, cx);
            let left = x + px(width - 3.);
            let top = (y + px(self.item_height() * ix as f32)).min(viewport.height - px(height + 8.)).max(px(8.));
            nested = menu.nested.and_then(|ix| {
                let MenuEntry::Submenu { entries: inner, .. } = entries.get(ix)? else { return None };
                let (card, width, height) = self.menu_card("nested-menu", inner, None, cx);
                let above: f32 = entries[..ix].iter().map(|e| if matches!(e, MenuEntry::Separator) { 9. } else { self.item_height() }).sum();
                let left = (left + px(card_width - 3.)).min(viewport.width - px(width + 8.)).max(px(8.));
                Some(card.left(left).top((top + px(above)).min(viewport.height - px(height + 8.)).max(px(8.))))
            });
            Some(card.left(left).top(top))
        });
        Some(
            div()
                .id("menu-layer")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        cx.notify();
                    }),
                )
                .child(list)
                .children(submenu)
                .children(nested)
                .into_any_element(),
        )
    }

    pub(crate) fn run_menu_action(&mut self, action: MenuAction, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if matches!(self.popover, Some(crate::home::Popover::Branches(_))) {
            self.popover = None;
        }
        match action {
            MenuAction::SuggestCreatingPullRequests(creates) => {
                self.store.preferences.suggests_creating_pull_requests = creates;
                self.store.save();
            }
            MenuAction::Edit(edit) => edit.dispatch(window, cx),
            MenuAction::Copy(text) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
            MenuAction::ShowInExplorer(path) => {
                let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{}", path.display())).spawn();
            }
            MenuAction::DiscardFiles(paths) => self.request_discard_files(paths, cx),
            MenuAction::DiscardAll => self.request_discard_all(cx),
            MenuAction::RepositorySettings(path) => self.open_repository_settings(path, cx),
            MenuAction::RepositoryAlias(path) => self.open_alias_sheet(path, cx),
            MenuAction::RemoveAlias(path) => self.store.set_alias(&path, None),
            MenuAction::ChooseTool(choice) => self.choose_tool(choice, cx),
            MenuAction::ChooseInRepositorySheet(choice) => self.choose_in_repository_sheet(choice, cx),
            MenuAction::Ignore(what) => self.ignore_changes(what, cx),
            MenuAction::ToggleFilter(option) => self.toggle_filter(option, cx),
            MenuAction::ClearFilters => self.clear_filters(cx),
            MenuAction::DiscardLines { path, lines } => self.request_discard_lines(path, lines, cx),
            MenuAction::Provider(choice) => self.choose_in_provider(choice, cx),
            MenuAction::ToggleCommitOption(option) => self.toggle_commit_option(option, cx),
            MenuAction::ToggleAmend => self.toggle_amend(cx),
            MenuAction::UndoCommit(sha) => self.request_undo(sha, cx),
            MenuAction::CheckOutBranch(reference) => self.request_switch(&reference, cx),
            MenuAction::CompareBranch(reference, method) => self.compare_branch(reference, method, cx),
            MenuAction::SetMergeMethod(method) => self.set_merge_method(method),
            MenuAction::RenameBranch(name) => self.open_rename_branch(name, window, cx),
            MenuAction::DeleteBranch(reference) => self.request_delete_branch(reference, cx),
            MenuAction::RenameWorktree(path) => self.open_rename_worktree(path, window, cx),
            MenuAction::DeleteWorktree(path) => self.request_remove_worktree(path, None, cx),
            MenuAction::NewWorktree { repository, branch } => {
                let is_here = repository.is_none_or(|r| crate::store::same_path(&r, &self.path) || self.open_repository(&r, cx));
                if is_here {
                    self.open_add_worktree(branch.as_deref(), window, cx);
                }
            }
            MenuAction::ShowWorktrees(path) => self.show_worktrees(path, window, cx),
            MenuAction::DismissWork(piece) => self.dismiss_work(&piece, cx),
            MenuAction::UndismissWork(repository) => self.undismiss_work(&repository, cx),
            MenuAction::TogglePin(repository) => self.toggle_pin(&repository, cx),
            MenuAction::RemoveRepository(path) => self.request_remove_repository(path, cx),
            MenuAction::OpenUrl(url) => cx.open_url(&url),
            MenuAction::CheckOutPullRequest(number) => self.check_out_pull_request(number, false, cx),
            MenuAction::WorktreeForPullRequest(number) => self.check_out_pull_request(number, true, cx),
            MenuAction::RefreshPullRequests => self.refresh_pull_requests(cx),
            MenuAction::RerunChecks { number, failed_only } => self.request_rerun(number, failed_only, None, cx),
            MenuAction::Fetch => self.fetch_now(cx),
            MenuAction::ForcePush => self.request_force_push(cx),
            MenuAction::SetHistoryScope(scope) => self.set_history_scope(scope, cx),
            MenuAction::UseSide { path, side } => self.use_side(path, side, cx),
            MenuAction::ChooseResolution { path, side } => self.choose_resolution(path, side, cx),
            MenuAction::OpenInShell(path) => {
                let opened = self.shell().map(|shell| crate::integrations::open_in_shell(&shell, &path));
                self.report_opening(opened);
            }
            MenuAction::OpenInEditor(path) => {
                let opened = self.editor().map(|editor| crate::integrations::open_in_editor(&editor, &path));
                self.report_opening(opened);
            }
            MenuAction::MarkResolved(path) => self.mark_file_resolved(path, cx),
            MenuAction::UndoSide(path) => self.undo_side(path, cx),
            MenuAction::ResetToCommit(sha) => self.request_reset(sha, cx),
            MenuAction::CheckoutCommit(sha) => self.request_checkout_commit(sha, cx),
            MenuAction::RevertCommit(sha) => self.revert_now(sha, cx),
            MenuAction::BranchFromCommit(sha) => self.open_branch_from_commit(sha, window, cx),
            MenuAction::TagCommit(sha) => self.open_new_tag(sha, window, cx),
            MenuAction::DeleteTag(name) => self.request_delete_tag(name, cx),
            MenuAction::CherryPick(shas) => self.open_cherry_pick(shas, window, cx),
            MenuAction::Squash { shas, onto } => self.request_squash(shas, onto, window, cx),
            MenuAction::Reorder(shas) => self.begin_reorder(shas, cx),
            MenuAction::Include { paths, include } => self.include_files(&paths, include, cx),
            MenuAction::StashAll => self.stash_all(cx),
            MenuAction::RestoreStash(sha) => self.restore_stash(sha, cx),
            MenuAction::ApplyStash(sha) => self.apply_stash_now(sha, cx),
            MenuAction::DiscardStash(sha) => self.request_discard_stash(sha, cx),
            MenuAction::SetSplitDiff(split) => self.change_diff_preferences(|p| p.is_split = split, cx),
            MenuAction::CopyDiff(place) => self.copy_diff_text(place, cx),
            MenuAction::SelectDiff(place) => self.select_all_diff_text(place, cx),
            MenuAction::ExpandDiff(place) => self.change_expansion(place, espalier_git::Expandable::expand_whole, cx),
            MenuAction::CollapseDiff(place) => self.collapse_diff(place, cx),
            MenuAction::ToggleWrapLines => self.change_diff_preferences(|p| p.wraps_lines = !p.wraps_lines, cx),
            MenuAction::ToggleHideWhitespace(place) => self.change_diff_preferences(
                |p| match place {
                    crate::diff_view::DiffPlace::Changes | crate::diff_view::DiffPlace::AllWork => p.hides_whitespace_in_changes = !p.hides_whitespace_in_changes,
                    crate::diff_view::DiffPlace::PullRequest | crate::diff_view::DiffPlace::Preview => p.hides_whitespace_in_pull_requests = !p.hides_whitespace_in_pull_requests,
                    _ => p.hides_whitespace_in_history = !p.hides_whitespace_in_history,
                },
                cx,
            ),
            MenuAction::OpenFile(path) => {
                // Explorer opens a file in its default app; no shell reads the name.
                let _ = std::process::Command::new("explorer.exe").arg(&path).spawn();
            }
            MenuAction::ResolveBlock { path, index, choice } => self.resolve_block(path, index, choice, cx),
        }
    }
}
