// The main window in the floating cards layout (Default's): the toolbar
// and sidebar on the oat backdrop, and History's two panes as cream cards
// floating on it, 10 apart, 4 after the sidebar and 12 from the window's
// edges (Shell/FloatingPanes.swift).

use std::path::PathBuf;
use std::rc::Rc;

use espalier_git::{get_changed_files, SyncAction, Changeset, Commit, DiffSource, GitRuntime};
use espalier_theme::{metrics, orchard, text_style, Dynamic, Theme};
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
const PANE_HEADER_HEIGHT: f32 = 46.0;
const HISTORY_ROW_HEIGHT: f32 = 42.0;
const HISTORY_AVATAR: f32 = 22.0;
/// Default's ref tags are pills (Metrics.Pill when not mono).
const REF_CAPSULE_HEIGHT: f32 = 20.0;
/// The pills' share of the title's line.
const REFS_WIDTH_FRACTION: f32 = 0.6;
/// Between a row's pills.
const CAPSULE_SPACING: f32 = 4.;
const MAXIMUM_CAPSULES: usize = 3;
const REF_CAPSULE_PADDING: f32 = 8.0;
const REF_CAPSULE_SYMBOL: f32 = 9.0;
/// A remote branch's pill is a fainter tint (RefCapsuleStyle.remoteTintScale).
const REMOTE_TINT_SCALE: f32 = 0.6;
/// The unpushed arrow after a commit's title (Metrics.CommitRow).
const UNPUSHED_GLYPH_SIZE: f32 = 10.0;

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
}

pub struct MainWindow {
    pub(crate) theme: Theme,
    /// Windows' own appearance, light or dark.
    pub(crate) system_appearance: espalier_theme::Appearance,
    /// The Settings window, once it has opened.
    pub(crate) settings_window: Option<gpui::WindowHandle<crate::settings::SettingsWindow>>,
    pub(crate) runtime: Option<GitRuntime>,
    pub(crate) path: PathBuf,
    pub(crate) snapshot: Result<Rc<RepoSnapshot>, String>,
    pub(crate) place: Place,
    pub(crate) changes: ChangesState,
    /// A field to focus at the next draw.
    pub(crate) pending_focus: Option<FocusHandle>,
    pub(crate) selected_commit: Option<usize>,
    /// The selected commit's files, and the selected file's diff.
    pub(crate) changeset: Option<Result<Rc<Changeset>, String>>,
    pub(crate) selected_file: Option<usize>,
    pub(crate) diff: crate::diff_view::DiffPane,
    /// The width of a character of the diff's code.
    pub(crate) code_width: f32,
    /// The branch or sync operation running, as the toolbar names it.
    pub(crate) busy: Option<String>,
    /// What the last operation needs to tell.
    pub(crate) notice: Option<crate::branches::Notice>,
    /// The toast showing: its message, once its timer is running.
    pub(crate) toast_shown: Option<String>,
    pub(crate) conflicts: crate::conflicts::ConflictState,
    pub(crate) stash: crate::stashes::StashView,
    pub(crate) branch: crate::branch_place::BranchState,
    /// Where the current branch was before a rewrite that's running.
    pub(crate) rewrite: Option<crate::worktrees::RewriteStart>,
    /// The worktree to show, and the branch to check out, once the running
    /// operation is done.
    pub(crate) next_worktree: Option<std::path::PathBuf>,
    pub(crate) next_checkout: Option<String>,
    /// How many commits History loads.
    pub(crate) history_limit: usize,
    /// The sidebar's filter field.
    pub(crate) sidebar_filter: gpui::Entity<crate::text_field::TextField>,
    pub(crate) history_scroll: gpui::UniformListScrollHandle,
    pub(crate) sheet: Option<crate::branches::Sheet>,
    pub(crate) popover: Option<crate::home::Popover>,
    pub(crate) menu: Option<crate::menu::ContextMenu>,
    /// A commit message to put in the composer at the next draw.
    pub(crate) pending_message: Option<String>,
    /// The repositories added and the app's other saved state.
    pub(crate) store: crate::store::Store,
}

