// The main window in the floating cards layout (Default's): the toolbar
// and sidebar on the oat backdrop, and History's two panes as cream cards
// floating on it, 10 apart, 4 after the sidebar and 12 from the window's
// edges (Shell/FloatingPanes.swift).

use crate::motion::Washed;
use std::path::PathBuf;
use std::rc::Rc;

use espalier_git::{get_changed_files, SyncAction, Commit, DiffSource, GitRuntime};
use espalier_theme::{metrics, text_style, Color, Dynamic, Theme};
use gpui::{
    div, prelude::*, px, uniform_list, AnyElement, Context, Div, FocusHandle, SharedString, Window,
    WindowControlArea,
};

use crate::changes::ChangesState;
use crate::diff_view::DiffPlace;
use crate::formatting::short_time;
use crate::graph_view;
use crate::icons::{icon, Icon};
use crate::repo::RepoSnapshot;
use crate::repository_model::{Parked, RepositoryModel};
use crate::searching::SEARCH_DIMMING;
use crate::style::{card_shadow, hsla, mono, sans, ThemeExt};

/// Card spacing (PaneCards).
pub(crate) const CARD_GAP: f32 = 10.0;
pub(crate) const WINDOW_EDGE: f32 = 12.0;
pub(crate) const AFTER_SIDEBAR: f32 = 4.0;

/// The Changes column's width: its ideal (Metrics.Column.changesFileList).
pub(crate) fn changes_column_width() -> f32 {
    metrics::columns::CHANGES_FILE_LIST.ideal
}
/// Default's pane header and History row heights (roomy rows).
/// Frost's inset card: its margin and corner.
pub(crate) const INSET_MARGIN: f32 = 8.0;
const INSET_RADIUS: f32 = 10.0;
/// The background's opacity in a card over the window's glass.
const GLASS_CARD: f32 = 0.4;
/// The backdrop's opacity over the blur, and the wash on it.
const GLASS_BACKDROP: f32 = 0.8;
const GLASS_WASH: Dynamic = Dynamic { light: Color::hex(0x1A1A1A).with_alpha(0.05), dark: Color::hex(0xEBEBEB).with_alpha(0.05) };
/// Default's ref tags are pills (Metrics.Pill when not mono).
/// The pills' share of the title's line.
const REFS_WIDTH_FRACTION: f32 = 0.6;
/// Between a row's pills.
const CAPSULE_SPACING: f32 = 4.;
const MAXIMUM_CAPSULES: usize = 3;
/// A remote branch's pill is a fainter tint (RefCapsuleStyle.remoteTintScale).
const REMOTE_TINT_SCALE: f32 = 0.6;
/// The unpushed arrow after a commit's title (Metrics.CommitRow).
/// Frost's gray tag label, and its remote branches' outline.
const NEUTRAL_TINT: f32 = 0.14;
const REMOTE_OUTLINE: f32 = 0.45;
pub(crate) const UNPUSHED_GLYPH_SIZE: f32 = 10.0;

/// Beside a pull request's chip, when the last fetch was shows only in a
/// window at least this wide.
const FETCHED_WIDTH: f32 = 1440.;

/// The place the window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Changes,
    History,
    /// A branch, by its full ref: the history focused on its tip, or its
    /// commits compared with the current branch's.
    Branch(String),
    /// A tag: the history, focused on its commit.
    Tag(String),
    /// A stash entry, by its commit.
    Stash(String),
    /// An open pull request, by its number.
    PullRequest(u64),
}

pub struct MainWindow {
    /// The open repository.
    pub(crate) repo: RepositoryModel,
    pub(crate) parked: Parked,
    pub(crate) locks: crate::operations::Locks,
    pub(crate) theme: Theme,
    /// Windows' own appearance, light or dark.
    pub(crate) system_appearance: espalier_theme::Appearance,
    /// The Settings window, once it has opened.
    pub(crate) settings_window: Option<gpui::WindowHandle<crate::settings::SettingsWindow>>,
    pub(crate) runtime: Option<GitRuntime>,
    /// A field to focus at the next draw.
    pub(crate) pending_focus: Option<FocusHandle>,
    /// A sheet without a field holds the keys here; what had them before.
    pub(crate) sheet_focus: gpui::FocusHandle,
    /// The sheet that comes back when the one in front closes.
    pub(crate) prompts: crate::credentials::Prompts,
    /// What was just copied, by its button: a check for a moment.
    pub(crate) copied: Option<(SharedString, u64)>,
    /// "Do not show this message again" is on in the question that's open.
    pub(crate) suppresses_question: bool,
    /// A repository just cloned, asked about when it proves to be a fork.
    pub(crate) asks_fork_use: Option<PathBuf>,
    pub(crate) cloning: crate::cloning::Cloning,
    pub(crate) avatars: crate::avatars::Avatars,
    /// The first run's steps, until they're done.
    pub(crate) welcome: Option<crate::welcome::Welcome>,
    /// Preview Pull Request's diff.
    pub(crate) preview_diff: crate::diff_view::DiffPane,
    /// The keyboard is on the shown diff.
    pub(crate) diff_focus: gpui::FocusHandle,
    pub(crate) is_diff_focused: bool,
    pub(crate) is_search_focused: bool,
    pub(crate) diff_drag: Option<crate::diff_select::DiffDrag>,
    pub(crate) diff_find: std::cell::RefCell<crate::diff_find::DiffFind>,
    pub(crate) find_field: gpui::Entity<crate::text_field::TextField>,
    /// The place whose diff was drawn last.
    pub(crate) shown_diff: std::cell::Cell<Option<crate::diff_view::DiffPlace>>,
    pub(crate) notifying: crate::notifying::Notifying,
    pub(crate) identities: crate::commit_identities::Identities,
    pub(crate) focus_before_sheet: Option<Option<gpui::FocusHandle>>,
    /// Whether the window is drawn on glass.
    pub(crate) is_glass: bool,
    pub(crate) lists: crate::rewriting::ListFocus,
    pub(crate) is_changes_list_focused: bool,
    pub(crate) files_scroll: gpui::UniformListScrollHandle,
    pub(crate) changes_scroll: gpui::UniformListScrollHandle,
    /// The width of a character of the diff's code.
    pub(crate) code_width: f32,
    /// The repositories whose commit-graph file was looked for.
    commit_graphs: std::collections::HashSet<std::path::PathBuf>,
    /// The toast showing: its message, once its timer is running.
    pub(crate) toast: crate::undo::ToastState,
    pub(crate) layers: crate::motion::Layers,
    /// How each list's rows move.
    pub(crate) rows: std::cell::RefCell<std::collections::HashMap<&'static str, crate::motion::Rows>>,
    /// The section closed last, and when.
    pub(crate) closing: Option<(String, std::time::Instant)>,
    /// A stash whose changes conflicted when put back, and its repository.
    pub(crate) conflicted_restore: Option<(PathBuf, espalier_git::ConflictedRestore)>,
    pub(crate) pruned: Vec<crate::pruning::Pruned>,
    pub(crate) github: crate::github::GitHubState,
    pub(crate) ai: crate::ai::AiState,
    /// The window's size when it was last drawn.
    pub(crate) window_width: f32,
    pub(crate) window_height: f32,
    /// Counts the sign-ins started.
    pub(crate) sign_ins: u64,
    /// What other programs asked to open, and a link ready to go on.
    pub(crate) requests: std::collections::VecDeque<crate::links::Request>,
    pub(crate) ready_link: Option<crate::external::PendingLink>,
    /// The sidebar's filter field.
    pub(crate) sidebar_filter: gpui::Entity<crate::text_field::TextField>,
    /// The screen the window is on, where Settings opens.
    pub(crate) display_id: Option<gpui::DisplayId>,
    /// The full sidebar's column shows; each window opens without it.
    pub(crate) shows_sidebar: bool,
    /// Commit Info's column shows.
    pub(crate) shows_commit_info: bool,
    /// Where a commit's description was last drawn to.
    pub(crate) body_width: std::rc::Rc<std::cell::Cell<f32>>,
    pub(crate) rail_popover: Option<crate::rail::RailSection>,
    /// Where the location control was last drawn.
    location_left: std::rc::Rc<std::cell::Cell<f32>>,
    /// The toolbar's search field, and what it found.
    pub(crate) search_field: gpui::Entity<crate::text_field::TextField>,
    pub(crate) history_scroll: gpui::UniformListScrollHandle,
    pub(crate) graph_hover: crate::navigation::GraphHover,
    /// The commit just jumped to, whose node pulses.
    pub(crate) pulse: Option<(String, std::time::Instant)>,
    pub(crate) trails: crate::navigation::Trails,
    pub(crate) popover: Option<crate::home::Popover>,
    pub(crate) palette: Option<crate::command_palette::Palette>,
    pub(crate) menu: Option<crate::menu::ContextMenu>,
    /// The repositories added and the app's other saved state.
    pub(crate) store: crate::store::Store,
    /// Home, and the work in every repository.
    pub(crate) work: crate::work::WorkState,
    pub(crate) work_pulls: crate::work_pulls::PullsState,
    pub(crate) work_focus: gpui::FocusHandle,
    pub(crate) shelf_scroll: gpui::ScrollHandle,
}

