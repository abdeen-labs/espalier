// Getting repositories into the app: Get Started (GetStartedView) while
// there are none, the location control's repository popover
// (RepositoryPopover), and Add's folder picker, with switching between
// repositories.

use crate::motion::Washed;
use std::path::{Path, PathBuf};

use espalier_git::{ExecOptions, RepositoryType};
use gpui::{div, prelude::*, px, Context, Div, ExternalPaths, PathPromptOptions, SharedString, Window};

use crate::branches::{Notice, Question, Sheet};
use crate::discarding::Confirmed;
use crate::icons::{icon, Icon};
use crate::store::same_path;
use crate::style::{card_shadow, sans, ThemeExt};
use crate::views::MainWindow;
use espalier_theme::text_style;

/// ActionList's metrics.
const ACTION_INSET: f32 = 8.;
const ACTION_ROW_SPACING: f32 = 2.;
const ACTION_ROW_HEIGHT: f32 = 48.;
const ACTION_ROW_PADDING: f32 = 10.;
const ACTION_SYMBOL: f32 = 18.;
const ACTION_SYMBOL_WIDTH: f32 = 24.;

/// The location control's popovers.
#[derive(Clone)]
pub enum Popover {
    Repositories(crate::repository_popover::RepositoryList),
    Branches(crate::branch_popover::BranchPick),
}

/// More folders than this are counted, not listed.
const MAX_FOLDERS_TO_LIST: usize = 3;

impl MainWindow {
    // MARK: Opening

    /// Opens the repository at or above `path`, adding it to the list.
    pub(crate) fn open_repository(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let Some(runtime) = self.runtime.clone() else { return false };
        let root = match espalier_git::repository_type(&runtime, path, &ExecOptions::default()) {
            Ok(RepositoryType::Regular(root)) => root,
            // The window says what's wrong with one of the list's, and
            // offers to trust another user's.
            Ok(RepositoryType::Unsafe(_)) => path.to_path_buf(),
            Ok(RepositoryType::Missing) if self.store.record(path).is_some() => {
                self.store.selected = Some(path.to_path_buf());
                self.store.save();
                self.show_repository(path.to_path_buf(), cx);
                return true;
            }
            Ok(RepositoryType::Bare) => {
                self.repo.notice = Some(Notice::error("This folder is a bare repository, which Espalier doesn't support.".into()));
                cx.notify();
                return false;
            }
            _ => {
                self.repo.notice = Some(Notice::error(format!("{} isn't a Git repository.", path.display())));
                cx.notify();
                return false;
            }
        };
        let mut options = ExecOptions::default();
        options.success_exit_codes = vec![0, 1];
        let remote = runtime
            .git(&["config", "--get", "remote.origin.url"], &root, "getRemoteURL", &options)
            .ok()
            .filter(|o| o.exit_code == 0)
            .map(|o| o.stdout_text().trim().to_string());
        self.note_opened();
        self.store.preferences.watched_folder_exclusions.retain(|p| !same_path(p, &root));
        self.store.add(&root, remote);
        self.read_soon(&root, false, cx);
        self.show_repository(root, cx);
        true
    }

    /// Shows the repository at `path` in the window: as it was left when an
    /// operation runs in it or a message is typed, else afresh.
    pub(crate) fn show_repository(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.palette = None;
        self.popover = None;
        self.hide_clone();
        self.work.is_home = false;
        self.note_opened();
        if same_path(&path, &self.repo.path) {
            self.repo.path = path;
            return self.reload_then(cx, |this, cx| this.loaded(cx));
        }
        let previous = self.repo.path.clone();
        self.reset_generation(cx);
        let was_parked = self.take_model(path, cx);
        self.store.note_recent(&previous, &self.repo.path);
        self.sidebar_filter.update(cx, |f, cx| f.set_text("", cx));
        self.reload_then(cx, move |this, cx| {
            if !was_parked {
                let is_changed = this.repo.snapshot.as_ref().is_ok_and(|s| !s.status.files.is_empty());
                this.repo.place = if is_changed { crate::views::Place::Changes } else { crate::views::Place::History };
            }
            this.loaded(cx);
        });
        cx.notify();
    }