/// Where popovers under the location control start.
pub(crate) fn popover_left() -> f32 {
    metrics::columns::SIDEBAR.ideal
}

impl MainWindow {
    pub fn new(runtime: Option<GitRuntime>, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = crate::store::Store::load();
        let system_appearance = crate::preferences::appearance_of(window.appearance());
        let theme = store.preferences.theme(system_appearance);
        crate::formatting::set_current(store.preferences.formatting());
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
        let changes = ChangesState::new(&theme, cx);
        // Coming back to the window picks up what changed meanwhile.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.reload();
                cx.notify();
            }
        })
        .detach();
        let sidebar_filter = cx.new(|cx| crate::text_field::TextField::new(cx, "Filter", false, crate::text_field::FieldLook::body(&theme)));
        cx.subscribe(&sidebar_filter, |_, _, _, cx| cx.notify()).detach();
        let missing_git = runtime.is_none();
        let mut this = Self {
            theme,
            system_appearance,
            settings_window: None,
            runtime,
            path: PathBuf::new(),
            snapshot: Err(String::new()),
            place: Place::History,
            changes,
            pending_focus: None,
            selected_commit: None,
            changeset: None,
            selected_file: None,
            diff: Default::default(),
            code_width: 7.,
            busy: None,
            notice: None,
            toast_shown: None,
            sheet: None,
            popover: None,
            menu: None,
            conflicts: Default::default(),
            stash: Default::default(),
            branch: Default::default(),
            rewrite: None,
            next_worktree: None,
            next_checkout: None,
            history_limit: crate::repo::HISTORY_PAGE,
            sidebar_filter,
            history_scroll: gpui::UniformListScrollHandle::new(),
            pending_message: None,
            store,
        };
        if missing_git {
            this.notice = Some(crate::branches::Notice { message: "Espalier couldn't find its copy of Git.".into(), is_error: true });
        }
        // The folder it was started with, else the repository open last.
        let start = path.or_else(|| this.store.selected.clone().filter(|p| p.exists()));
        if let Some(start) = start {
            this.open_repository(&start, cx);
        }
        this
    }

    /// Reads the repository again: History keeps its selected commit where
    /// it still exists, Changes its chosen files and lines.
    pub(crate) fn reload(&mut self) {
        let Some(runtime) = &self.runtime else { return };
        if self.path.as_os_str().is_empty() {
            return;
        }
        let selected_sha = self
            .snapshot
            .as_ref()
            .ok()
            .and_then(|s| self.selected_commit.and_then(|i| self.listed_commits(s).get(i)).map(|c| c.sha.clone()));
        let fresh = RepoSnapshot::load(runtime, &self.path, &self.theme.definition, self.store.history_scope, self.history_limit).map_err(|e| e.to_string());
        let unchanged = matches!((&fresh, &self.snapshot), (Ok(new), Ok(old)) if new.status == old.status && new.revisions == old.revisions && new.commits.len() == old.commits.len() && new.line_counts == old.line_counts);
        self.snapshot = fresh.map(Rc::new);
        self.reconcile_branch();
        if !unchanged {
            let ix = self
                .snapshot
                .as_ref()
                .ok()
                .and_then(|s| selected_sha.and_then(|sha| self.listed_commits(s).iter().position(|c| c.sha == sha)))
                .unwrap_or(0);
            if self.snapshot.as_ref().is_ok_and(|s| !self.listed_commits(s).is_empty()) {
                self.select_commit(ix);
            }
        }
        self.reconcile_conflicts();
        self.reconcile_changes();
        self.reconcile_stash();
    }

    /// Selects a commit, loads its files, and selects its first.
    pub(crate) fn select_commit(&mut self, ix: usize) {
        self.selected_commit = Some(ix);
        self.changeset = None;
        self.selected_file = None;
        self.diff.clear();
        let (Ok(snapshot), Some(runtime)) = (&self.snapshot, &self.runtime) else { return };
        let Some(commit) = self.listed_commits(snapshot).get(ix) else { return };
        let changeset = get_changed_files(runtime, &self.path, &commit.sha).map(Rc::new).map_err(|e| e.to_string());
        let has_files = changeset.as_ref().is_ok_and(|c| !c.files.is_empty());
        self.changeset = Some(changeset);
        if has_files {
            self.select_file(0);
        }
    }

    /// Selects a file of the selected commit and loads its diff.
    pub(crate) fn select_file(&mut self, ix: usize) {
        self.selected_file = Some(ix);
        let (Ok(snapshot), Some(Ok(changeset)), Some(commit_ix)) = (&self.snapshot, &self.changeset, self.selected_commit)
        else {
            return;
        };
        let (Some(commit), Some(file)) = (self.listed_commits(snapshot).get(commit_ix), changeset.files.get(ix)) else { return };
        let source = DiffSource::Commit { sha: commit.sha.clone(), file: file.clone() };
        self.load_diff(DiffPlace::History, source);
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(handle) = self.pending_focus.take() {
            window.focus(&handle, cx);
        }
        if let Some(message) = self.pending_message.take() {
            self.set_message(&message, cx);
        }
        self.check_merge(cx);
        self.measure_code(window);
        self.read_diffs(cx);
        let t = self.theme;
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.col(t.definition.backdrop))
            .text_color(t.col(t.definition.text));
        let root = sans(root, &t, text_style::BODY, 400);

        let root = root
            .id("main")
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                let paths: Vec<PathBuf> = paths.paths().to_vec();
                this.add_paths(&paths, cx);
            }));
        let snapshot = match &self.snapshot {
            Ok(s) => s.clone(),
            Err(message) => {
                let body = if self.has_repository() {
                    div().flex_1().flex().items_center().justify_center().child(message.clone()).into_any_element()
                } else {
                    self.get_started(cx).into_any_element()
                };
                let toast = self.toast_layer(cx);
                let alert = self.alert_layer(cx);
                let popover = self.popover_layer(cx);
                let sheet = self.sheet_layer(cx);
                let menu = self.menu_layer(window, cx);
                return root
                    .relative()
                    .child(self.toolbar(None, cx))
                    .child(body)
                    .children(toast)
                    .children(popover)
                    .children(sheet)
                    .children(alert)
                    .children(menu);
            }
        };

        let content = match &self.place {
            Place::Stash(sha) => self.stash_place(&snapshot, sha, cx),
            Place::Changes => self.changes_place(window, cx),
            Place::History | Place::Tag(_) | Place::Branch(_) => div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .gap(px(CARD_GAP))
                        .pl(px(AFTER_SIDEBAR))
                        .pr(px(WINDOW_EDGE))
                        .pb(px(WINDOW_EDGE))
                        .child(self.history_card(&snapshot, cx))
                        .child(self.detail_card(&snapshot, cx)),
        };
        let toast = self.toast_layer(cx);
        let alert = self.alert_layer(cx);
        let popover = self.popover_layer(cx);
        let sheet = self.sheet_layer(cx);
        let menu = self.menu_layer(window, cx);
        root.relative()
            .child(self.toolbar(Some(&snapshot), cx))
            // Without the sidebar the cards keep the window's edge.
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .map(|row| if self.store.sidebar_hidden { row.pl(px(WINDOW_EDGE - AFTER_SIDEBAR)) } else { row.child(self.sidebar(&snapshot, cx)) })
                    .child(content),
            )
            .children(toast)
            .children(popover)
            .children(sheet)
            .children(alert)
            .children(menu)
    }
}