impl MainWindow {
    /// Closes the menu, sheet, alert or popover in front, or stops writing
    /// the commit message.
    pub(crate) fn close_front(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() || self.repo.whitespace_hint.take().is_some() || self.palette.take().is_some() || (self.repo.sheet.is_none() && (self.repo.reachability.take().is_some() || self.repo.reorder.take().is_some())) {
        } else if self.repo.sheet.is_some() || self.shows_prompt() {
            self.cancel_sheet(cx);
        } else if self.repo.notice.is_none() && self.leave_welcome_step(cx) {
        } else if self.repo.ai_conflicts.is_shown() {
            self.leave_ai_conflicts(cx);
        } else if self.repo.notice.take_if(|n| n.is_error()).is_some() || self.popover.take().is_some() || self.close_rail_popover(cx) || self.repo.pull.popover.take().is_some() || self.close_sparkle_popover() || self.close_hook_output() || self.close_fetch_failure() || self.close_composer_popover() {
        } else if self.shown_diff.get().is_some() && self.close_diff_find(cx) {
        } else if let Some(place) = self.shown_diff.get().filter(|p| self.is_diff_focused && self.diff_pane(*p).selection.is_some()) {
            self.diff_pane_mut(place).selection = None;
        } else {
            self.cancel_generation(cx);
            self.cancel_assisted();
        }
        cx.notify();
    }
}

impl MainWindow {
    /// Where popovers under the location control start.
    pub(crate) fn popover_left(&self) -> f32 {
        self.location_left.get()
    }

    /// The arrow after the title of a commit with something to push.
    pub(crate) fn unpushed_arrow(&self, sha: &str, why: String) -> gpui::Stateful<Div> {
        div()
            .id(SharedString::from(format!("unpushed-{sha}")))
            .flex_shrink_0()
            .tooltip(crate::tooltip::tooltip(&self.theme, SharedString::from(why)))
            .child(icon(Icon::ArrowUp, UNPUSHED_GLYPH_SIZE, self.theme.col(self.theme.definition.palette.accent)))
    }

    /// The operation the toolbar shows. The composer shows a commit.
    fn toolbar_operation(&self) -> Option<&String> {
        self.repo.busy.as_ref().filter(|label| !self.repo.changes.committing && *label != crate::stashes::SETTLING)
    }

