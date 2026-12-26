// Menus of files in commits, stashes and pull requests, and any row's menu
// from the keyboard: Shift+F10 or the Menu key opens the selected row's
// (CommitFileList.swift, KeyboardContextMenu.swift).

use gpui::{actions, point, px, Context, KeyBinding, Pixels, Point, ScrollStrategy, UniformListScrollHandle, Window};

use crate::diff_view::DiffPlace;
use crate::menu::{MenuAction, MenuEntry};
use crate::views::{MainWindow, Place};

actions!(row_menus, [OpenContextMenu]);

pub fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([KeyBinding::new("shift-f10", OpenContextMenu, None), KeyBinding::new("menu", OpenContextMenu, None)]);
}

/// A list whose selected row the keyboard opens the menu of.
#[derive(Clone, Copy)]
enum List {
    Changes,
    Commits,
    CommitFiles,
}

impl MainWindow {
    /// A committed file's menu. `commit` is a page of the commit on GitHub.
    fn committed_file_menu(&self, path: &str, commit: Option<String>) -> Vec<MenuEntry> {
        let full = self.full_path(path);
        if !full.exists() {
            return vec![MenuEntry::disabled("File Does Not Exist on Disk", MenuAction::Copy(String::new()))];
        }
        let mut entries = self.opening_entries(full.clone());
        entries.extend([
            MenuEntry::Separator,
            MenuEntry::item("Copy File Path", MenuAction::Copy(full.display().to_string())),
            MenuEntry::item("Copy Relative File Path", MenuAction::Copy(path.replace('/', "\\"))),
            MenuEntry::Separator,
        ]);
        let account = self.github.link.as_ref().and_then(|l| l.account.as_ref());
        let is_enterprise = account.is_some_and(|a| !espalier_github::is_dot_com(&a.endpoint));
        let title = if is_enterprise { "View on GitHub Enterprise" } else { "View on GitHub" };
        entries.push(match commit {
            Some(url) => MenuEntry::item(title, MenuAction::OpenUrl(format!("{url}#{}", espalier_github::diff_fragment(path)))),
            None => MenuEntry::disabled(title, MenuAction::OpenUrl(String::new())),
        });
        entries
    }

    /// The menu of a file in `place`'s list.
    pub(crate) fn file_menu_in(&self, place: DiffPlace, path: &str) -> Vec<MenuEntry> {
        let commit = match place {
            DiffPlace::History => match self.commit_rows() {
                rows if rows.chosen.len() == 1 => self.repo.snapshot.as_ref().ok().and_then(|s| self.listed_commits(s).get(rows.lead)).and_then(|c| self.commit_url(&c.sha)),
                _ => None,
            },
            DiffPlace::PullRequest => self.shown_pull_head().and_then(|sha| self.github.link.as_ref().map(|l| format!("{}/commit/{sha}", l.target_web))),
            // The newest commit GitHub has.
            DiffPlace::Preview => self.repo.snapshot.as_ref().ok().and_then(|s| s.commits.iter().find_map(|c| self.commit_url(&c.sha))),
            _ => None,
        };
        self.committed_file_menu(path, commit)
    }

    /// Opens a committed file in the editor, when it's still on disk.
    pub(crate) fn open_committed_file(&mut self, path: &str) {
        let full = self.full_path(path);
        if let Some(editor) = self.editor().filter(|_| full.exists()) {
            self.report_opening(Some(crate::integrations::open_in_editor(&editor, &full)));
        }
    }

    /// The selected row, how many there are, and where they scroll.
    fn selected_row(&self, list: List) -> Option<(usize, usize, UniformListScrollHandle)> {
        let commits = self.repo.snapshot.as_ref().map_or(0, |s| self.listed_commits(s).len()) + self.first_commit_row();
        Some(match list {
            List::Changes => {
                let selected = self.repo.changes.selected.as_ref()?;
                let files = self.visible_files();
                (files.iter().position(|f| f.path == *selected)?, files.len(), self.changes_scroll.clone())
            }
            List::Commits if self.repo.is_working_copy_selected => (0, commits, self.history_scroll.clone()),
            List::Commits => (self.repo.selected_commit? + self.first_commit_row(), commits, self.history_scroll.clone()),
            List::CommitFiles => (self.repo.selected_file?, self.repo.changeset.as_ref()?.as_ref().ok()?.files.len(), self.files_scroll.clone()),
        })
    }

    pub(crate) fn open_keyboard_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.repo.sheet.is_some() || self.shows_prompt() || self.menu.is_some() || !self.shows_repository() {
            return;
        }
        if self.diff_focus.is_focused(window) {
            if let Some(place) = self.shown_diff.get() {
                self.open_diff_cursor_menu(place, cx);
            }
            return;
        }
        let list = if self.lists.files.is_focused(window) {
            List::CommitFiles
        } else if self.lists.changes.is_focused(window) {
            List::Changes
        } else if self.lists.commits.is_focused(window) {
            List::Commits
        } else {
            return;
        };
        let Some((row, rows, scroll)) = self.selected_row(list) else { return };
        scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
        // Once the row is scrolled to.
        let this = cx.entity();
        window.on_next_frame(move |_, cx| {
            this.update(cx, |this, cx| {
                if let Some(position) = this.middle_of_row(row, rows, &scroll) {
                    this.open_row_menu(list, position, cx);
                }
            });
        });
    }

    fn middle_of_row(&self, row: usize, rows: usize, scroll: &UniformListScrollHandle) -> Option<Point<Pixels>> {
        let state = scroll.0.borrow();
        let bounds = state.base_handle.bounds();
        let height = state.last_item_size?.contents.height / rows as f32;
        let y = bounds.top() + state.base_handle.offset().y + height * (row as f32 + 0.5);
        Some(point(bounds.center().x, y.max(bounds.top()).min(bounds.bottom() - px(1.))))
    }

    fn open_row_menu(&mut self, list: List, position: Point<Pixels>, cx: &mut Context<Self>) {
        match list {
            List::Changes => {
                if let Some(path) = self.repo.changes.selected.clone() {
                    self.open_change_menu(&path, position, cx);
                }
            }
            List::Commits if self.repo.is_working_copy_selected => {
                let entries = self.working_copy_menu();
                self.open_menu(position, entries, cx);
            }
            List::Commits => {
                if let Some(ix) = self.repo.selected_commit {
                    let entries = self.right_click_commit(ix);
                    self.open_menu(position, entries, cx);
                }
            }
            List::CommitFiles => {
                let file = self.repo.selected_file.zip(self.repo.changeset.as_ref().and_then(|c| c.as_ref().ok())).and_then(|(ix, c)| c.files.get(ix)).map(|f| f.path.clone());
                if let Some(path) = file.filter(|_| !matches!(self.repo.place, Place::Changes)) {
                    let entries = self.file_menu_in(DiffPlace::History, &path);
                    self.open_menu(position, entries, cx);
                }
            }
        }
    }
}
