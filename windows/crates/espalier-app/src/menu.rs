// Right-click menus: a card of commands at the pointer, over a layer that
// closes it on a click elsewhere. Each command is a `MenuAction` the window
// runs.

use std::path::PathBuf;

use gpui::{div, prelude::*, px, Context, MouseButton, Pixels, Point, SharedString};

use crate::style::{card_shadow, sans, ThemeExt};
use crate::views::MainWindow;
use espalier_theme::text_style;

const MENU_WIDTH: f32 = 240.;
const ITEM_HEIGHT: f32 = 26.;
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
    /// Asks, then undoes the last commit.
    UndoCommit(String),
    /// Merges a branch into the current one, or squashes it in.
    Merge { branch: String, squash: bool },
    /// Rebases the current branch onto another.
    Rebase { branch: String },
    SwitchBranch(String),
    /// Takes one side for a whole conflicted file.
    UseSide { path: String, side: espalier_git::Side },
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
    CherryPick(String),
    /// Stashes every change for the current branch.
    StashAll,
    RestoreStash(String),
    ApplyStash(String),
    /// Asks, then drops a stash.
    DiscardStash(String),
    /// Opens a file in its default app.
    OpenFile(PathBuf),
    /// Settles one conflict of the shown file.
    ResolveBlock { path: String, index: usize, choice: espalier_git::BlockChoice },
}

#[derive(Clone)]
pub enum MenuEntry {
    Item { label: String, action: MenuAction, enabled: bool },
    Separator,
}

impl MenuEntry {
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
}

impl MainWindow {
    pub(crate) fn open_menu(&mut self, position: Point<Pixels>, entries: Vec<MenuEntry>, cx: &mut Context<Self>) {
        self.menu = Some(ContextMenu { position, entries });
        cx.notify();
    }

    pub(crate) fn menu_layer(&self, window: &gpui::Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let menu = self.menu.as_ref()?;
        let t = self.theme;
        let d = &t.definition;
        let mut list = div()
            .id("context-menu")
            .absolute()
            .w(px(MENU_WIDTH))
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
        for (ix, entry) in menu.entries.iter().enumerate() {
            match entry {
                MenuEntry::Separator => {
                    height += 9.;
                    list = list.child(div().my(px(4.)).mx(px(6.)).h(px(1.)).bg(t.col(d.line)));
                }
                MenuEntry::Item { label, action, enabled } => {
                    height += ITEM_HEIGHT;
                    let action = action.clone();
                    let enabled = *enabled;
                    let mut row = div()
                        .id(SharedString::from(format!("menu-item-{ix}")))
                        .h(px(ITEM_HEIGHT))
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
        // Kept inside the window, flipping up or left near an edge.
        let viewport = window.viewport_size();
        let mut x = menu.position.x;
        let mut y = menu.position.y;
        if f32::from(x) + MENU_WIDTH > f32::from(viewport.width) - 8. {
            x -= px(MENU_WIDTH);
        }
        if f32::from(y) + height > f32::from(viewport.height) - 8. {
            y -= px(height);
        }
        let list = list.left(x).top(y);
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
                .into_any_element(),
        )
    }

    fn run_menu_action(&mut self, action: MenuAction, window: &mut gpui::Window, cx: &mut Context<Self>) {
        match action {
            MenuAction::Copy(text) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
            MenuAction::ShowInExplorer(path) => {
                let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{}", path.display())).spawn();
            }
            MenuAction::DiscardFiles(paths) => self.request_discard_files(paths, cx),
            MenuAction::DiscardAll => self.request_discard_all(cx),
            MenuAction::DiscardLines { path, lines } => self.request_discard_lines(path, lines, cx),
            MenuAction::ToggleAmend => self.toggle_amend(window, cx),
            MenuAction::UndoCommit(sha) => self.request_undo(sha, cx),
            MenuAction::Merge { branch, squash } => self.request_merge(branch, squash, cx),
            MenuAction::Rebase { branch } => self.request_rebase(branch, cx),
            MenuAction::SwitchBranch(name) => self.request_switch(name, cx),
            MenuAction::UseSide { path, side } => self.use_side(path, side, cx),
            MenuAction::MarkResolved(path) => self.mark_file_resolved(path, cx),
            MenuAction::UndoSide(path) => self.undo_side(path, cx),
            MenuAction::ResetToCommit(sha) => self.request_reset(sha, cx),
            MenuAction::CheckoutCommit(sha) => self.checkout_commit_now(sha, cx),
            MenuAction::RevertCommit(sha) => self.revert_now(sha, cx),
            MenuAction::BranchFromCommit(sha) => self.open_branch_from_commit(sha, window, cx),
            MenuAction::TagCommit(sha) => self.open_new_tag(sha, window, cx),
            MenuAction::DeleteTag(name) => self.request_delete_tag(name, cx),
            MenuAction::CherryPick(sha) => self.open_cherry_pick(sha, cx),
            MenuAction::StashAll => self.stash_all(cx),
            MenuAction::RestoreStash(sha) => self.restore_stash(sha, cx),
            MenuAction::ApplyStash(sha) => self.apply_stash_now(sha, cx),
            MenuAction::DiscardStash(sha) => self.request_discard_stash(sha, cx),
            MenuAction::OpenFile(path) => {
                // Explorer opens a file in its default app; no shell reads the name.
                let _ = std::process::Command::new("explorer.exe").arg(&path).spawn();
            }
            MenuAction::ResolveBlock { path, index, choice } => self.resolve_block(path, index, choice, cx),
        }
    }
}