    pub fn new(runtime: Option<GitRuntime>, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = crate::store::Store::load();
        let system_appearance = crate::preferences::appearance_of(window.appearance());
        let theme = store.preferences.theme(system_appearance);
        crate::formatting::set_current(store.preferences.formatting());
        crate::markdown::UNDERLINES_LINKS.store(store.preferences.underlines_links, std::sync::atomic::Ordering::Relaxed);
        cx.observe_window_appearance(window, |this, window, cx| {
            this.system_appearance = crate::preferences::appearance_of(window.appearance());
            this.apply_preferences(cx);
        })
        .detach();
        Self::register_commands(window, cx);
        // Closing the window quits, Settings with it.
        let this = cx.entity();
        window.on_window_should_close(cx, move |_, cx| {
            let quits = this.update(cx, |this, cx| this.may_quit(cx));
            if quits {
                cx.quit();
            }
            quits
        });
        // Quitting ends a fetch or push that runs.
        cx.on_app_quit(|this, cx| {
            this.stop_every_sync(cx);
            async {}
        })
        .detach();
        let changes = ChangesState::new(&theme, cx);
        // Coming back to the window picks up what changed meanwhile.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh(cx);
                this.scan_watched_folders(cx);
                match &mut this.repo.sheet {
                    Some(crate::branches::Sheet::CloneRepository(sheet)) => sheet.check_again(),
                    Some(crate::branches::Sheet::CreateRepository(sheet)) => sheet.check_again(),
                    _ => {}
                }
            }
        })
        .detach();
        let sidebar_filter = cx.new(|cx| crate::text_field::TextField::new(cx, "Filter", false, crate::text_field::FieldLook::body(&theme)).searching());
        let search_field = cx.new(|cx| crate::text_field::TextField::new(cx, "Search Commits", false, crate::text_field::FieldLook::body(&theme)).searching());
        cx.subscribe(&search_field, |this, _, event, cx| match event {
            crate::text_field::FieldEvent::Changed => this.search_changed(cx),
            // Enter goes to the next match.
            crate::text_field::FieldEvent::Next => this.step_match(true, cx),
            _ => {}
        })
        .detach();
        cx.subscribe(&sidebar_filter, |_, _, _, cx| cx.notify()).detach();
        let find_field = cx.new(|cx| crate::text_field::TextField::new(cx, "Find in Diff", false, crate::text_field::FieldLook::body(&theme)));
        cx.subscribe(&find_field, |this: &mut Self, _, event, cx| match event {
            crate::text_field::FieldEvent::Changed => this.find_changed(cx),
            crate::text_field::FieldEvent::Next => {
                if let Some(place) = this.shown_diff.get() {
                    this.step_diff_find(place, true, cx);
                }
            }
            _ => {}
        })
        .detach();
        let missing_git = runtime.is_none();
        let notifying = crate::notifying::Notifying::new(window, cx);
        let mut this = Self {
            repo: RepositoryModel::new(PathBuf::new(), changes),
            parked: Default::default(),
            locks: Default::default(),
            theme,
            system_appearance,
            settings_window: None,
            runtime,
            pending_focus: None,
            sheet_focus: cx.focus_handle(),
            focus_before_sheet: None,
            is_glass: false,
            lists: crate::rewriting::ListFocus::new(cx),
            is_changes_list_focused: false,
            files_scroll: gpui::UniformListScrollHandle::new(),
            changes_scroll: gpui::UniformListScrollHandle::new(),
            code_width: 7.,
            commit_graphs: Default::default(),
            toast: Default::default(),
            layers: Default::default(),
            rows: Default::default(),
            closing: None,
            conflicted_restore: None,
            pruned: Vec::new(),
            popover: None,
            palette: None,
            menu: None,
            github: crate::github::GitHubState::load(),
            ai: crate::ai::AiState::load(),
            window_width: metrics::window::DEFAULT_WIDTH,
            window_height: metrics::window::DEFAULT_HEIGHT,
            sign_ins: 0,
            requests: Default::default(),
            ready_link: None,
            sidebar_filter,
            display_id: None,
            shows_sidebar: false,
            shows_commit_info: false,
            body_width: std::rc::Rc::new(std::cell::Cell::new(400.)),
            rail_popover: None,
            location_left: Default::default(),
            search_field,
            history_scroll: gpui::UniformListScrollHandle::new(),
            graph_hover: Default::default(),
            pulse: None,
            trails: Default::default(),
            prompts: Default::default(),
            copied: None,
            suppresses_question: false,
            asks_fork_use: None,
            cloning: Default::default(),
            avatars: Default::default(),
            welcome: (!store.has_shown_welcome && store.repositories.is_empty()).then(Default::default),
            preview_diff: Default::default(),
            diff_focus: cx.focus_handle(),
            is_diff_focused: false,
            is_search_focused: false,
            diff_drag: None,
            diff_find: Default::default(),
            find_field,
            shown_diff: Default::default(),
            notifying,
            identities: Default::default(),
            store,
            work: crate::work::WorkState::load(),
            work_pulls: Default::default(),
            work_focus: cx.focus_handle(),
            shelf_scroll: gpui::ScrollHandle::new(),
        };
        if missing_git {
            this.repo.notice = Some(crate::branches::Notice::error("Espalier couldn't find its copy of Git.".into()));
        }
        if let Some(problem) = &this.store.problem {
            let notice = crate::branches::Notice::error(problem.message());
            let window = cx.entity().downgrade();
            // After the repository that opens, which has its own.
            cx.defer(move |cx| {
                window.update(cx, |this, cx| {
                    this.repo.notice = Some(notice);
                    cx.notify();
                }).ok();
            });
        }
        // The folder it was started with, else the repository open last.
        let opens_home = path.is_none() && this.store.preferences.shows_home;
        if let Some(path) = path {
            this.add_paths(&[path], cx);
        } else if let Some(selected) = this.store.selected.clone() {
            this.open_repository(&selected, cx);
        }
        if opens_home {
            this.show_home(cx);
        }
        this.start_work(cx);
        this.install_lfs_filters_at_launch(cx);
        this
    }

    /// Reads the repository again off the main thread: History keeps its
    /// selected commit where it still exists, Changes its chosen files and
    /// lines.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self.reload_then(cx, |_, _| {});
    }

    /// Reads the repository again, then does `then` with it, whichever is
    /// open by then. A read that a newer one overtook isn't shown.
    pub(crate) fn reload_then(&mut self, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static) {
        let Some(runtime) = self.runtime.clone() else { return };
        if self.repo.path.as_os_str().is_empty() {
            return;
        }
        let ticket = self.repo.refresh.start();
        let (path, theme, request) = (self.repo.path.clone(), self.theme.definition, self.history_request());
        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move {
                let fresh = RepoSnapshot::load(&runtime, &path, &theme, &request).map_err(|e| e.to_string());
                let unavailable = if fresh.is_err() { crate::messages::why_unavailable(&runtime, &path) } else { None };
                (fresh, unavailable)
            }
        });
        cx.spawn(async move |this, cx| {
            let (fresh, unavailable) = task.await;
            this.update(cx, |this, cx| {
                this.in_repository(&path, cx, |this, cx| {
                    if this.repo.refresh.takes(ticket) {
                        this.repo.unavailable = unavailable;
                        this.apply_snapshot(fresh.map(Rc::new));
                        this.reconcile_amending(cx);
                        this.continue_search(cx);
                    }
                    then(this, cx);
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Does `then` once the open repository has been read.
    pub(crate) fn when_loaded(&mut self, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static) {
        if self.is_loading() {
            self.repo.when_loaded.push(Box::new(then));
        } else {
            then(self, cx);
        }
    }

    /// The open repository is being read for the first time.
    pub(crate) fn is_loading(&self) -> bool {
        self.repo.snapshot.is_err() && self.has_repository() && !self.repo.refresh.has_loaded()
    }

    pub(crate) fn history_request(&self) -> crate::repo::HistoryRequest {
        crate::repo::HistoryRequest {
            scope: self.store.history_scope,
            style: self.store.history_style,
            branch: self.shown_branch(),
            limit: self.repo.history_limit,
        }
    }

    /// Shows what was read, keeping what's selected where it still exists.
    pub(crate) fn apply_snapshot(&mut self, fresh: Result<Rc<RepoSnapshot>, String>) {
        let selected = self.repo.select_next.take().or_else(|| self.selected_sha());
        let unchanged = matches!((&fresh, &self.repo.snapshot), (Ok(new), Ok(old)) if new.status == old.status && new.revisions == old.revisions && new.commits.len() == old.commits.len() && new.line_counts == old.line_counts);
        self.repo.snapshot = fresh;
        self.take_line(selected.clone());
        self.reconcile_branch();
        if !unchanged || self.is_simple() {
            self.select_again(selected);
        }
        self.update_search();
        self.reconcile_conflicts();
        self.reconcile_changes();
        self.reconcile_stash();
        self.reconcile_undo();
        self.reconcile_tags();
        self.reconcile_rewrites();
    }

    /// Writes git's commit-graph file in the background when History shows a
    /// repository without one, once for each, and between operations: a
    /// fetch can write it itself.
    fn follow_commit_graph(&mut self, cx: &mut Context<Self>) {
        let shows_history = matches!(self.repo.place, Place::History | Place::Branch(_) | Place::Tag(_)) && self.shows_repository() && self.repo.snapshot.is_ok();
        let Some(runtime) = self.runtime.clone().filter(|_| shows_history && self.repo.busy.is_none()) else { return };
        if self.commit_graphs.insert(self.repo.path.clone()) {
            let path = self.repo.path.clone();
            let write = self.locked(path.clone(), cx, move || {
                let options = espalier_git::ExecOptions { is_background: true, ..Default::default() };
                if espalier_git::write_commit_graph_if_missing(&runtime, &path, &options).is_err() {
                    log::warn!("Writing a commit-graph failed");
                }
            });
            write.detach();
        }
    }

    /// Selects a commit, loads its files, and selects its first.
    pub(crate) fn select_commit(&mut self, ix: usize) {
        self.repo.is_working_copy_selected = false;
        self.repo.selected_commit = Some(ix);
        self.repo.chosen_commits.clear();
        self.repo.commit_anchor = None;
        self.repo.reachability = None;
        self.repo.body_expanded = false;
        self.repo.changeset = None;
        self.repo.selected_file = None;
        self.repo.diff.clear();
        let Some(sha) = self.selected_sha() else { return };
        let asked = sha.clone();
        self.read(
            move |runtime, path| get_changed_files(runtime, path, &asked).map_err(|e| e.to_string()),
            move |this, changeset, _| {
                if this.repo.chosen_commits.is_empty() && this.selected_sha() == Some(sha) {
                    this.take_changeset(changeset);
                }
            },
        );
    }

    /// Shows the files read for the selected commits, unless they show
    /// already, and the first one's diff.
    pub(crate) fn take_changeset(&mut self, changeset: Result<espalier_git::Changeset, String>) {
        if self.repo.changeset.is_some() {
            return;
        }
        let has_files = changeset.as_ref().is_ok_and(|c| !c.files.is_empty());
        self.repo.changeset = Some(changeset.map(Rc::new));
        if has_files {
            self.select_file(0);
        }
    }

    /// Selects a file of the selected commit and loads its diff.
    pub(crate) fn select_file(&mut self, ix: usize) {
        self.repo.selected_file = Some(ix);
        let (Ok(snapshot), Some(Ok(changeset)), Some(commit_ix)) = (&self.repo.snapshot, &self.repo.changeset, self.repo.selected_commit)
        else {
            return;
        };
        let (Some(commit), Some(file)) = (self.listed_commits(snapshot).get(commit_ix), changeset.files.get(ix)) else { return };
        let source = match self.repo.loaded_range.clone().filter(|_| !self.repo.chosen_commits.is_empty()) {
            Some((base, head)) => DiffSource::Range { base, head, file: file.clone() },
            None => DiffSource::Commit { sha: commit.sha.clone(), file: file.clone() },
        };
        self.load_diff(DiffPlace::History, source);
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(handle) = self.pending_focus.take() {
            window.focus(&handle, cx);
        }
        self.follow_layers();
        self.open_next_request(window, cx);
        self.follow_prompts(cx);
        self.ask_next_waiting(cx);
        self.hold_sheet_focus(window, cx);
        self.follow_merge_message(cx);
        if let Some(message) = self.repo.pending_message.take() {
            self.set_message(&message, cx);
        }
        self.follow_avatars(window, cx);
        self.follow_welcome(window, cx);
        self.follow_cloning(window, cx);
        self.follow_create(cx);
        self.follow_place(cx);
        self.follow_reveal(cx);
        self.follow_co_author_field(window, cx);
        self.follow_github(cx);
        self.follow_commit_graph(cx);
        self.follow_protection(cx);
        self.follow_branch_name(cx);
        self.follow_completions(window, cx);
        if self.pulse.as_ref().is_some_and(|(_, since)| since.elapsed() >= crate::navigation::PULSE) {
            self.pulse = None;
        }
        if self.pulse.is_some() {
            window.request_animation_frame();
        }
        self.repo.changes.focused = if window.is_window_active() { self.repo.changes.focused_field(window, cx) } else { None };
        self.follow_notifications(cx);
        self.follow_identities(cx);
        self.window_width = window.viewport_size().width.into();
        self.display_id = window.display(cx).map(|d| d.id());
        self.window_height = window.viewport_size().height.into();
        if let Place::PullRequest(number) = self.repo.place {
            self.load_pull_request_changes(number, cx);
        }
        if let Some(reference) = self.github.next_worktree.take_if(|_| self.repo.busy.is_none()) {
            self.open_add_worktree(Some(&reference), window, cx);
        }
        self.check_merge(cx);
        self.follow_ai_conflicts(cx);
        self.apply_glass(window);
        self.measure_code(window);
        self.update_all_work(cx);
        self.follow_reads(cx);
        self.read_diffs(cx);
        self.settle_hook_line();
        self.shown_diff.set(None);
        self.is_search_focused = gpui::Focusable::focus_handle(self.search_field.read(cx), cx).is_focused(window);
        self.is_diff_focused = self.diff_focus.is_focused(window) && window.is_window_active();
        self.focus_list(window, cx);
        self.is_changes_list_focused = self.lists.changes.is_focused(window);
        let t = self.theme;
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .when(!t.definition.is_frost(), |root| root.bg(t.col(t.definition.backdrop)))
            .when(t.definition.is_frost(), |root| {
                root.bg(hsla(t.c(GLASS_WASH).over(t.c(t.definition.backdrop))).opacity(GLASS_BACKDROP))
            })
            .text_color(t.col(t.definition.text));
        let root = sans(root, &t, text_style::BODY, 400);

        let root = root
            // Another repository's screen is there at once.
            .id(SharedString::from(format!("main:{}", self.repo.path.display())))
            .on_action(cx.listener(|this, _: &crate::text_field::Undo, _, cx| this.undo_last_operation(cx)))
            .on_action(cx.listener(|this, _: &crate::row_menus::OpenContextMenu, window, cx| this.open_keyboard_menu(window, cx)))
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                let paths: Vec<PathBuf> = paths.paths().to_vec();
                this.add_paths(&paths, cx);
            }));
        if self.is_on_home() && self.repo.sheet.is_none() && window.focused(cx).is_none() {
            window.focus(&self.work_focus, cx);
        }
        if let Some(welcome) = &self.welcome {
            let view = self.welcome_view(welcome, cx).into_any_element();
            let (alert, sheet, menu) = (self.moving_alert(cx), self.moving_sheet(cx), self.moving_menu(window, cx));
            return root.relative().child(view).children(sheet).children(alert).children(menu);
        }
        let shown = if self.is_on_home() || self.shown_clone().is_some() { &Err(String::new()) } else { &self.repo.snapshot };
        let snapshot = match shown {
            Ok(s) => s.clone(),
            Err(message) => {
                let body = if let Some(clone) = self.shown_clone() {
                    self.cloning_view(clone, cx).into_any_element()
                } else if self.is_on_home() {
                    self.home_screen(cx).into_any_element()
                } else if self.has_repository() {
                    let place = self.card().flex_1().min_w_0().when(!self.is_loading(), |card| card.child(self.unavailable_place(message, cx)));
                    let edge = if t.definition.is_frost() { INSET_MARGIN } else { WINDOW_EDGE - AFTER_SIDEBAR };
                    let panes = div().flex_1().min_h_0().flex().pl(px(edge)).child(self.panes(vec![place]));
                    div().flex_1().min_h_0().flex().flex_col().children(self.shelf(cx)).child(panes).into_any_element()
                } else {
                    self.get_started(cx).into_any_element()
                };
                if self.rows_move() {
                    window.request_animation_frame();
                }
                let toast = self.moving_toast(cx);
                let alert = self.moving_alert(cx);
                let popover = self.moving_popover(cx);
                let palette = self.moving_palette(cx);
                let sheet = self.moving_sheet(cx);
                let menu = self.moving_menu(window, cx);
                return root
                    .relative()
                    .child(self.toolbar(None, cx))
                    .child(if self.is_on_home() && self.shows_rail() {
                        div().flex_1().min_h_0().flex().child(self.icon_rail(None, cx)).child(div().flex_1().min_w_0().flex().flex_col().child(body)).into_any_element()
                    } else {
                        body
                    })
                    .children(toast)
                    .children(popover)
                    .children(palette)
                    .children(sheet)
                    .children(alert)
                    .children(menu);
            }
        };

        let content = match &self.repo.place {
            Place::Stash(sha) => self.stash_place(&snapshot, sha, cx),
            Place::PullRequest(number) => self.pull_request_place(*number, cx),
            Place::Changes => self.changes_place(window, cx),
            Place::History | Place::Tag(_) | Place::Branch(_) => {
                let (history, detail) = (self.history_card(&snapshot, cx), self.detail_card(&snapshot, cx));
                let info = self.commit_info(&snapshot, cx);
                self.panes([history, detail].into_iter().chain(info).collect())
            }
        };
        if self.rows_move() {
            window.request_animation_frame();
        }
        let toast = self.moving_toast(cx);
        let alert = self.moving_alert(cx);
        let popover = self.moving_popover(cx);
        let palette = self.moving_palette(cx);
        let rail_popover = self.moving_rail_popover(&snapshot, cx);
        let whitespace_hint = self.moving_hint(cx);
        let cards = self.moving_cards(window, cx);
        let ai_conflicts = self.ai_conflicts_layer(cx);
        let sheet = self.moving_sheet(cx);
        let menu = self.moving_menu(window, cx);
        root.relative()
            .child(self.toolbar(Some(&snapshot), cx))
            // Without the sidebar the cards keep the window's edge.
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .map(|row| {
                        if self.shows_rail() {
                            return row.child(self.icon_rail(Some(&snapshot), cx));
                        }
                        // The sidebar is cut to its width as it goes, and
                        // the cards keep the window's edge without it.
                        let edge = if t.definition.is_frost() { INSET_MARGIN } else { WINDOW_EDGE - AFTER_SIDEBAR };
                        let shows = self.shows_sidebar && !self.is_sidebar_hidden();
                        let sidebar = self.draws_section("sidebar", shows).then(|| self.sidebar(&snapshot, cx));
                        let full = metrics::columns::SIDEBAR.ideal;
                        let lasts = if shows { crate::motion::ARRIVE } else { crate::motion::LEAVE };
                        row.child(crate::motion::tween("sidebar-width", if shows { 1. } else { 0. }, lasts, move |at| {
                            let column = div().absolute().top_0().right_0().h_full().w(px(full)).flex().children(sidebar);
                            div().relative().flex_shrink_0().h_full().overflow_hidden().w(px(edge + (full - edge) * at)).child(column)
                        }))
                    })
                    .child(crate::motion::leaning(self.is_sidebar_hidden(), match self.shelf(cx) {
                        Some(shelf) => div().flex_1().min_w_0().flex().flex_col().child(shelf).child(div().flex_1().min_h_0().flex().child(content)),
                        None => content,
                    })),
            )
            .children(toast)
            .children(popover)
            .children(rail_popover)
            .children(whitespace_hint)
            .children(palette)
            .children(cards)
            .children(ai_conflicts)
            .children(sheet)
            .children(alert)
            .children(menu)
    }
}

// MARK: - Pieces

/// Before and after a part of the location control, inside its wash.
const SEGMENT_PADDING: f32 = 10.;

/// A History row's height and avatar: roomy, or Frost's compact.
pub(crate) fn history_row_height(t: &Theme) -> f32 {
    if t.definition.is_frost() { 32. } else { 42. }
}

pub(crate) fn history_avatar(t: &Theme) -> f32 {
    if t.definition.is_frost() { 20. } else { 22. }
}

/// A ref tag's height, padding, and symbol: a pill, or Frost's label.
fn ref_height(t: &Theme) -> f32 {
    if t.definition.is_frost() { 18. } else { 20. }
}

fn ref_padding(t: &Theme) -> f32 {
    if t.definition.is_frost() { 7. } else { 8. }
}

fn ref_symbol(t: &Theme) -> f32 {
    if t.definition.is_frost() { 9.5 } else { 9. }
}

/// A ref tag's type: bold sans, or Frost's semibold mono.
fn ref_type(el: Div, t: &Theme) -> Div {
    if t.definition.is_frost() { mono(el, t, 10., 600) } else { sans(el, t, 11., 700) }
}

impl MainWindow {
    /// A pane: a cream card floating on the backdrop, or clear in Frost's
    /// one inset card.
    pub(crate) fn card(&self) -> Div {
        let t = &self.theme;
        div()
            .when(!t.definition.is_frost(), |card| card.bg(t.col(t.definition.background)).rounded(px(t.definition.radii.card)).shadow(card_shadow(t)))
            .overflow_hidden()
            .flex()
            .flex_col()
    }

    /// The content beside the sidebar: its panes as floating cards, or edge
    /// to edge in one card with hairlines between them (InsetCard.swift).
    pub(crate) fn panes(&self, panes: Vec<Div>) -> Div {
        self.panes_below(None, panes)
    }

    /// The panes under a bar across all of them: a card of its own above
    /// theirs, or the top of the one card.
    pub(crate) fn panes_below(&self, bar: Option<Div>, panes: Vec<Div>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let area = div().flex_1().min_w_0().flex();
        if !d.is_frost() {
            let area = area.gap(px(CARD_GAP)).pl(px(AFTER_SIDEBAR)).pr(px(WINDOW_EDGE)).pb(px(WINDOW_EDGE));
            return match bar {
                Some(bar) => area.flex_col().child(bar).child(div().flex_1().min_h_0().flex().gap(px(CARD_GAP)).children(panes)),
                None => area.children(panes),
            };
        }
        let mut row = div().w_full().flex_1().min_h_0().flex();
        let card = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(INSET_RADIUS))
            .border_1()
            .border_color(t.col(d.line))
            .bg(t.col(d.background).opacity(GLASS_CARD));
        for (ix, pane) in panes.into_iter().enumerate() {
            row = row.children((ix > 0).then(|| div().w(px(1.)).h_full().flex_shrink_0().bg(t.col(d.line)))).child(pane);
        }
        area.pr(px(INSET_MARGIN)).pb(px(INSET_MARGIN)).child(
            card.children(bar.map(|bar| bar.border_b_1().border_color(t.col(d.line)))).child(row),
        )
    }

    /// A candy pill: a fully rounded tint of `color` with its name.
    pub(crate) fn candy_pill(&self, label: impl Into<SharedString>, color: Dynamic, filled: bool) -> Div {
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
        self.tag_shape(glyph, label, fill, text)
    }

    /// A ref tag's box: a capsule, or Frost's small rounded rectangle.
    pub(crate) fn tag_shape(&self, glyph: Option<Icon>, label: impl Into<SharedString>, fill: gpui::Hsla, text: gpui::Hsla) -> Div {
        let t = &self.theme;
        let pill = div()
            .flex_shrink_0()
            .h(px(ref_height(&self.theme)))
            .px(px(ref_padding(&self.theme)))
            .flex()
            .items_center()
            .rounded(px(t.definition.radii.tag.min(ref_height(t) / 2.)))
            .gap(px(3.))
            .bg(fill)
            .text_color(text)
            .children(glyph.map(|g| icon(g, ref_symbol(&self.theme), text)))
            .child(label.into());
        ref_type(pill, t)
    }

    pub(crate) fn capsule(&self, capsule: &Capsule) -> Div {
        match capsule {
            Capsule::Ref(r) => self.ref_pill(r),
            Capsule::Tag(name) if self.theme.definition.is_frost() => {
                let neutral = self.theme.col(self.theme.definition.text2);
                self.tag_shape(Some(Icon::Tag), name.clone(), neutral.opacity(NEUTRAL_TINT), neutral)
            }
            Capsule::Tag(name) => self.candy_pill_with(Some(Icon::Tag), name.clone(), crate::sidebar::TAGS, false),
        }
    }

    fn text_width(&self, text: &str, size: f32, weight: u16, cx: &gpui::App) -> f32 {
        let fonts = self.theme.definition.fonts;
        let font = gpui::Font { weight: gpui::FontWeight(crate::style::drawn_weight(&self.theme, weight)), ..gpui::font(fonts.text_family) };
        let system = cx.text_system();
        let id = system.resolve_font(&font);
        let size = px(size * fonts.text_scale);
        text.chars().map(|c| system.advance(id, size, c).map_or(f32::from(size), |a| f32::from(a.width))).sum()
    }

    fn ref_text_width(&self, text: &str, cx: &gpui::App) -> f32 {
        let fonts = self.theme.definition.fonts;
        if !self.theme.definition.is_frost() {
            return self.text_width(text, 11., 700, cx);
        }
        let system = cx.text_system();
        let id = system.resolve_font(&gpui::Font { weight: gpui::FontWeight(600.), ..gpui::font(fonts.code_family) });
        let size = px(10. * fonts.code_scale);
        text.chars().map(|c| system.advance(id, size, c).map_or(f32::from(size), |a| f32::from(a.width))).sum()
    }

    /// How wide a pill draws.
    fn capsule_width(&self, capsule: &Capsule, cx: &gpui::App) -> f32 {
        let text = |s: &str| self.ref_text_width(s, cx);
        let symbol = ref_symbol(&self.theme) + 3.;
        ref_padding(&self.theme) * 2.
            + match capsule {
                Capsule::Tag(name) => symbol + text(name),
                Capsule::Ref(r) => {
                    let glyph = if r.kind == crate::repo::RefKind::Remote { symbol } else { 0. };
                    let remote = r.remote.as_ref().map_or(0., |remote| 6. + text("│") + text(remote));
                    glyph + text(&r.name) + remote
                }
            }
    }

    /// A branch's pill: the current branch solid, the others a candy tint
    /// of their color (fainter, with a cloud, for a remote branch), and
    /// "│ origin" after a branch whose upstream is on the same commit.
    fn ref_pill(&self, r: &crate::repo::RowRef) -> Div {
        use crate::repo::RefKind;
        let t = &self.theme;
        let (fill, text) = match r.kind {
            RefKind::Current => (t.col(t.definition.palette.prominent), t.col(t.definition.palette.prominent_text)),
            RefKind::Local => (hsla(t.ref_tag_fill(r.color)), hsla(t.ref_tag_text(r.color))),
            RefKind::Remote if t.definition.is_frost() => (gpui::transparent_black(), t.col(r.color)),
            RefKind::Remote => {
                let (l, d) = t.definition.ref_tag_alpha;
                (t.col(r.color.at_alpha(l * REMOTE_TINT_SCALE, d * REMOTE_TINT_SCALE)), hsla(t.ref_tag_text(r.color)))
            }
        };
        let mut pill = div()
            .flex_shrink_0()
            .h(px(ref_height(&self.theme)))
            .px(px(ref_padding(&self.theme)))
            .flex()
            .items_center()
            .rounded(px(t.definition.radii.tag.min(ref_height(t) / 2.)))
            .gap(px(3.))
            .bg(fill)
            .text_color(text);
        if r.kind == RefKind::Remote {
            if t.definition.is_frost() {
                pill = pill.border_1().border_color(text.opacity(REMOTE_OUTLINE)).px(px(ref_padding(t) - 1.));
            }
            pill = pill.child(icon(Icon::Remotes, ref_symbol(&self.theme), text));
        }
        pill = pill.child(r.name.clone());
        if let Some(remote) = &r.remote {
            let secondary = text.opacity(if r.kind == RefKind::Current { 0.75 } else { 0.7 });
            pill = pill.child(div().text_color(secondary).child("│")).child(div().text_color(secondary).child(remote.clone()));
        }
        ref_type(pill, t)
    }

    fn toolbar(&self, snapshot: Option<&RepoSnapshot>, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let shows_column = self.shows_sidebar && self.store.preferences.sidebar_style == crate::rail::SidebarStyle::Hidden;
        let mut bar = div()
            .h(px(metrics::toolbar::HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .pl(px(WINDOW_EDGE))
            .child(
                // The sidebar's width while it shows, where the Mac's window
                // buttons sit.
                div()
                    .when(shows_column, |lead| lead.w(px(metrics::columns::SIDEBAR.ideal - WINDOW_EDGE)))
                    .flex_shrink_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .pr(px(8.))
                    .gap(px(8.))
                    .child(
                        div()
                            .id("app-menu")
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .cursor_pointer()
                            .button_wash(t.col(t.definition.hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let entries = this.app_menu();
                                this.open_menu(gpui::point(px(WINDOW_EDGE), px(metrics::toolbar::HEIGHT - 8.)), entries, cx);
                            }))
                            .child(icon(Icon::Menu, 17., t.col(t.definition.text2))),
                    )
                    .when(shows_column, |lead| lead.child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag)))
                    // The rail has no button; View shows and hides it.
                    .when(self.store.preferences.sidebar_style == crate::rail::SidebarStyle::Hidden, |lead| {
                        let title = if self.is_sidebar_hidden() { "Show Sidebar" } else { "Hide Sidebar" };
                        lead.child(
                            div()
                                .id("toggle-sidebar")
                                .size(px(metrics::control::TOOLBAR))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .cursor_pointer().button_wash(self.hover_color())
                                .bg(t.col(t.definition.quiet_control))
                                .when(!t.definition.is_frost(), |b| b.shadow(card_shadow(t)))
                                .tooltip(crate::tooltip::tooltip(t, format!("{title} (Ctrl+S)")))
                                .on_click(cx.listener(|this, _, window, cx| this.run_command(crate::commands::Command::ToggleSidebar, window, cx)))
                                .child(icon(Icon::Sidebar, 15., t.col(t.definition.text2))),
                        )
                    }),
            );

        let t2 = self.theme;
        let open = matches!(self.popover, Some(crate::home::Popover::Repositories(_)));
        // How far a part's wash is inside the capsule.
        let segment_inset = if t.definition.is_frost() { 3. } else { (metrics::control::TOOLBAR - 22.) / 2. };
        let segment_height = metrics::control::TOOLBAR - 2. * segment_inset;
        let repository = div()
            .id("location-repository")
            .min_w_0()
            .h(px(segment_height))
            .px(px(SEGMENT_PADDING))
            .rounded_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer().row_wash(self.hover_color()).dims()
            .on_click(cx.listener(|this, _, window, cx| this.toggle_repository_popover(window, cx)))
            .child(icon(if self.is_on_home() { Icon::House } else { Icon::Folder }, 15., t2.col(if open { t2.definition.palette.accent } else { t2.definition.text2 })));
        let left = self.location_left.clone();
        let location = div()
            .relative()
            .child(gpui::canvas(move |bounds, _, _| left.set(f32::from(bounds.origin.x)), |_, _, _, _| {}).absolute().inset_0())
            .min_w_0()
            .mr(px(metrics::toolbar::SEARCH_SPACING))
            .h(px(metrics::control::TOOLBAR))
            .px(px(if t.definition.is_frost() { 4. } else { segment_inset }))
            .flex()
            .items_center()
            .rounded_full()
            .bg(t.col(t.definition.quiet_control))
            .when(!t.definition.is_frost(), |b| b.shadow(card_shadow(t)));
        let name_weight = if t.definition.is_frost() { t.definition.quiet_button_weight } else { 700 };
        let location = match snapshot {
            Some(s) => {
                // A rebase detaches HEAD: the branch being rebased is named.
                let rebasing = match &s.in_progress {
                    Some(espalier_git::InProgress::Rebase { branch, .. }) => branch.clone(),
                    _ => None,
                };
                let current = s.status.current_branch.clone();
                let (title, tip) = match (&current, &rebasing) {
                    (Some(name), _) => (name.clone(), name.clone()),
                    (None, Some(name)) => (format!("Rebasing {name}"), format!("Rebasing {name}")),
                    (None, None) => {
                        let tip = s.status.current_tip.as_deref().unwrap_or_default();
                        (format!("On {}", tip.get(..7).unwrap_or(tip)), "Currently on a detached HEAD".into())
                    }
                };
                let is_detached = current.is_none() && rebasing.is_none();
                let color = if is_detached {
                    t.definition.text2
                } else {
                    current.as_deref().and_then(|name| s.branch_color(name)).unwrap_or(t.definition.palette.accent)
                };
                let can_switch = self.can_switch_branches();
                let shows_branches = matches!(self.popover, Some(crate::home::Popover::Branches(_)));
                let menu_reference = current.map(|name| format!("refs/heads/{name}"));
                let branch = div()
                    .id("location-branch")
                    .min_w_0()
                    .h(px(segment_height))
                    .px(px(SEGMENT_PADDING))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(can_switch, |b| {
                        b.cursor_pointer().row_wash(self.hover_color()).dims().on_click(cx.listener(|this, _, window, cx| this.run_command(crate::commands::Command::SwitchBranch, window, cx)))
                    })
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                            if let Some(reference) = &menu_reference {
                                let entries = this.branch_menu(reference);
                                this.open_menu(event.position, entries, cx);
                            }
                        }),
                    )
                    .when(!shows_branches && self.menu.is_none(), |b| b.tooltip(crate::tooltip::tooltip(t, SharedString::from(tip))))
                    .child(icon(if is_detached { Icon::DetachedHead } else { Icon::Branch }, 15., t.col(color)))
                    .child(sans(div().min_w_0().truncate(), t, text_style::BODY, name_weight).child(title))
                    .when(can_switch, |b| b.child(icon(Icon::ChevronDown, 12., t.col(t.definition.text3))));
                location
                    .child(repository.child(sans(div().min_w_0().truncate(), t, text_style::BODY, name_weight).child(self.store.record(&self.repo.path).and_then(|r| r.alias.clone()).unwrap_or_else(|| s.name.clone()))))
                    .child(icon(Icon::ChevronRight, 12., t.col(t.definition.text3)))
                    .child(branch)
            }
            None if self.shown_clone().is_some() => {
                let name = self.shown_clone().map(|c| crate::home::repository_name(&c.request.path)).unwrap_or_default();
                location
                    .child(repository.child(sans(div().min_w_0().truncate(), t, text_style::BODY, name_weight).child(format!("Cloning {name}"))).child(icon(Icon::ChevronDown, 12., t.col(t.definition.text3))))
            }
            None if self.is_on_home() => location
                .child(repository.child(sans(div(), t, text_style::BODY, name_weight).child("Home")).child(icon(Icon::ChevronDown, 12., t.col(t.definition.text3)))),
            None if self.has_repository() => location
                .child(repository.child(sans(div().min_w_0().truncate(), t, text_style::BODY, name_weight).child(self.store.display_name(&self.repo.path))).child(icon(Icon::ChevronDown, 12., t.col(t.definition.text3)))),
            None => location
                .child(repository.child(sans(div(), t, text_style::BODY, name_weight).text_color(t.col(t.definition.text2)).child("Repositories")).child(icon(Icon::ChevronDown, 12., t.col(t.definition.text3)))),
        };
        bar = bar.children(self.home_button(cx)).child(location);

        let drag = || div().flex_1().h_full().window_control_area(WindowControlArea::Drag);
        bar = bar.child(drag());
        if let Some(s) = snapshot.filter(|_| self.is_sidebar_hidden()) {
            bar = bar.child(self.place_switcher(s, cx)).child(drag());
        }

        if self.is_on_home() {
            bar = bar.child(self.jump_field(cx));
        }
        if snapshot.is_some() {
            let search = self.search_box(cx);
            let chip = self.pull_request_chip(cx);
            let has_chip = chip.is_some();
            let is_sidebar_hidden = self.is_sidebar_hidden();
            // The sync button (SyncAction): what it does now, or what's running.
            let action = self.sync_action();
            let tags = self.tags_to_push().len() as u32;
            let (glyph, label, counts) = match &action {
                Some(SyncAction::NoRemote) => (Icon::ArrowUp, "Publish Repository".to_string(), (0, 0)),
                Some(SyncAction::PublishBranch { .. } | SyncAction::DetachedHead) | None => {
                    (Icon::ArrowUp, "Publish Branch".to_string(), (0, 0))
                }
                Some(SyncAction::Push { remote, ahead }) => (Icon::ArrowUp, format!("Push {remote}{}", self.also_pushed_to()), (*ahead + tags, 0)),
                Some(SyncAction::ForcePush { remote, ahead, behind }) => (Icon::ForcePush, format!("Force Push {remote}{}", self.also_pushed_to()), (*ahead + tags, *behind)),
                Some(SyncAction::Pull { remote, ahead, behind }) => (Icon::ArrowDown, self.pull_title(remote), (*ahead + tags, *behind)),
                Some(SyncAction::Fetch { .. }) => (Icon::Fetch, "Fetch".to_string(), (0, 0)),
            };
            let enabled = self.repo.busy.is_none() && !matches!(action, Some(SyncAction::DetachedHead) | None);
            // The prominent capsule standing on its lip, quiet when there's
            // only fetching to do.
            let is_prominent = !matches!(action, Some(SyncAction::Fetch { .. } | SyncAction::DetachedHead) | None);
            let (fill, text) = if is_prominent {
                (t.definition.palette.prominent, t.definition.palette.prominent_text)
            } else {
                (t.definition.quiet_control, t.definition.text)
            };
            let lip = crate::style::lip(t, t.c(fill));
            let mut push = div()
                .id("sync")
                .flex_shrink_0()
                .h(px(metrics::control::TOOLBAR))
                .px(px(16.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_full()
                .bg(t.col(fill))
                .when(is_prominent, |b| b.border_b(px(t.definition.control_lip)).border_color(lip))
                .when(!is_prominent && !t.definition.is_frost(), |b| b.shadow(card_shadow(t)))
                .text_color(t.col(text))
                .when(enabled, |b| b.cursor_pointer().map(|b| if is_prominent { b.filled_wash() } else { b.button_wash(self.hover_color()) }).on_click(cx.listener(|this, _, _, cx| this.run_sync(cx))))
                .when(!enabled && self.toolbar_operation().is_none(), |b| b.opacity(0.45))
                .when(self.menu.is_none(), |b| b.tooltip(crate::tooltip::tooltip(t, SharedString::from(self.sync_detail()))))
                .child(if self.toolbar_operation().is_some() {
                    use gpui::AnimationExt;
                    let turn = gpui::Animation::new(std::time::Duration::from_millis(900)).repeat();
                    icon(Icon::Busy, 15., t.col(text))
                        .with_animation("sync-busy", turn, |glyph, delta| glyph.with_transformation(gpui::Transformation::rotate(gpui::percentage(delta))))
                        .into_any_element()
                } else {
                    let badge = self.fetch_failure().is_some().then(|| div().absolute().top(px(-4.)).right(px(-5.)).child(icon(Icon::StatusWarning, 9., t.col(t.definition.modified))));
                    div().relative().child(icon(glyph, 15., t.col(text))).children(badge).into_any_element()
                })
                .child(crate::motion::rolling("sync-title", label, move |label| sans(div(), &t2, text_style::BODY, t2.definition.prominent_button_weight).child(label.to_string())));
            let count_pill = |name: &'static str, count: String| {
                let count = crate::motion::rolling(name, count, move |count| mono(div(), &t2, 11.0, 600).child(count.to_string()));
                if t.definition.is_frost() {
                    div().opacity(0.9).child(count)
                } else {
                    div().px(px(6.)).rounded_full().bg(hsla(t.c(text).with_alpha(0.22))).child(count)
                }
            };
            // "Fetched 2 minutes ago", beside a button about commits.
            let is_about_commits = matches!(action, Some(SyncAction::Push { .. } | SyncAction::ForcePush { .. } | SyncAction::Pull { .. } | SyncAction::Fetch { .. }));
            let fetched = snapshot.filter(|_| is_about_commits && self.toolbar_operation().is_none()).and_then(|s| last_fetched(&s.git_dir)).map(|seconds| {
                sans(div().flex_shrink_0(), t, 11., 400).mr(px(10.)).text_color(t.col(t.definition.text3)).child(format!("Fetched {}", crate::formatting::relative_time(seconds)))
            });
            // Stop, in the fetch's place, while git hangs.
            let stop = self.repo.offers_stop.then(|| {
                let label = self.repo.busy.clone().unwrap_or_default();
                let mut letters = label.chars();
                let lowered: String = letters.next().into_iter().flat_map(char::to_lowercase).chain(letters).collect();
                div()
                    .id("stop-sync")
                    .flex_shrink_0()
                    .mr(px(10.))
                    .h(px(metrics::control::TOOLBAR))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(t.col(t.definition.quiet_control))
                    .cursor_pointer().button_wash(self.hover_color())
                    .tooltip(crate::tooltip::tooltip(t, SharedString::from(format!("Stop {lowered}"))))
                    .on_click(cx.listener(|this, _, _, cx| this.stop_sync(cx)))
                    .child(div().size(px(9.)).rounded(px(1.5)).bg(t.col(t.definition.text2)))
            });
            // Pull leads with what it brings in.
            let mut pills = [("↑", counts.0), ("↓", counts.1)];
            if matches!(action, Some(SyncAction::Pull { .. })) {
                pills.reverse();
            }
            let has_counts = pills.iter().any(|(_, count)| *count > 0);
            for (arrow, count) in pills.into_iter().filter(|(_, count)| *count > 0) {
                push = push.child(count_pill(arrow, format!("{arrow}{count}")));
            }
            // The split button's other half: a hairline, and its menu.
            if self.toolbar_operation().is_none() && !self.sync_menu().is_empty() {
                let text = t.col(text);
                push = push.pr(px(12.)).child(div().w(px(1.)).h(px(16.)).bg(text.opacity(0.3))).child(
                    div()
                        .id("sync-menu")
                        .py(px(6.))
                        .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                            cx.stop_propagation();
                            // Under the button.
                            let below = px((metrics::toolbar::HEIGHT + metrics::control::TOOLBAR) / 2. + 4.);
                            this.open_menu(gpui::point(event.position().x + px(18.), below), this.sync_menu(), cx);
                        }))
                        .child(icon(Icon::ChevronDown, 11., text)),
                );
            }
            bar = bar
                .children(chip)
                .child(search)
                .child(div().w(px(metrics::toolbar::SEARCH_SPACING)))
                .children(stop)
                // It goes first where the bar is short of room, then the
                // search field narrows; the names come last.
                .children(fetched.filter(|_| !(has_chip || is_sidebar_hidden && has_counts) || self.window_width >= FETCHED_WIDTH))
                .child(push)
                .child(div().w(px(14.)))
                .children(self.place_shows_commits().then(|| {
                    let title = if self.shows_commit_info { "Hide Inspector" } else { "Show Inspector" };
                    div()
                        .id("commit-info-button")
                        .mr(px(12.))
                        .cursor_pointer().icon_wash(self.hover_color())
                        .tooltip(crate::tooltip::tooltip(t, title))
                        .on_click(cx.listener(|this, _, window, cx| this.run_command(crate::commands::Command::ToggleInspector, window, cx)))
                        .child(icon(Icon::Info, 17., t.col(t.definition.text2)))
                }))
                .child(self.more_button(true, cx))
                .child(div().w(px(WINDOW_EDGE)));
        } else if self.is_on_home() {
            bar = bar.child(div().w(px(14.))).child(self.more_button(false, cx)).child(div().w(px(WINDOW_EDGE)));
        }

        bar.children(self.caption_buttons())
    }

    fn more_button(&self, is_repository: bool, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let t = &self.theme;
        div()
            .id("more")
            .flex_shrink_0()
            .cursor_pointer()
            .icon_wash(self.hover_color())
            .when(self.menu.is_none(), |b| b.tooltip(crate::tooltip::tooltip(t, "More")))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                let entries = this.more_menu(is_repository);
                this.open_menu(gpui::point(event.position().x, px(metrics::toolbar::HEIGHT - 8.)), entries, cx);
            }))
            .child(icon(Icon::More, 17., t.col(t.definition.text2)))
    }

    /// Windows' caption buttons, quiet glyphs at the toolbar's end.
    pub(crate) fn caption_buttons(&self) -> [gpui::Stateful<Div>; 3] {
        let t = &self.theme;
        let caption = |glyph: Icon, area: WindowControlArea| {
            div()
                .id(glyph.path())
                .w(px(46.))
                .flex_shrink_0()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.col(t.definition.text2))
                .button_wash(t.col(t.definition.hover))
                .window_control_area(area)
                .child(icon(glyph, if glyph == Icon::Maximize { 12. } else { 15. }, t.col(t.definition.text2)))
        };
        [caption(Icon::Minimize, WindowControlArea::Min), caption(Icon::Maximize, WindowControlArea::Max), caption(Icon::Close, WindowControlArea::Close)]
    }

    fn history_card(&self, s: &RepoSnapshot, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let header = div()
            .h(px(t.definition.pane_header_height()))
            .flex_shrink_0()
            .flex()
            .items_center()
            .px(px(14.))
            .gap(px(10.))
            .child(self.style_segments(cx));
        let header = if self.is_simple() {
            header.children(s.status.current_branch.as_ref().map(|name| self.branch_name_label(name)))
        } else {
            header
            .child(
                // A small quiet capsule (12 in the quiet weight, 26 high)
                // with its chevron at 9 in tertiary text, 6 after the title.
                self.small_button("history-scope", self.store.history_scope.title())
                    .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                        let entries = crate::repo::HistoryScope::ALL
                            .map(|scope| {
                                let checked = scope == this.store.history_scope;
                                crate::menu::MenuEntry::choice(scope.title(), "", checked, crate::menu::MenuAction::SetHistoryScope(scope))
                            })
                            .to_vec();
                        this.open_menu(event.position(), entries, cx);
                    }))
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
                            .child(match s.commits.len() {
                                0 => "No commits".to_string(),
                                1 => "1 commit".to_string(),
                                n => format!("{}{} commits", crate::formatting::count(n), if s.is_complete { "" } else { "+" }),
                            }),
                    ),
            )
        };

        let header = self.branch_header(s, cx).unwrap_or(header);
        let column = if self.is_simple() { metrics::columns::SIMPLE_LIST } else { metrics::columns::GRAPH_LIST };
        let card = self
            .card()
            .flex_basis(px(column.ideal))
            .flex_shrink(1.)
            .min_w(px(column.min))
            .child(header)
            .child(crate::motion::bar("search-status", self.search_status(cx)))
            .child(crate::motion::bar("unreached-banner", self.unreached_banner(cx)));
        if let Some(message) = self.empty_comparison(s) {
            return card.child(message);
        }

        if self.is_simple() {
            let rows = self.repo.simple.commits.len();
            if rows == 0 {
                let note = sans(div().flex_1().flex().items_center().justify_center(), &t, 12., 400).text_color(t.col(t.definition.text3));
                return card.child(note.child("No commits yet"));
            }
            let listed = format!("{:?} {:?}", self.repo.place, self.repo.simple.line.as_ref().map(|l| &l.branch));
            self.follow_rows("simple-history", &listed, self.repo.simple.commits.iter().map(|c| c.sha.as_str()));
            let height = crate::simple::row_height();
            let list = uniform_list(
                "simple-history",
                rows,
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                    this.load_more_near_end(range.end, cx);
                    range
                        .map(|ix| {
                            let row = div().w_full().px(px(8.)).children(this.simple_row(ix, cx)).into_any_element();
                            let sha = this.repo.simple.commits.get(ix).map_or("", |c| c.sha.as_str());
                            this.moving_row("simple-history", sha, ix, height, row)
                        })
                        .collect()
                }),
            )
            .track_scroll(&self.history_scroll)
            .flex_1();
            return card.child(crate::motion::bar("base-banner", self.base_banner(s, cx))).child(self.commit_list(cx).child(list).children(self.reorder_hint()));
        }

        let commits = self.listed_commits(s).to_vec();
        let changed = s.status.files.len();
        // A comparison lists only its commits, without the working copy.
        let first = usize::from(self.listed_comparison().is_none());
        let graph = Rc::new(self.graph_context(s));
        let listed = format!("{:?} {} {:?}", self.repo.place, first, self.store.history_scope.title());
        self.follow_rows("history", &listed, commits.iter().map(|c| c.sha.as_str()));
        // The uncommitted-work row, then a row per commit, as the graph lays
        // them out.
        let list = uniform_list(
            "history",
            commits.len() + first,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                this.load_more_near_end(range.end, cx);
                range
                    .map(|ix| {
                        let row = if ix < first {
                            this.uncommitted_row(changed, &graph, cx)
                        } else {
                            let commit_ix = ix - first;
                            this.commit_row(&commits[commit_ix], commit_ix, this.is_commit_chosen(commit_ix, &commits[commit_ix].sha), &graph, cx)
                        };
                        let row = div().w_full().px(px(8.)).child(row).into_any_element();
                        let Some(commit_ix) = ix.checked_sub(first) else { return row };
                        this.moving_row("history", &commits[commit_ix].sha, commit_ix, history_row_height(&this.theme), row)
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.history_scroll)
        .flex_1();

        card.child(
            self.commit_list(cx)
                .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| this.graph_pointer(Some(event.position), cx)))
                .on_hover(cx.listener(|this, is_over: &bool, _, cx| {
                    if !*is_over {
                        this.graph_pointer(None, cx);
                    }
                }))
                .child(list)
                .children(self.reorder_hint()),
        )
    }

    /// The box the commits' list is in, which takes its keys.
    fn commit_list(&self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        div()
            .id("history-lines")
            .relative()
            .track_focus(&self.lists.commits)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| this.history_key(event, cx)))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
    }

    /// What every row's graph cell shares.
    fn graph_context(&self, s: &RepoSnapshot) -> graph_view::RowContext {
        let head = s.status.current_tip.as_deref();
        let (layout, tracks) = self.listed_comparison().map_or((&s.graph, &s.tracks), |c| (&c.graph, &c.tracks));
        let head_row = head
            .and_then(|h| self.listed_commits(s).iter().position(|c| c.sha == h))
            .map(|i| layout.row_for_commit(i));
        graph_view::RowContext {
            layout: Rc::new(layout.clone()),
            tracks: Rc::new(tracks.clone()),
            geometry: graph_view::Geometry::new(&self.theme, layout.lane_count, history_row_height(&self.theme)),
            head_row,
            has_head: head.is_some(),
            working_copy_is_dirty: !s.status.files.is_empty(),
            hovered: self.graph_hover.shown.0,
            outlined: self.outlined_rows(s),
        }
    }

    /// A row's graph cell, from the card's edge: it starts under the row's
    /// inset, as the Mac's table draws it.
    fn graph_cell(&self, graph: &graph_view::RowContext, index: usize, is_merge: bool, selected: bool, node_opacity: f32) -> Div {
        let t = &self.theme;
        let base = t.c(t.definition.background);
        // The nodes' gaps and holes take the row's own fill.
        let background = if selected { t.c(t.definition.selection).over(base) } else { base };
        div()
            .ml(px(-8.))
            .flex_shrink_0()
            .relative()
            .child(graph_view::graph_cell(t, graph, index, is_merge, background, node_opacity))
            .children(self.graph_tooltips(graph, index))
    }

    /// The working copy's row: "Uncommitted Changes" and how many files
    /// changed, or "No Uncommitted Changes".
    fn uncommitted_row(&self, changed: usize, graph: &graph_view::RowContext, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let title = if changed > 0 { "Uncommitted Changes" } else { "No Uncommitted Changes" };
        let is_selected = self.repo.is_working_copy_selected;
        let row = div()
            .id("uncommitted")
            .h(px(history_row_height(&self.theme)))
            .w_full()
            .flex()
            .items_center()
            .gap(px(metrics::graph::SPACING))
            .rounded(px(t.definition.radii.row))
            .on_click(cx.listener(|this, _, _, cx| this.select_working_copy(cx)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    this.select_working_copy(cx);
                    let entries = this.working_copy_menu();
                    this.open_menu(event.position, entries, cx);
                }),
            )
            .child(self.graph_cell(graph, 0, false, is_selected, if self.repo.search.is_on() { SEARCH_DIMMING } else { 1. }))
            .child(
                sans(div(), t, text_style::BODY, if t.definition.is_frost() { 400 } else { 500 })
                    .text_color(t.col(if changed > 0 { t.definition.text } else { t.definition.text3 }))
                    .child(title),
            );
        let row = if is_selected { row.bg(t.col(t.definition.selection)) } else { row.row_wash(t.col(t.definition.hover)) };
        if changed == 0 {
            return row.into_any_element();
        }
        let detail = format!("{changed} changed file{}", if changed == 1 { "" } else { "s" });
        row.child(if t.definition.is_frost() {
            sans(div(), t, 12., 400).text_color(t.col(t.definition.text3)).child(detail)
        } else {
            self.candy_pill(detail, t.definition.palette.accent, false)
        })
        .into_any_element()
    }

    /// A History commit's right-click menu.
    fn commit_row(&self, c: &Commit, ix: usize, selected: bool, graph: &graph_view::RowContext, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let graph_row = graph.layout.row_for_commit(ix);
        let is_comparing = self.listed_comparison().is_some();
        // What a search doesn't match is dimmed, and its lines aren't.
        let opacity = if self.repo.search.dims(ix) { SEARCH_DIMMING } else { 1. };
        let mut row = div()
            .id(("commit", ix))
            .h(px(history_row_height(&self.theme)))
            .w_full()
            .pr(px(metrics::graph::TRAILING_PADDING))
            .flex()
            .items_center()
            .gap(px(metrics::graph::SPACING))
            .rounded(px(t.definition.radii.row))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if this.click_stub(event.position(), cx) {
                    return;
                }
                this.click_commit(ix, crate::selecting::held(event.modifiers()));
                cx.notify();
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let entries = this.right_click_commit(ix);
                    this.open_menu(event.position, entries, cx);
                }),
            )
            .child(self.graph_cell(graph, graph_row, c.is_merge_commit(), selected, opacity))
            .child(self.avatar(&c.author.name, &c.author.email, history_avatar(&self.theme)).opacity(opacity));
        if selected {
            row = row.bg(t.col(t.definition.selection));
        } else {
            row = row.row_wash(t.col(t.definition.hover));
        }
        // Branch pills, then tags, in at most 60% of the title's line; "+2"
        // counts the ones without room, and shows them.
        let refs = self.repo.snapshot.as_ref().ok().and_then(|s| s.refs.get(&c.sha)).into_iter().flatten();
        let capsules: Vec<Capsule> = refs.map(|r| Capsule::Ref(r.clone())).chain(c.tags.iter().map(|t| Capsule::Tag(t.clone()))).collect();
        if !capsules.is_empty() {
            let widths: Vec<f32> = capsules.iter().map(|c| self.capsule_width(c, cx)).collect();
            let row_width = self.history_scroll.0.borrow().last_item_size.map_or(metrics::columns::GRAPH_LIST.ideal, |s| f32::from(s.item.width));
            let time = self.text_width(&short_time(c.author.seconds), 12., 400, cx);
            let taken = graph.geometry.column_width - 8. + history_avatar(&self.theme) + metrics::graph::SPACING * 3. + metrics::graph::TRAILING_PADDING + time;
            let room = (row_width - taken).max(0.) * REFS_WIDTH_FRACTION;
            let shown = visible_capsules(&widths, room, |n| self.ref_text_width(&format!("+{n}"), cx) + ref_padding(&self.theme) * 2.);
            let mut group = div().flex().flex_shrink_0().opacity(opacity).gap(px(CAPSULE_SPACING)).children(capsules[..shown].iter().map(|c| self.capsule(c)));
            if shown < capsules.len() {
                let rest = capsules[shown..].to_vec();
                group = group.child(
                    ref_type(div(), t)
                        .id(("more-refs", ix))
                        .flex_shrink_0()
                        .h(px(ref_height(&self.theme)))
                        .px(px(ref_padding(&self.theme)))
                        .flex()
                        .items_center()
                        .rounded(px(t.definition.radii.tag.min(ref_height(t) / 2.)))
                        .bg(t.col(t.definition.field))
                        .text_color(t.col(t.definition.text2))
                        .child(format!("+{}", rest.len()))
                        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_menu(event.position(), rest.iter().cloned().map(crate::menu::MenuEntry::Capsule).collect(), cx);
                        })),
                );
            }
            row = row.child(group);
        }
        // Medium titles; bold for HEAD's commit.
        let is_head = Some(graph_row) == graph.head_row;
        let weight = commit_title_weight(t, is_head);
        let summary = sans(div().min_w_0().truncate(), t, text_style::BODY, weight);
        let summary = if c.is_merge_commit() { summary.text_color(t.col(t.definition.text3)) } else { summary };
        // The unpushed arrow: an accent arrow right after the title.
        let unpushed = self.unpushed_tooltip(self.repo.snapshot.as_ref().is_ok_and(|s| s.local_commits.contains(&c.sha)), &c.tags);
        let title = div()
            .flex_1()
            .min_w_0()
            .opacity(opacity)
            .flex()
            .items_center()
            .gap(px(4.))
            .child(summary.child(espalier_core::rich_text::emojified(&c.summary)))
            .children(unpushed.map(|why| self.unpushed_arrow(&c.sha, why)));
        let drag = self.commit_drag(c);
        row.relative()
            .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .child(title)
            .child(sans(div().flex_shrink_0().opacity(opacity), t, 12., 400).text_color(t.col(t.definition.text3)).child(short_time(c.author.seconds)))
            .when(cx.has_active_drag() && !is_comparing, |row| row.child(self.drop_zones(ix, history_row_height(&self.theme), cx)))
            .children(self.insertion_line(ix, graph.layout.rows.len() - usize::from(!is_comparing)))
            .into_any_element()
    }
}

