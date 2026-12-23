// Getting repositories into the app: Get Started (GetStartedView) while
// there are none, the location control's repository popover
// (RepositoryPopover), Add's folder picker, and the Clone and Create
// sheets (CloneSheet, CreateRepositorySheet), with switching between
// repositories.

use std::path::{Path, PathBuf};

use espalier_git::{
    clone_folder_name, clone_repository, clone_url, create_repository, sanitized_repository_name, RepositoryType,
    validate_clone_path, CloneProgress, ExecOptions,
};
use gpui::{div, prelude::*, px, Context, Div, Entity, ExternalPaths, Focusable, PathPromptOptions, SharedString, Window};

use crate::branches::{Notice, Sheet};
use crate::icons::{icon, Icon};
use crate::store::{default_location, same_path};
use crate::style::{card_shadow, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::MainWindow;
use espalier_theme::text_style;

/// ActionList's metrics.
const ACTION_INSET: f32 = 8.;
const ACTION_ROW_SPACING: f32 = 2.;
const ACTION_ROW_HEIGHT: f32 = 48.;
const ACTION_ROW_PADDING: f32 = 10.;
const ACTION_SYMBOL: f32 = 18.;
const ACTION_SYMBOL_WIDTH: f32 = 24.;
/// The repository popover's width and its rows' inset.

/// The Clone sheet's state.
pub struct CloneSheet {
    pub url: Entity<TextField>,
    pub path: Entity<TextField>,
    /// The URL the path last followed.
    pub followed: String,
    pub error: Option<String>,
    pub progress: Option<CloneProgress>,
    /// The link that asked for the clone, gone on with after it.
    pub link: Option<crate::external::PendingLink>,
}

/// The Create sheet's state.
pub struct CreateSheet {
    pub name: Entity<TextField>,
    pub description: Entity<TextField>,
    pub path: Entity<TextField>,
    pub readme: bool,
    pub error: Option<String>,
}


/// The location control's popovers.
pub enum Popover {
    Repositories(crate::repository_popover::RepositoryList),
    Branches(crate::branch_popover::BranchPick),
}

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
                self.notice = Some(Notice::error("This folder is a bare repository, which Espalier doesn't support.".into()));
                cx.notify();
                return false;
            }
            _ => {
                self.notice = Some(Notice::error(format!("{} isn't a Git repository.", path.display())));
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

    /// Shows `path` in the window, starting it afresh.
    pub(crate) fn show_repository(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.palette = None;
        let previous = std::mem::replace(&mut self.path, path);
        self.store.note_recent(&previous, &self.path);
        self.work.is_home = false;
        self.note_opened();
        self.popover = None;
        self.sheet = None;
        self.sheet_behind = None;
        self.notice = None;
        self.is_working_copy_selected = false;
        self.selected_commit = None;
        self.chosen_commits.clear();
        self.reorder = None;
        self.changeset = None;
        self.selected_file = None;
        self.diff.clear();
        self.stash.diff.clear();
        self.changes.reset(cx);
        self.all_work.reset();
        self.reset_generation(cx);
        self.stash = Default::default();
        self.branch = Default::default();
        self.rewrite = None;
        self.history_limit = crate::repo::HISTORY_PAGE;
        self.simple = Default::default();
        self.sidebar_filter.update(cx, |f, cx| f.set_text("", cx));
        self.snapshot = Err(String::new());
        self.reload();
        self.place = if self.snapshot.as_ref().is_ok_and(|s| !s.status.files.is_empty()) {
            crate::views::Place::Changes
        } else {
            crate::views::Place::History
        };
        self.start_upkeep(cx);
        cx.notify();
    }

    /// Where a clone is being written.
    pub(crate) fn cloning_path(&self, cx: &gpui::App) -> Option<PathBuf> {
        match &self.sheet {
            Some(Sheet::CloneRepository(sheet)) if sheet.progress.is_some() => Some(PathBuf::from(sheet.path.read(cx).text().trim())),
            _ => None,
        }
    }

    pub(crate) fn has_repository(&self) -> bool {
        !self.path.as_os_str().is_empty()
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
                refused.push(path.display().to_string());
            } else if self.store.repositories.len() > count {
                added.push(self.path.clone());
            }
        }
        self.offer_lfs(added, cx);
        if !refused.is_empty() {
            let message = if refused.len() == 1 {
                format!("{} isn't a Git repository.", refused[0])
            } else {
                format!("These folders aren't Git repositories: {}.", refused.join(", "))
            };
            self.notice = Some(Notice::error(message));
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
        if same_path(path, &self.path) {
            let is_home = self.work.is_home;
            match self.store.selected.clone() {
                Some(next) => {
                    self.show_repository(next, cx);
                    self.work.is_home = is_home;
                }
                None => {
                    self.path = PathBuf::new();
                    self.snapshot = Err(String::new());
                    self.popover = None;
                }
            }
        }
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
        if !same_path(&path, &self.path) {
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
                .hover(|s| s.bg(t.col(d.hover)))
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
                row("gs-clone", Icon::CloneRepository, "Clone a Repository from the Internet…", None, Some("Ctrl+Shift+O"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_clone_sheet(None, window, cx))),
            )
            .child(
                row("gs-create", Icon::CreateRepository, "Create a New Repository on Your PC…", None, Some("Ctrl+N"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_create_sheet(window, cx))),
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
            .child(column)
    }

    // MARK: Clone and Create

    pub(crate) fn open_clone_sheet(&mut self, url: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        let look = FieldLook::body(&self.theme);
        let url_field = cx.new(|cx| TextField::new(cx, "URL or username/repository", false, look.clone()));
        let base = self.store.last_clone_location.clone().unwrap_or_else(default_location);
        let path_field = cx.new(|cx| {
            let mut f = TextField::new(cx, "Local path", false, look);
            f.set_text(&base.to_string_lossy(), cx);
            f
        });
        cx.subscribe(&url_field, |this, field, event, cx| match event {
            FieldEvent::DeleteBeforeStart | FieldEvent::Key(_) => {}
            FieldEvent::Changed => {
                let url = field.read(cx).text().to_string();
                if let Some(Sheet::CloneRepository(sheet)) = &mut this.sheet {
                    // The path follows the URL (clonePath): its last folder
                    // is the repository's name while it was the last name.
                    let path = sheet.path.read(cx).text().to_string();
                    let next = follow_url(&path, &sheet.followed, &url);
                    sheet.followed = url;
                    sheet.error = None;
                    if next != path {
                        sheet.path.update(cx, |f, cx| f.set_text(&next, cx));
                    }
                }
                cx.notify();
            }
            FieldEvent::Submit | FieldEvent::Next => this.confirm_sheet(cx),
        })
        .detach();
        cx.subscribe(&path_field, |this, _, event, cx| match event {
            FieldEvent::DeleteBeforeStart | FieldEvent::Key(_) => {}
            FieldEvent::Submit | FieldEvent::Next => this.confirm_sheet(cx),
            FieldEvent::Changed => {
                if let Some(Sheet::CloneRepository(sheet)) = &mut this.sheet {
                    sheet.error = None;
                }
                cx.notify();
            }
        })
        .detach();
        if let Some(url) = url {
            url_field.update(cx, |f, cx| f.set_text(&url, cx));
        }
        let handle = url_field.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.sheet = Some(Sheet::CloneRepository(CloneSheet { url: url_field, path: path_field, followed: String::new(), error: None, progress: None, link: None }));
        cx.notify();
    }

    pub(crate) fn open_create_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        let look = FieldLook::body(&self.theme);
        let name = cx.new(|cx| TextField::new(cx, "repository-name", false, look.clone()));
        let description = cx.new(|cx| TextField::new(cx, "Optional", false, look.clone()));
        let base = self.store.last_create_location.clone().unwrap_or_else(default_location);
        let path = cx.new(|cx| {
            let mut f = TextField::new(cx, "Local path", false, look);
            f.set_text(&base.to_string_lossy(), cx);
            f
        });
        for field in [&name, &description, &path] {
            cx.subscribe(field, |this, _, event, cx| match event {
                FieldEvent::DeleteBeforeStart | FieldEvent::Key(_) => {}
                FieldEvent::Submit => this.confirm_sheet(cx),
                FieldEvent::Changed | FieldEvent::Next => {
                    if let Some(Sheet::CreateRepository(sheet)) = &mut this.sheet {
                        sheet.error = None;
                    }
                    cx.notify();
                }
            })
            .detach();
        }
        let handle = name.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.sheet = Some(Sheet::CreateRepository(CreateSheet { name, description, path, readme: true, error: None }));
        cx.notify();
    }

    /// Picks a folder for the open sheet's path field.
    pub(crate) fn choose_sheet_folder(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(chosen) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                let field = match &this.sheet {
                    Some(Sheet::CloneRepository(s)) => s.path.clone(),
                    Some(Sheet::CreateRepository(s)) => s.path.clone(),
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

    /// Clone's default button: checks, then clones off the main thread
    /// with progress in the sheet, and opens the clone.
    pub(crate) fn start_clone(&mut self, mut sheet: CloneSheet, cx: &mut Context<Self>) {
        if sheet.progress.is_some() {
            self.sheet = Some(Sheet::CloneRepository(sheet));
            return;
        }
        let input = sheet.url.read(cx).text().trim().to_string();
        let path = PathBuf::from(sheet.path.read(cx).text().trim());
        let problem = if input.is_empty() {
            Some("Enter a URL or username/repository.".to_string())
        } else {
            validate_clone_path(&path).err()
        };
        if let Some(problem) = problem {
            sheet.error = Some(problem);
            self.sheet = Some(Sheet::CloneRepository(sheet));
            cx.notify();
            return;
        }
        let Some(runtime) = self.runtime.clone() else { return };
        let url = clone_url(&input);
        sheet.progress = Some(CloneProgress { fraction: 0.0, description: "Cloning…".into() });
        for field in [&sheet.url, &sheet.path] {
            field.update(cx, |f, cx| f.set_read_only(true, cx));
        }
        self.sheet = Some(Sheet::CloneRepository(sheet));
        cx.notify();

        let (sender, receiver) = std::sync::mpsc::channel::<CloneProgress>();
        let target = path.clone();
        let task = cx.background_executor().spawn(async move {
            clone_repository(&runtime, &url, &target, &ExecOptions::default(), &mut |p| {
                let _ = sender.send(p);
            })
        });
        cx.spawn(async move |this, cx| {
            let mut task = std::pin::pin!(task);
            loop {
                // Progress is drained between short waits on the clone.
                let timer = cx.background_executor().timer(std::time::Duration::from_millis(100));
                let finished = futures_select(&mut task, timer).await;
                let mut latest = None;
                while let Ok(p) = receiver.try_recv() {
                    latest = Some(p);
                }
                let keep_going = this
                    .update(cx, |this, cx| {
                        if let (Some(p), Some(Sheet::CloneRepository(sheet))) = (latest, &mut this.sheet) {
                            sheet.progress = Some(p);
                            cx.notify();
                        }
                    })
                    .is_ok();
                match finished {
                    Some(result) => {
                        this.update(cx, |this, cx| this.finish_clone(result, &path, cx)).ok();
                        break;
                    }
                    None if !keep_going => break,
                    None => {}
                }
            }
        })
        .detach();
    }

    fn finish_clone(&mut self, result: Result<(), espalier_git::GitError>, path: &Path, cx: &mut Context<Self>) {
        match result {
            Ok(()) => {
                let link = match self.sheet.take() {
                    // Another repository's address may have been typed.
                    Some(Sheet::CloneRepository(sheet)) => sheet.link.filter(|l| l.link.url == sheet.url.read(cx).text().trim()),
                    _ => None,
                };
                if let Some(parent) = path.parent() {
                    self.store.last_clone_location = Some(parent.to_path_buf());
                }
                if self.open_repository(path, cx) {
                    self.ready_link = link;
                    self.asks_fork_use = Some(self.path.clone());
                    self.offer_lfs(vec![self.path.clone()], cx);
                }
            }
            Err(error) => {
                if let Some(Sheet::CloneRepository(sheet)) = &mut self.sheet {
                    sheet.progress = None;
                    sheet.error = Some(espalier_git::describe_error(&error));
                    for field in [&sheet.url, &sheet.path] {
                        field.update(cx, |f, cx| f.set_read_only(false, cx));
                    }
                }
            }
        }
        cx.notify();
    }

    /// Create's default button.
    pub(crate) fn create_repository_now(&mut self, mut sheet: CreateSheet, cx: &mut Context<Self>) {
        let name = sheet.name.read(cx).text().trim().to_string();
        let description = sheet.description.read(cx).text().trim().to_string();
        let base = PathBuf::from(sheet.path.read(cx).text().trim());
        let folder = sanitized_repository_name(&name);
        let problem = if name.is_empty() {
            Some("Enter a name for the repository.".to_string())
        } else if !base.is_absolute() {
            Some("Choose the folder by its full path.".to_string())
        } else if base.join(&folder).join(".git").exists() {
            Some("This folder is a repository already.".to_string())
        } else {
            None
        };
        if let Some(problem) = problem {
            sheet.error = Some(problem);
            self.sheet = Some(Sheet::CreateRepository(sheet));
            cx.notify();
            return;
        }
        let Some(runtime) = self.runtime.clone() else { return };
        let path = base.join(&folder);
        match create_repository(&runtime, &path, &name, &description, sheet.readme, &ExecOptions::default()) {
            Ok(()) => {
                self.store.last_create_location = Some(base);
                self.open_repository(&path, cx);
            }
            Err(error) => {
                sheet.error = Some(error.to_string());
                self.sheet = Some(Sheet::CreateRepository(sheet));
            }
        }
        cx.notify();
    }

    /// The Clone and Create sheets' parts: title, message, width, default
    /// button, and content.
    pub(crate) fn repository_sheet_parts(&self, cx: &mut Context<Self>) -> Option<(String, Option<String>, f32, String, Option<Div>)> {
        let t = self.theme;
        let d = &t.definition;
        let label = |text: &'static str| sans(div().w(px(96.)).flex_shrink_0(), &t, text_style::BODY, 500).text_color(t.col(d.text2)).child(text);
        let field_box = |field: &Entity<TextField>| {
            div()
                .flex_1()
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(d.radii.small))
                .bg(t.col(d.quiet))
                .border_1()
                .border_color(t.col(d.line2))
                .child(div().flex_1().min_w_0().overflow_hidden().child(field.clone()))
        };
        let choose = |cx: &mut Context<Self>| {
            div()
                .id("choose-folder")
                .h(px(28.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded_full()
                .bg(t.col(d.quiet_control))
                .shadow(card_shadow(&t))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.choose_sheet_folder(cx)))
                .child(sans(div(), &t, text_style::BODY, 500).text_color(t.col(d.text)).child("Choose…"))
        };
        let error_line = |error: &Option<String>| error.as_ref().map(|e| sans(div(), &t, 12.0, 500).text_color(t.col(d.delete)).child(e.clone()));
        match &self.sheet {
            Some(Sheet::CloneRepository(sheet)) => {
                let mut content = div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(div().flex().items_center().gap(px(10.)).child(label("URL")).child(field_box(&sheet.url)))
                    .child(div().flex().items_center().gap(px(10.)).child(label("Local Path")).child(field_box(&sheet.path)).child(choose(cx)))
                    .children(error_line(&sheet.error));
                if let Some(progress) = &sheet.progress {
                    content = content.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div().h(px(6.)).rounded_full().bg(t.col(d.line)).child(
                                    div().h_full().rounded_full().bg(t.col(d.palette.accent)).w(gpui::relative(progress.fraction.clamp(0.02, 1.0))),
                                ),
                            )
                            .child(sans(div().truncate(), &t, 12.0, 400).text_color(t.col(d.text2)).child(progress.description.clone())),
                    );
                }
                let working = sheet.progress.is_some();
                Some((
                    "Clone a Repository".into(),
                    None,
                    520.,
                    if working { "Cloning…".into() } else { "Clone".into() },
                    Some(content),
                ))
            }
            Some(Sheet::CreateRepository(sheet)) => {
                let name = sheet.name.read(cx).text().trim().to_string();
                let base = sheet.path.read(cx).text().trim().to_string();
                let readme = sheet.readme;
                let check = crate::changes::checkbox(&t, if readme { crate::changes::Check::On } else { crate::changes::Check::Off }, true);
                let mut content = div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(div().flex().items_center().gap(px(10.)).child(label("Name")).child(field_box(&sheet.name)))
                    .child(div().flex().items_center().gap(px(10.)).child(label("Description")).child(field_box(&sheet.description)))
                    .child(div().flex().items_center().gap(px(10.)).child(label("Local Path")).child(field_box(&sheet.path)).child(choose(cx)))
                    .child(
                        div()
                            .id("readme-check")
                            .ml(px(106.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(Sheet::CreateRepository(sheet)) = &mut this.sheet {
                                    sheet.readme = !sheet.readme;
                                }
                                cx.notify();
                            }))
                            .child(check)
                            .child(sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text)).child("Initialize this repository with a README")),
                    );
                if !name.is_empty() && !base.is_empty() {
                    let full = Path::new(&base).join(sanitized_repository_name(&name));
                    content = content.child(
                        sans(div(), &t, 12.0, 400).text_color(t.col(d.text2)).child(format!("The repository will be created at {}.", full.display())),
                    );
                }
                content = content.children(error_line(&sheet.error));
                Some(("Create a New Repository".into(), None, 520., "Create Repository".into(), Some(content)))
            }
            _ => None,
        }
    }
}