// MARK: - Pieces

impl MainWindow {
    /// A cream card floating on the backdrop.
    pub(crate) fn card(&self) -> Div {
        let t = &self.theme;
        div()
            .bg(t.col(t.definition.background))
            .rounded(px(t.definition.radii.card))
            .shadow(card_shadow(t))
            .overflow_hidden()
            .flex()
            .flex_col()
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
        let pill = div()
            .flex_shrink_0()
            .h(px(REF_CAPSULE_HEIGHT))
            .px(px(REF_CAPSULE_PADDING))
            .flex()
            .items_center()
            .rounded_full()
            .gap(px(3.))
            .bg(fill)
            .text_color(text)
            .children(glyph.map(|g| icon(g, REF_CAPSULE_SYMBOL, text)))
            .child(label.into());
        // Typography.namePill: the sans at the subheadline size, bold.
        sans(pill, t, 11.0, 700)
    }

    pub(crate) fn capsule(&self, capsule: &Capsule) -> Div {
        match capsule {
            Capsule::Ref(r) => self.ref_pill(r),
            Capsule::Tag(name) => self.candy_pill_with(Some(Icon::Tag), name.clone(), orchard::HONEY, false),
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

    /// How wide a pill draws.
    fn capsule_width(&self, capsule: &Capsule, cx: &gpui::App) -> f32 {
        let text = |s: &str| self.text_width(s, 11., 700, cx);
        let symbol = REF_CAPSULE_SYMBOL + 3.;
        REF_CAPSULE_PADDING * 2.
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
            RefKind::Remote => {
                let (l, d) = t.definition.ref_tag_alpha;
                (t.col(r.color.at_alpha(l * REMOTE_TINT_SCALE, d * REMOTE_TINT_SCALE)), hsla(t.ref_tag_text(r.color)))
            }
        };
        let mut pill = div()
            .flex_shrink_0()
            .h(px(REF_CAPSULE_HEIGHT))
            .px(px(REF_CAPSULE_PADDING))
            .flex()
            .items_center()
            .rounded_full()
            .gap(px(3.))
            .bg(fill)
            .text_color(text);
        if r.kind == RefKind::Remote {
            pill = pill.child(icon(Icon::Remotes, REF_CAPSULE_SYMBOL, text));
        }
        pill = pill.child(r.name.clone());
        if let Some(remote) = &r.remote {
            let secondary = text.opacity(if r.kind == RefKind::Current { 0.75 } else { 0.7 });
            pill = pill.child(div().text_color(secondary).child("│")).child(div().text_color(secondary).child(remote.clone()));
        }
        sans(pill, t, 11.0, 700)
    }

    /// The round monogram standing in for an author's avatar, in a tone
    /// chosen by their email.
    pub(crate) fn avatar(&self, name: &str, email: &str, size: f32) -> Div {
        let t = &self.theme;
        // A monogram: the initials in white on the person's color, at 0.42 of
        // the size for two letters and 0.5 for one, medium.
        let tone = espalier_theme::monogram::color(name, email);
        let initials = espalier_theme::monogram::initials(name, email);
        let scale = if initials.chars().count() > 1 { 0.42 } else { 0.5 };
        let el = div()
            .flex_shrink_0()
            .size(px(size))
            .rounded_full()
            .bg(t.col(tone))
            .flex()
            .items_center()
            .justify_center()
            .text_color(gpui::white())
            .child(initials);
        sans(el, t, size * scale / t.definition.fonts.text_scale, 500)
    }

    fn toolbar(&self, snapshot: Option<&RepoSnapshot>, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let mut bar = div()
            .h(px(metrics::toolbar::HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .pl(px(WINDOW_EDGE))
            .child(
                // The sidebar's width, where the Mac's window buttons sit.
                div()
                    .w(px(metrics::columns::SIDEBAR.ideal - WINDOW_EDGE))
                    .flex_shrink_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .pr(px(14.))
                    .child(
                        div()
                            .id("app-menu")
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(t.col(t.definition.hover)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let entries = this.app_menu();
                                this.open_menu(gpui::point(px(WINDOW_EDGE), px(metrics::toolbar::HEIGHT - 8.)), entries, cx);
                            }))
                            .child(icon(Icon::Menu, 17., t.col(t.definition.text2))),
                    )
                    .child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag))
                    .child(
                        div()
                            .id("toggle-sidebar")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| this.run_command(crate::commands::Command::ToggleSidebar, window, cx)))
                            .child(icon(Icon::Sidebar, 17., t.col(t.definition.text3))),
                    ),
            );

        let t2 = self.theme;
        let open = self.popover.is_some();
        let repository = div()
            .id("location-repository")
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.toggle_repository_popover(window, cx)))
            .child(icon(Icon::Folder, 15., t2.col(if open { t2.definition.palette.accent } else { t2.definition.text2 })));
        let location = div()
            .min_w_0()
            .mr(px(metrics::toolbar::SEARCH_SPACING))
            .h(px(metrics::control::TOOLBAR))
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded_full()
            .bg(t.col(t.definition.quiet_control))
            .shadow(card_shadow(t));
        let location = match snapshot {
            Some(s) => {
                // A rebase detaches HEAD: the branch being rebased is named.
                let rebasing = match &s.in_progress {
                    Some(espalier_git::InProgress::Rebase { branch, .. }) => branch.clone(),
                    _ => None,
                };
                let branch = s.status.current_branch.clone().or(rebasing).unwrap_or_else(|| "Detached HEAD".into());
                location
                    .child(repository.child(sans(div().min_w_0().truncate(), t, text_style::BODY, 700).child(s.name.clone())))
                    .child(icon(Icon::ChevronRight, 12., t.col(t.definition.text3)))
                    .child(icon(Icon::Branch, 15., t.col(t.definition.palette.accent)))
                    .child(sans(div().min_w_0().truncate(), t, text_style::BODY, 700).child(branch))
                    .child(icon(Icon::ChevronDown, 12., t.col(t.definition.text3)))
            }
            None => location
                .child(repository.child(sans(div(), t, text_style::BODY, 700).text_color(t.col(t.definition.text2)).child("Repositories")))
                .child(icon(Icon::ChevronDown, 12., t.col(t.definition.text3))),
        };
        bar = bar.child(location);

        bar = bar.child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag));

        if snapshot.is_some() {
            let search = div()
                .flex_shrink_0()
                .w(px(metrics::toolbar::SEARCH_WIDTH))
                .h(px(metrics::control::TOOLBAR))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded_full()
                .bg(t.col(t.definition.quiet_control))
                .gap(px(8.))
                .shadow(card_shadow(t))
                .text_color(t.col(t.definition.text3))
                .child(icon(Icon::Search, 14., t.col(t.definition.text3)))
                .child("Search Commits");
            // The sync button (SyncAction): what it does now, or what's running.
            let action = self.sync_action();
            let (glyph, label, counts) = match &action {
                Some(SyncAction::PublishBranch { .. } | SyncAction::DetachedHead | SyncAction::NoRemote) | None => {
                    (Icon::ArrowUp, "Publish Branch".to_string(), (0, 0))
                }
                Some(SyncAction::Push { remote, ahead }) => (Icon::ArrowUp, format!("Push {remote}"), (*ahead, 0)),
                Some(SyncAction::ForcePush { remote, ahead, behind }) => (Icon::ForcePush, format!("Force Push {remote}"), (*ahead, *behind)),
                Some(SyncAction::Pull { remote, ahead, behind }) => (Icon::ArrowDown, format!("Pull {remote}"), (*ahead, *behind)),
                Some(SyncAction::Fetch { .. }) => (Icon::Fetch, "Fetch".to_string(), (0, 0)),
            };
            let enabled = self.busy.is_none() && !matches!(action, Some(SyncAction::DetachedHead | SyncAction::NoRemote) | None);
            // The prominent capsule standing on its lip, quiet when there's
            // only fetching to do.
            let is_prominent = !matches!(action, Some(SyncAction::Fetch { .. } | SyncAction::DetachedHead) | None);
            let (fill, text) = if is_prominent {
                (t.definition.palette.prominent, t.definition.palette.prominent_text)
            } else {
                (t.definition.quiet_control, t.definition.text)
            };
            let lip = t.c(fill).blended(0.25, espalier_theme::Color::BLACK);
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
                .when(is_prominent, |b| b.border_b(px(t.definition.control_lip)).border_color(hsla(lip)))
                .when(!is_prominent, |b| b.shadow(card_shadow(t)))
                .text_color(t.col(text))
                .when(enabled, |b| b.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.run_sync(cx))))
                .when(!enabled && self.busy.is_none(), |b| b.opacity(0.45))
                .child(if self.busy.is_some() {
                    use gpui::AnimationExt;
                    let turn = gpui::Animation::new(std::time::Duration::from_millis(900)).repeat();
                    icon(Icon::Busy, 15., t.col(text))
                        .with_animation("sync-busy", turn, |glyph, delta| glyph.with_transformation(gpui::Transformation::rotate(gpui::percentage(delta))))
                        .into_any_element()
                } else {
                    icon(glyph, 15., t.col(text)).into_any_element()
                })
                .child(sans(div(), t, text_style::BODY, t.definition.prominent_button_weight).child(label));
            let count_pill = |count: String| {
                mono(div(), t, 11.0, 600)
                    .px(px(6.))
                    .rounded_full()
                    .bg(hsla(t.c(text).with_alpha(0.22)))
                    .child(count)
            };
            // Pull leads with what it brings in.
            let mut pills = [("↑", counts.0), ("↓", counts.1)];
            if matches!(action, Some(SyncAction::Pull { .. })) {
                pills.reverse();
            }
            for (arrow, count) in pills.into_iter().filter(|(_, count)| *count > 0) {
                push = push.child(count_pill(format!("{arrow}{count}")));
            }
            // The split button's other half: a hairline, and its menu.
            if self.busy.is_none() && !self.sync_menu().is_empty() {
                let text = t.col(text);
                push = push.pr(px(12.)).child(div().w(px(1.)).h(px(16.)).bg(text.opacity(0.3))).child(
                    div()
                        .id("sync-menu")
                        .py(px(6.))
                        .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_menu(event.position(), this.sync_menu(), cx);
                        }))
                        .child(icon(Icon::ChevronDown, 11., text)),
                );
            }
            bar = bar
                .child(search)
                .child(div().w(px(metrics::toolbar::SEARCH_SPACING)))
                .child(push)
                .child(div().w(px(14.)))
                .child(icon(Icon::Info, 17., t.col(t.definition.text2)))
                .child(div().w(px(12.)))
                .child(icon(Icon::More, 17., t.col(t.definition.text2)))
                .child(div().w(px(WINDOW_EDGE)));
        }

        // Windows' caption buttons, quiet glyphs at the toolbar's end.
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
                .hover(|s| s.bg(t.col(t.definition.hover)))
                .window_control_area(area)
                .child(icon(glyph, if glyph == Icon::Maximize { 12. } else { 15. }, t.col(t.definition.text2)))
        };
        bar.child(caption(Icon::Minimize, WindowControlArea::Min))
            .child(caption(Icon::Maximize, WindowControlArea::Max))
            .child(caption(Icon::Close, WindowControlArea::Close))
    }

    fn history_card(&self, s: &RepoSnapshot, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let header = div()
            .h(px(PANE_HEADER_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .px(px(14.))
            .gap(px(10.))
            .child(
                // The Simple and Graph segments, Graph chosen.
                div()
                    .h(px(metrics::control::REGULAR))
                    .p(px(2.))
                    .flex()
                    .rounded_full()
                    .bg(t.col(t.definition.field))
                    .child(
                        sans(div(), &t, text_style::BODY, 600)
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_color(t.col(t.definition.text2))
                            .child(icon(Icon::SimpleList, 13., t.col(t.definition.text2)))
                            .child("Simple"),
                    )
                    .child(
                        sans(div(), &t, text_style::BODY, 600)
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon(Icon::Graph, 13., t.col(t.definition.text)))
                            .rounded_full()
                            .bg(t.col(t.definition.segment_selection))
                            .shadow(card_shadow(&t))
                            .child("Graph"),
                    ),
            )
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
            );

        let header = self.branch_header(s, cx).unwrap_or(header);
        let card = self
            .card()
            .flex_basis(px(metrics::columns::GRAPH_LIST.ideal))
            .flex_shrink(1.)
            .min_w(px(metrics::columns::GRAPH_LIST.min))
            .child(header)
            .children(self.unreached_banner(cx));
        if let Some(message) = self.empty_comparison(s) {
            return card.child(message);
        }

        let commits = self.listed_commits(s).to_vec();
        let changed = s.status.files.len();
        let selected = self.selected_commit;
        // A comparison lists only its commits, without the working copy.
        let first = usize::from(self.listed_comparison().is_none());
        let graph = Rc::new(self.graph_context(s));
        // The uncommitted-work row, then a row per commit, as the graph lays
        // them out.
        let list = uniform_list(
            "history",
            commits.len() + first,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|ix| {
                        let row = if ix < first {
                            this.uncommitted_row(changed, &graph)
                        } else {
                            let commit_ix = ix - first;
                            this.commit_row(&commits[commit_ix], commit_ix, selected == Some(commit_ix), &graph, cx)
                        };
                        div().w_full().px(px(8.)).child(row).into_any_element()
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.history_scroll)
        .flex_1();

        card.child(list)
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
            geometry: graph_view::Geometry::new(&self.theme, layout.lane_count, HISTORY_ROW_HEIGHT),
            head_row,
            has_head: head.is_some(),
            working_copy_is_dirty: !s.status.files.is_empty(),
        }
    }

    /// A row's graph cell, from the card's edge: it starts under the row's
    /// inset, as the Mac's table draws it.
    fn graph_cell(&self, graph: &graph_view::RowContext, index: usize, is_merge: bool, selected: bool) -> Div {
        let t = &self.theme;
        let base = t.c(t.definition.background);
        // The nodes' gaps and holes take the row's own fill.
        let background = if selected { t.c(t.definition.selection).over(base) } else { base };
        div().ml(px(-8.)).flex_shrink_0().child(graph_view::graph_cell(t, graph, index, is_merge, background))
    }

    /// The working copy's row: "Uncommitted Changes" and how many files
    /// changed, or "No Uncommitted Changes".
    fn uncommitted_row(&self, changed: usize, graph: &graph_view::RowContext) -> AnyElement {
        let t = &self.theme;
        let title = if changed > 0 { "Uncommitted Changes" } else { "No Uncommitted Changes" };
        let row = div()
            .id("uncommitted")
            .h(px(HISTORY_ROW_HEIGHT))
            .w_full()
            .flex()
            .items_center()
            .gap(px(metrics::graph::SPACING))
            .child(self.graph_cell(graph, 0, false, false))
            .child(sans(div(), t, text_style::BODY, 500).child(title));
        if changed == 0 {
            return row.into_any_element();
        }
        row.child(self.candy_pill(
            format!("{changed} changed file{}", if changed == 1 { "" } else { "s" }),
            t.definition.palette.accent,
            false,
        ))
        .into_any_element()
    }

    /// A History commit's right-click menu.
    fn commit_row(&self, c: &Commit, ix: usize, selected: bool, graph: &graph_view::RowContext, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let graph_row = graph.layout.row_for_commit(ix);
        let is_comparing = self.listed_comparison().is_some();
        let mut row = div()
            .id(("commit", ix))
            .h(px(HISTORY_ROW_HEIGHT))
            .w_full()
            .pr(px(metrics::graph::TRAILING_PADDING))
            .flex()
            .items_center()
            .gap(px(metrics::graph::SPACING))
            .rounded(px(t.definition.radii.row))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.selected_commit != Some(ix) {
                    this.select_commit(ix);
                }
                cx.notify();
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    if this.selected_commit != Some(ix) {
                        this.select_commit(ix);
                    }
                    let entries = this.commit_menu(ix);
                    this.open_menu(event.position, entries, cx);
                }),
            )
            .child(self.graph_cell(graph, graph_row, c.is_merge_commit(), selected))
            .child(self.avatar(&c.author.name, &c.author.email, HISTORY_AVATAR));
        if selected {
            row = row.bg(t.col(t.definition.selection));
        } else {
            row = row.hover(|s| s.bg(t.col(t.definition.hover)));
        }
        // Branch pills, then tags, in at most 60% of the title's line; "+2"
        // counts the ones without room, and shows them.
        let refs = self.snapshot.as_ref().ok().and_then(|s| s.refs.get(&c.sha)).into_iter().flatten();
        let capsules: Vec<Capsule> = refs.map(|r| Capsule::Ref(r.clone())).chain(c.tags.iter().map(|t| Capsule::Tag(t.clone()))).collect();
        if !capsules.is_empty() {
            let widths: Vec<f32> = capsules.iter().map(|c| self.capsule_width(c, cx)).collect();
            let row_width = self.history_scroll.0.borrow().last_item_size.map_or(metrics::columns::GRAPH_LIST.ideal, |s| f32::from(s.item.width));
            let time = self.text_width(&short_time(c.author.seconds), 13., 400, cx);
            let taken = graph.geometry.column_width - 8. + HISTORY_AVATAR + metrics::graph::SPACING * 3. + metrics::graph::TRAILING_PADDING + time;
            let room = (row_width - taken).max(0.) * REFS_WIDTH_FRACTION;
            let shown = visible_capsules(&widths, room, |n| self.text_width(&format!("+{n}"), 11., 700, cx) + REF_CAPSULE_PADDING * 2.);
            let mut group = div().flex().flex_shrink_0().gap(px(CAPSULE_SPACING)).children(capsules[..shown].iter().map(|c| self.capsule(c)));
            if shown < capsules.len() {
                let rest = capsules[shown..].to_vec();
                group = group.child(
                    sans(div(), t, 11., 700)
                        .id(("more-refs", ix))
                        .flex_shrink_0()
                        .h(px(REF_CAPSULE_HEIGHT))
                        .px(px(REF_CAPSULE_PADDING))
                        .flex()
                        .items_center()
                        .rounded_full()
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
        let weight = if Some(graph_row) == graph.head_row { 700 } else { 500 };
        let summary = sans(div().min_w_0().truncate(), t, text_style::BODY, weight);
        let summary = if c.is_merge_commit() { summary.text_color(t.col(t.definition.text2)) } else { summary };
        // The unpushed arrow: an accent arrow right after the title.
        let is_unpushed = self.snapshot.as_ref().is_ok_and(|s| s.local_commits.contains(&c.sha));
        let title = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(summary.child(c.summary.clone()))
            .children(is_unpushed.then(|| div().flex_shrink_0().child(icon(Icon::ArrowUp, UNPUSHED_GLYPH_SIZE, t.col(t.definition.palette.accent)))));
        let drag = crate::commits::CommitDrag { sha: c.sha.clone(), summary: c.summary.clone().into() };
        row.relative()
            .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .child(title)
            .child(div().flex_shrink_0().text_color(t.col(t.definition.text3)).child(short_time(c.author.seconds)))
            .when(cx.has_active_drag() && !is_comparing, |row| row.child(self.drop_zones(ix, HISTORY_ROW_HEIGHT, cx)))
            .into_any_element()
    }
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