/// A commit title's weight: medium, and bold for HEAD's commit.
pub(crate) fn commit_title_weight(t: &Theme, is_head: bool) -> u16 {
    match (t.definition.is_frost(), is_head) {
        (false, true) => 700,
        (false, false) => 500,
        (true, true) => 600,
        (true, false) => 400,
    }
}

/// When the last fetch was. An empty FETCH_HEAD is one that failed.
pub(crate) fn last_fetched(git_dir: &std::path::Path) -> Option<i64> {
    let file = std::fs::metadata(git_dir.join("FETCH_HEAD")).ok().filter(|m| m.len() > 0)?;
    let since = file.modified().ok()?.duration_since(std::time::SystemTime::UNIX_EPOCH).ok()?;
    i64::try_from(since.as_secs()).ok()
}

/// A pill on a commit's row: a branch, or a tag.
#[derive(Clone)]
pub enum Capsule {
    Ref(crate::repo::RowRef),
    Tag(String),
}

/// How many of the pills of these widths fit in `room`, leaving space for
/// the count of the rest. The first always shows, and never more than
/// three.
fn visible_capsules(widths: &[f32], room: f32, overflow_width: impl Fn(usize) -> f32) -> usize {
    let (mut x, mut shown) = (0., 0);
    for width in widths.iter().take(MAXIMUM_CAPSULES) {
        let rest = widths.len() - shown - 1;
        let reserve = if rest > 0 { overflow_width(rest) + CAPSULE_SPACING } else { 0. };
        if shown > 0 && x + width + reserve > room {
            break;
        }
        x += width + CAPSULE_SPACING;
        shown += 1;
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::visible_capsules;

    #[test]
    fn pills_leave_room_for_the_count_of_the_rest() {
        let plus = |_| 20.;
        assert_eq!(visible_capsules(&[50., 50.], 120., plus), 2);
        // Both would fit alone, but not beside a third's count.
        assert_eq!(visible_capsules(&[50., 50., 50.], 120., plus), 1);
        // The first shows even without room; three is the most.
        assert_eq!(visible_capsules(&[500., 50.], 100., plus), 1);
        assert_eq!(visible_capsules(&[10.; 5], 1000., plus), 3);
    }
}