/// The clone path after the URL changes (clonePath): the repository's name
/// replaces the last one it put there, or is added to a plain folder.
fn follow_url(path: &str, previous_url: &str, url: &str) -> String {
    let path_buf = PathBuf::from(path);
    let name = clone_folder_name(url);
    if let Some(previous) = clone_folder_name(previous_url) {
        if path_buf.file_name().map(|n| n.to_string_lossy() == previous).unwrap_or(false) {
            let parent = path_buf.parent().map(Path::to_path_buf).unwrap_or_default();
            return match name {
                Some(name) => parent.join(name).to_string_lossy().into_owned(),
                None => parent.to_string_lossy().into_owned(),
            };
        }
        return path.to_string();
    }
    match name {
        Some(name) => path_buf.join(name).to_string_lossy().into_owned(),
        None => path.to_string(),
    }
}

/// A repository's name: its folder's.
pub fn repository_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// Waits for `task` or `timer`, whichever ends first: `Some` with the
/// task's result, or `None` when the timer ended first.
async fn futures_select<T: 'static>(task: &mut std::pin::Pin<&mut gpui::Task<T>>, timer: gpui::Task<()>) -> Option<T> {
    use std::future::Future;
    use std::task::Poll;
    let mut timer = std::pin::pin!(timer);
    std::future::poll_fn(|cx| {
        if let Poll::Ready(value) = task.as_mut().poll(cx) {
            return Poll::Ready(Some(value));
        }
        if timer.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        Poll::Pending
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clone_path_follows_the_url() {
        let base = "C:\\Users\\me\\Developer";
        let first = follow_url(base, "", "octocat/spoon-knife");
        assert_eq!(first, "C:\\Users\\me\\Developer\\spoon-knife");
        let second = follow_url(&first, "octocat/spoon-knife", "https://github.com/octocat/Hello-World.git");
        assert_eq!(second, "C:\\Users\\me\\Developer\\Hello-World");
        // A path the user changed stays.
        assert_eq!(follow_url("D:\\mine", "octocat/spoon-knife", "octocat/x"), "D:\\mine");
        // A URL being typed leaves the folder alone until it names one.
        assert_eq!(follow_url(base, "", "https://gith"), base);
    }
}