    /// The repository has been read for the first time since it opened.
    fn loaded(&mut self, cx: &mut Context<Self>) {
        if !self.parked.is_elsewhere {
            self.start_upkeep(cx);
        }
        for waiting in std::mem::take(&mut self.repo.when_loaded) {
            waiting(self, cx);
        }
    }

    pub(crate) fn has_repository(&self) -> bool {
        !self.repo.path.as_os_str().is_empty()
    }

    /// Add: the folder picker, then each folder chosen.
    pub(crate) fn add_repository(&mut self, cx: &mut Context<Self>) {
        self.popover = None;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add Repository".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            this.update(cx, |this, cx| this.add_paths(&paths, cx)).ok();
        })
        .detach();
    }

    /// Adds dropped or chosen folders; the last that's a repository opens.
    pub(crate) fn add_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let mut refused = Vec::new();
        let mut added = Vec::new();
        for path in paths {
            let count = self.store.repositories.len();
            if !self.open_repository(path, cx) {
                refused.push(path.clone());
            } else if self.store.repositories.len() > count {
                added.push(self.repo.path.clone());
            }
        }
        self.offer_lfs(added, cx);
        if refused.is_empty() {
            return cx.notify();
        }
        // The questions say it.
        self.repo.notice = None;
        let report = |title: &str, message: String| Sheet::Report { title: title.into(), message };
        match &refused[..] {
            [path] => {
                let kind = self.runtime.as_ref().map(|rt| espalier_git::repository_type(rt, path, &ExecOptions::default()));
                if let Some(Ok(RepositoryType::Bare)) = kind {
                    self.repo.waiting_sheets.push(report("This folder is a bare repository.", format!("Espalier doesn't support bare repositories.\n\n{}", path.display())));
                } else {
                    let question = Question {
                        title: format!("{} isn't a Git repository.", path.display()),
                        message: "Would you like to create a repository here instead?".into(),
                        button: "Create a Repository…".into(),
                        action: Confirmed::CreateRepositoryIn(path.clone()),
                    };
                    self.ask(question, cx);
                }
            }
            _ => {
                let list: Vec<String> = refused.iter().take(MAX_FOLDERS_TO_LIST).map(|p| format!("- {}", p.display())).collect();
                let more = refused.len().saturating_sub(MAX_FOLDERS_TO_LIST);
                let more = if more > 0 { format!("\n\n(and {more} more)") } else { String::new() };
                self.repo.waiting_sheets.push(report("Couldn't add these folders.", format!("The following paths aren't Git repositories:\n\n{}{more}", list.join("\n"))));
            }
        }
        cx.notify();
    }

    /// Removes a repository from the list (its files stay as they are).
    pub(crate) fn remove_repository(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.forget_work(path);
        // A watched folder's stays off the list until it's added again.
        if self.watched_folder_of(path).is_some() {
            self.store.preferences.watched_folder_exclusions.push(path.to_path_buf());
        }
        self.store.remove(path);
        if same_path(path, &self.repo.path) {
            let is_home = self.work.is_home;
            match self.store.selected.clone() {
                Some(next) => {
                    self.show_repository(next, cx);
                    self.work.is_home = is_home;
                }
                None => {
                    self.take_model(PathBuf::new(), cx);
                    self.popover = None;
                }
            }
        }
        self.forget_model(path);
        cx.notify();
    }

    // MARK: The repository popover

    pub(crate) fn toggle_repository_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.popover.take(), Some(Popover::Repositories(_))) {
            let list = self.repository_list(window, cx);
            self.popover = Some(Popover::Repositories(list));
            self.highlight_open_repository(cx);
        }
        cx.notify();
    }

    pub(crate) fn switch_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.popover = None;
        if self.show_clone_into(&path) {
            return cx.notify();
        }
        self.hide_clone();
        if !same_path(&path, &self.repo.path) {
            self.open_repository(&path, cx);
        } else if self.is_on_home() {
            self.leave_home();
        }
        cx.notify();
    }

    /// The popover, under the location control, over a layer that closes
    /// it on a click elsewhere.
    pub(crate) fn popover_layer(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        match self.popover.as_ref()? {
            Popover::Repositories(list) => Some(self.repository_popover(list, cx)),
            Popover::Branches(pick) => self.branch_popover(pick, cx),
        }
    }

    // MARK: Get Started

    pub(crate) fn get_started(&self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let t = self.theme;
        let d = &t.definition;
        let row = |id: &'static str, glyph: Icon, title: &'static str, subtitle: Option<&'static str>, keys: Option<&'static str>| {
            let mut text = div().flex_1().flex().flex_col().gap(px(1.)).child(sans(div(), &t, text_style::BODY, 600).text_color(t.col(d.text)).child(title));
            if let Some(subtitle) = subtitle {
                text = text.child(sans(div(), &t, 12.0, 400).text_color(t.col(d.text2)).child(subtitle));
            }
            let mut row = div()
                .id(id)
                .min_h(px(ACTION_ROW_HEIGHT))
                .px(px(ACTION_ROW_PADDING))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(d.radii.row))
                .cursor_pointer()
                .button_wash(t.col(d.hover))
                .child(div().w(px(ACTION_SYMBOL_WIDTH)).flex().justify_center().child(icon(glyph, ACTION_SYMBOL, t.col(d.palette.accent))))
                .child(text);
            if let Some(keys) = keys {
                row = row.child(sans(div().px(px(6.)).py(px(2.)).rounded(px(5.)).bg(t.col(d.quiet_control)), &t, 11.0, 500).text_color(t.col(d.text3)).child(keys));
            }
            row.child(icon(Icon::ChevronRight, 11., t.col(d.text3)))
        };
        let actions = div()
            .p(px(ACTION_INSET))
            .flex()
            .flex_col()
            .gap(px(ACTION_ROW_SPACING))
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .child(
                row("gs-watch", Icon::WatchFolder, "Watch a Folder of Repositories…", Some("Adds every repository in it, and new ones as they appear"), None)
                    .on_click(cx.listener(|this, _, _, cx| this.choose_watched_folder(cx))),
            )
            .child(
                row("gs-clone", Icon::CloneRepository, "Clone a Repository from the Internet…", None, Some("Ctrl+Shift+O"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_clone_sheet(None, window, cx))),
            )
            .child(
                row("gs-create", Icon::CreateRepository, "Create a New Repository on Your PC…", None, Some("Ctrl+N"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_create_sheet(None, window, cx))),
            )
            .child(
                row("gs-add", Icon::Folder, "Add an Existing Repository from Your PC…", None, Some("Ctrl+O"))
                    .on_click(cx.listener(|this, _, _, cx| this.add_repository(cx))),
            );
        let heading = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .font_family(SharedString::from(d.fonts.text_family))
                    .text_size(px(34.0 * d.fonts.text_scale))
                    .font_weight(gpui::FontWeight(700.))
                    .text_color(t.col(d.text))
                    .child("Let's get started!"),
            )
            .child(sans(div(), &t, text_style::TITLE3, 400).text_color(t.col(d.text2)).child("Add a repository to Espalier to start collaborating"));
        let column = div()
            .w(px(460.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(heading)
            .child(actions)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon(Icon::DropFolder, 13., t.col(d.text3)))
                    .child(sans(div(), &t, 12.0, 400).text_color(t.col(d.text3)).child("You can also drag a repository folder here.")),
            );
        div()
            .id("get-started")
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                let paths: Vec<PathBuf> = paths.paths().to_vec();
                this.add_paths(&paths, cx);
            }))
            .child(div().p(px(40.)).min_w_0().flex().items_start().gap(px(40.)).child(column).children(self.start_repositories(cx)))
    }

    /// Picks a folder for the open sheet's path field.
    pub(crate) fn choose_sheet_folder(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(chosen) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                let field = match &this.repo.sheet {
                    Some(Sheet::CloneRepository(s)) => s.path_field().clone(),
                    Some(Sheet::CreateRepository(s)) => s.path_field().clone(),
                    Some(Sheet::AddWorktree(s)) => s.directory.clone(),
                    _ => return,
                };
                field.update(cx, |f, cx| f.set_text(&chosen.to_string_lossy(), cx));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// A repository's name: its folder's.
pub fn repository_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}
