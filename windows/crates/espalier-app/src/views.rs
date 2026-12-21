// The main window in the floating cards layout (Default's): the toolbar
// and sidebar on the oat backdrop, and History's two panes as cream cards
// floating on it, 10 apart, 4 after the sidebar and 12 from the window's
// edges (Shell/FloatingPanes.swift).

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use espalier_git::{get_changed_files, SyncAction, get_commit_diff, Changeset, Commit, FileDiff, GitRuntime};
use espalier_theme::{metrics, orchard, text_style, Dynamic, Theme};
use gpui::{
    div, prelude::*, px, uniform_list, AnyElement, Context, Div, FocusHandle, SharedString, Window,
    WindowControlArea,
};

use crate::changes::ChangesState;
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
const REF_CAPSULE_PADDING: f32 = 8.0;
const REF_CAPSULE_SYMBOL: f32 = 9.0;
/// A remote branch's pill is a fainter tint (RefCapsuleStyle.remoteTintScale).
const REMOTE_TINT_SCALE: f32 = 0.6;
/// The unpushed arrow after a commit's title (Metrics.CommitRow).
const UNPUSHED_GLYPH_SIZE: f32 = 10.0;

/// The place the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Changes,
    History,
}

pub struct MainWindow {
    pub(crate) theme: Theme,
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
    pub(crate) diff: Option<Result<Rc<FileDiff>, String>>,
    /// The branch or sync operation running, as the toolbar names it.
    pub(crate) busy: Option<String>,
    /// What the last operation needs to tell.
    pub(crate) notice: Option<crate::branches::Notice>,
    pub(crate) conflicts: crate::conflicts::ConflictState,
    pub(crate) sheet: Option<crate::branches::Sheet>,
    pub(crate) popover: Option<crate::home::Popover>,
    pub(crate) menu: Option<crate::menu::ContextMenu>,
    /// A commit message to put in the composer at the next draw.
    pub(crate) pending_message: Option<String>,
    /// The repositories added and the app's other saved state.
    pub(crate) store: crate::store::Store,
}

gpui::actions!(espalier, [CloneRepository, CreateRepository, AddRepository]);

/// The app's own shortcuts, as its Get Started list shows them.
pub fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([
        gpui::KeyBinding::new("ctrl-shift-o", CloneRepository, None),
        gpui::KeyBinding::new("ctrl-n", CreateRepository, None),
        gpui::KeyBinding::new("ctrl-o", AddRepository, None),
    ]);
}

/// Where popovers under the location control start.
pub(crate) fn popover_left() -> f32 {
    metrics::columns::SIDEBAR.ideal
}

impl MainWindow {
    pub fn new(theme: Theme, runtime: Option<GitRuntime>, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let changes = ChangesState::new(&theme, cx);
        // Coming back to the window picks up what changed meanwhile.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.reload();
                cx.notify();
            }
        })
        .detach();
        let missing_git = runtime.is_none();
        let mut this = Self {
            theme,
            runtime,
            path: PathBuf::new(),
            snapshot: Err(String::new()),
            place: Place::History,
            changes,
            pending_focus: None,
            selected_commit: None,
            changeset: None,
            selected_file: None,
            diff: None,
            busy: None,
            notice: None,
            sheet: None,
            popover: None,
            menu: None,
            conflicts: Default::default(),
            pending_message: None,
            store: crate::store::Store::load(),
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
            .and_then(|s| self.selected_commit.and_then(|i| s.commits.get(i)).map(|c| c.sha.clone()));
        let fresh = RepoSnapshot::load(runtime, &self.path, &self.theme.definition).map_err(|e| e.to_string());
        let unchanged = matches!((&fresh, &self.snapshot), (Ok(new), Ok(old)) if new.status == old.status && new.commits.first().map(|c| &c.sha) == old.commits.first().map(|c| &c.sha) && new.line_counts == old.line_counts);
        self.snapshot = fresh.map(Rc::new);
        if !unchanged {
            let ix = self
                .snapshot
                .as_ref()
                .ok()
                .and_then(|s| selected_sha.and_then(|sha| s.commits.iter().position(|c| c.sha == sha)))
                .unwrap_or(0);
            if self.snapshot.as_ref().is_ok_and(|s| !s.commits.is_empty()) {
                self.select_commit(ix);
            }
        }
        self.reconcile_conflicts();
        self.reconcile_changes();
    }

    /// Selects a commit, loads its files, and selects its first.
    pub(crate) fn select_commit(&mut self, ix: usize) {
        self.selected_commit = Some(ix);
        self.changeset = None;
        self.selected_file = None;
        self.diff = None;
        let (Ok(snapshot), Some(runtime)) = (&self.snapshot, &self.runtime) else { return };
        let Some(commit) = snapshot.commits.get(ix) else { return };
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
        let (Ok(snapshot), Some(runtime), Some(Ok(changeset)), Some(commit_ix)) =
            (&self.snapshot, &self.runtime, &self.changeset, self.selected_commit)
        else {
            return;
        };
        let (Some(commit), Some(file)) = (snapshot.commits.get(commit_ix), changeset.files.get(ix)) else { return };
        self.diff = Some(get_commit_diff(runtime, &self.path, &commit.sha, file).map(Rc::new).map_err(|e| e.to_string()));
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
            .on_action(cx.listener(|this, _: &CloneRepository, window, cx| this.open_clone_sheet(None, window, cx)))
            .on_action(cx.listener(|this, _: &CreateRepository, window, cx| this.open_create_sheet(window, cx)))
            .on_action(cx.listener(|this, _: &AddRepository, _, cx| this.add_repository(cx)))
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
                let notice = self.notice_bar(cx);
                let popover = self.popover_layer(cx);
                let sheet = self.sheet_layer(cx);
                let menu = self.menu_layer(window, cx);
                return root
                    .relative()
                    .child(self.toolbar(None, cx))
                    .children(notice)
                    .child(body)
                    .children(popover)
                    .children(sheet)
                    .children(menu);
            }
        };

        let content = match self.place {
            Place::Changes => self.changes_place(window, cx),
            Place::History => div()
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
        let notice = self.notice_bar(cx);
        let popover = self.popover_layer(cx);
        let sheet = self.sheet_layer(cx);
        let menu = self.menu_layer(window, cx);
        root.relative()
            .child(self.toolbar(Some(&snapshot), cx))
            .children(notice)
            .child(div().flex_1().min_h_0().flex().child(self.sidebar(&snapshot, cx)).child(content))
            .children(popover)
            .children(sheet)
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
    fn candy_pill(&self, label: impl Into<SharedString>, color: Dynamic, filled: bool) -> Div {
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
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .pr(px(14.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(icon(Icon::Sidebar, 17., t.col(t.definition.text3))),
            );

        let t2 = self.theme;
        let open = self.popover.is_some();
        let repository = div()
            .id("location-repository")
            .h_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.toggle_repository_popover(window, cx)))
            .child(icon(Icon::Folder, 15., t2.col(if open { t2.definition.palette.accent } else { t2.definition.text2 })));
        let location = div()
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
                    .child(repository.child(sans(div(), t, text_style::BODY, 700).child(s.name.clone())))
                    .child(icon(Icon::ChevronRight, 12., t.col(t.definition.text3)))
                    .child(icon(Icon::Branch, 15., t.col(t.definition.palette.accent)))
                    .child(sans(div(), t, text_style::BODY, 700).child(branch))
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
            let (glyph, label, counts) = match (&self.busy, &action) {
                (Some(busy), _) => (Icon::Fetch, format!("{busy}…"), (0, 0)),
                (None, Some(SyncAction::PublishBranch { .. } | SyncAction::DetachedHead | SyncAction::NoRemote) | None) => {
                    (Icon::ArrowUp, "Publish Branch".to_string(), (0, 0))
                }
                (None, Some(SyncAction::Push { remote, ahead })) => (Icon::ArrowUp, format!("Push {remote}"), (*ahead, 0)),
                (None, Some(SyncAction::Pull { remote, ahead, behind })) => (Icon::ArrowDown, format!("Pull {remote}"), (*ahead, *behind)),
                (None, Some(SyncAction::Fetch { remote })) => (Icon::Fetch, format!("Fetch {remote}"), (0, 0)),
            };
            let enabled = self.busy.is_none() && !matches!(action, Some(SyncAction::DetachedHead | SyncAction::NoRemote) | None);
            // The prominent capsule standing on its lip.
            let lip = t.c(t.definition.palette.prominent).blended(0.25, espalier_theme::Color::BLACK);
            let mut push = div()
                .id("sync")
                .h(px(metrics::control::TOOLBAR))
                .px(px(16.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_full()
                .bg(t.col(t.definition.palette.prominent))
                .border_b(px(t.definition.control_lip))
                .border_color(hsla(lip))
                .text_color(t.col(t.definition.palette.prominent_text))
                .when(enabled, |b| b.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.run_sync(cx))))
                .when(!enabled && self.busy.is_none(), |b| b.opacity(0.45))
                .child(icon(glyph, 15., t.col(t.definition.palette.prominent_text)))
                .child(sans(div(), t, text_style::BODY, t.definition.prominent_button_weight).child(label));
            let count_pill = |text: String| {
                mono(div(), t, 11.0, 600)
                    .px(px(6.))
                    .rounded_full()
                    .bg(hsla(t.c(t.definition.palette.prominent_text).with_alpha(0.22)))
                    .child(text)
            };
            if counts.0 > 0 {
                push = push.child(count_pill(format!("↑{}", counts.0)));
            }
            if counts.1 > 0 {
                push = push.child(count_pill(format!("↓{}", counts.1)));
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

    fn sidebar(&self, s: &RepoSnapshot, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let place = |glyph: Icon, label: &str, count: Option<usize>, selected: bool| {
            let mut row = div()
                .id(SharedString::from(format!("place-{label}")))
                .mx(px(WINDOW_EDGE - 2.))
                .h(px(32.))
                .px(px(metrics::sidebar::ROW_INSET))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(t.definition.radii.row));
            if selected {
                row = row
                    .bg(t.col(t.definition.sidebar_selection))
                    .text_color(t.col(t.definition.sidebar_selection_text));
            }
            let weight = if selected && t.definition.sidebar_selection_is_bold { 700 } else { 500 };
            let tint = if selected { t.definition.palette.accent } else { t.definition.text2 };
            row = row.child(icon(glyph, metrics::sidebar::GLYPH_SIZE - 2., t.col(tint)));
            row = row.child(sans(div().flex_1(), t, text_style::BODY, weight).child(label.to_string()));
            if let Some(n) = count {
                row = row.child(mono(div(), t, 11.0, 500).text_color(t.col(t.definition.text3)).child(n.to_string()));
            }
            row
        };
        let section = |label: &str, count: Option<usize>, open: bool, add: bool| {
            let mut head = div()
                .mx(px(WINDOW_EDGE - 2.))
                .mt(px(14.))
                .h(px(28.))
                .px(px(metrics::sidebar::ROW_INSET - 6.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(icon(if open { Icon::ChevronDown } else { Icon::ChevronRight }, 12., t.col(t.definition.text3)))
                .child(sans(div(), t, t.definition.section_label_size + 2.0, t.definition.section_label_weight).child(label.to_string()));
            if let Some(n) = count {
                head = head.child(mono(div(), t, 11.0, 500).text_color(t.col(t.definition.text3)).child(n.to_string()));
            }
            if add {
                head = head.child(div().flex_1()).child(icon(Icon::Plus, 14., t.col(t.definition.text3)));
            }
            head
        };

        let changes = s.status.files.len();
        let mut column = div()
            .w(px(metrics::columns::SIDEBAR.ideal))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .pt(px(4.))
            .child(place(Icon::Changes, "Changes", (changes > 0).then_some(changes), self.place == Place::Changes).on_click(cx.listener(|this, _, _, cx| {
                this.place = Place::Changes;
                cx.notify();
            })))
            .child(place(Icon::History, "History", None, self.place == Place::History).on_click(cx.listener(|this, _, _, cx| {
                this.place = Place::History;
                cx.notify();
            })))
            .child(section("Branches", None, true, false).child(div().flex_1()).child(
                div()
                    .id("new-branch")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| this.open_new_branch(window, cx)))
                    .child(icon(Icon::Plus, 14., t.col(t.definition.text3))),
            ));

        for branch in &s.branches {
            let dot_color = s.branch_color(&branch.name).unwrap_or(t.definition.trunk());
            let target = branch.name.clone();
            let mut row = div()
                .id(SharedString::from(format!("branch:{}", branch.name)))
                .mx(px(WINDOW_EDGE - 2.))
                .rounded(px(t.definition.radii.row))
                .when(!branch.is_current, |row| row.cursor_pointer().hover(|s| s.bg(t.col(t.definition.hover))))
                .on_click(cx.listener(move |this, _, _, cx| this.request_switch(target.clone(), cx)))
                .on_mouse_down(gpui::MouseButton::Right, {
                    let name = branch.name.clone();
                    let is_current = branch.is_current;
                    let current = s.status.current_branch.clone();
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        use crate::menu::{MenuAction, MenuEntry};
                        let mut entries = Vec::new();
                        match (&current, is_current) {
                            (Some(current), false) => {
                                entries.push(MenuEntry::item(format!("Merge into {current}"), MenuAction::Merge { branch: name.clone(), squash: false }));
                                entries.push(MenuEntry::item(format!("Squash and Merge into {current}"), MenuAction::Merge { branch: name.clone(), squash: true }));
                                entries.push(MenuEntry::item(format!("Rebase {current} onto {name}"), MenuAction::Rebase { branch: name.clone() }));
                                entries.push(MenuEntry::Separator);
                                entries.push(MenuEntry::item("Switch to Branch", MenuAction::SwitchBranch(name.clone())));
                            }
                            _ => {}
                        }
                        entries.push(MenuEntry::item("Copy Branch Name", MenuAction::Copy(name.clone())));
                        this.open_menu(event.position, entries, cx);
                    })
                })
                .h(px(32.))
                .px(px(metrics::sidebar::ROW_INSET))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().size(px(metrics::sidebar::DOT_SIZE)).rounded_full().bg(t.col(dot_color)));
            row = if branch.is_current {
                row.child(self.candy_pill(branch.name.clone(), t.definition.palette.accent, false))
            } else {
                row.child(sans(div().flex_1().truncate(), t, text_style::BODY, 500).child(branch.name.clone()))
            };
            if let Some(n) = branch.ahead.filter(|n| *n > 0) {
                row = row.child(div().flex_1()).child(self.candy_pill(format!("↑{n}"), t.definition.palette.accent, false));
            }
            column = column.child(row);
        }
        // The sidebar's filter field, at its foot.
        let filter = div()
            .mx(px(WINDOW_EDGE - 2.))
            .mb(px(WINDOW_EDGE))
            .h(px(metrics::control::REGULAR))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded_full()
            .bg(t.col(t.definition.quiet_control))
            .text_color(t.col(t.definition.text3))
            .child(icon(Icon::Filter, 14., t.col(t.definition.text3)))
            .child("Filter");
        column
            .child(section("Tags", Some(s.tag_count), false, false))
            .child(div().flex_1())
            .child(filter)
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
                sans(div(), &t, 12.0, t.definition.quiet_button_weight)
                    .flex_shrink_0()
                    .h(px(metrics::control::SMALL))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .gap(px(6.))
                    // Default's quiet capsules are flat: the field fill.
                    .bg(t.col(t.definition.field))
                    .child("Local Branches")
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
                            .child(if s.commits.len() == 1 { "1 commit".to_string() } else { format!("{} commits", s.commits.len()) }),
                    ),
            );

        let commits = s.commits.clone();
        let changed = s.status.files.len();
        let selected = self.selected_commit;
        let graph = Rc::new(self.graph_context(s));
        // The uncommitted-work row, then a row per commit, as the graph lays
        // them out.
        let list = uniform_list(
            "history",
            commits.len() + 1,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|ix| {
                        let row = if ix == 0 {
                            this.uncommitted_row(changed, &graph)
                        } else {
                            let commit_ix = ix - 1;
                            this.commit_row(&commits[commit_ix], commit_ix, selected == Some(commit_ix), &graph, cx)
                        };
                        div().w_full().px(px(8.)).child(row).into_any_element()
                    })
                    .collect()
            }),
        )
        .flex_1();

        self.card()
            .flex_basis(px(metrics::columns::GRAPH_LIST.ideal))
            .flex_shrink(1.)
            .min_w(px(metrics::columns::GRAPH_LIST.min))
            .child(header)
            .child(list)
    }

    /// What every row's graph cell shares.
    fn graph_context(&self, s: &RepoSnapshot) -> graph_view::RowContext {
        let head = s.status.current_tip.as_deref();
        let head_row = head
            .and_then(|h| s.commits.iter().position(|c| c.sha == h))
            .map(|i| s.graph.row_for_commit(i));
        graph_view::RowContext {
            layout: Rc::new(s.graph.clone()),
            tracks: Rc::new(s.tracks.clone()),
            geometry: graph_view::Geometry::new(&self.theme, s.graph.lane_count, HISTORY_ROW_HEIGHT),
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
    pub(crate) fn commit_menu(&self, ix: usize) -> Vec<crate::menu::MenuEntry> {
        use crate::menu::{MenuAction, MenuEntry};
        let Ok(snapshot) = &self.snapshot else { return Vec::new() };
        let Some(commit) = snapshot.commits.get(ix) else { return Vec::new() };
        let mut entries = Vec::new();
        let is_head = snapshot.status.current_tip.as_deref() == Some(commit.sha.as_str());
        if is_head {
            if self.undoable_commit().is_some_and(|c| c.sha == commit.sha) {
                entries.push(MenuEntry::item("Undo Commit…", MenuAction::UndoCommit(commit.sha.clone())));
            } else {
                entries.push(MenuEntry::disabled("Undo Commit…", MenuAction::UndoCommit(commit.sha.clone())));
            }
            entries.push(MenuEntry::item(if self.changes.amending.is_some() { "Stop Amending" } else { "Amend Commit…" }, MenuAction::ToggleAmend));
            entries.push(MenuEntry::Separator);
        }
        entries.push(MenuEntry::item("Copy SHA", MenuAction::Copy(commit.sha.clone())));
        entries.push(MenuEntry::item("Copy Summary", MenuAction::Copy(commit.summary.clone())));
        entries
    }

    fn commit_row(&self, c: &Commit, ix: usize, selected: bool, graph: &graph_view::RowContext, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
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
            .child(self.graph_cell(graph, ix + 1, c.is_merge_commit(), selected))
            .child(self.avatar(&c.author.name, &c.author.email, HISTORY_AVATAR));
        if selected {
            row = row.bg(t.col(t.definition.selection));
        } else {
            row = row.hover(|s| s.bg(t.col(t.definition.hover)));
        }
        // Branch pills, then tags: three at most.
        let mut pills: Vec<Div> = Vec::new();
        for r in self.snapshot.as_ref().ok().and_then(|s| s.refs.get(&c.sha)).into_iter().flatten() {
            pills.push(self.ref_pill(r));
        }
        for tag in &c.tags {
            pills.push(self.candy_pill_with(Some(Icon::Tag), tag.clone(), orchard::HONEY, false));
        }
        for pill in pills.into_iter().take(3) {
            row = row.child(pill);
        }
        // Medium titles; bold for HEAD's commit.
        let weight = if Some(ix + 1) == graph.head_row { 700 } else { 500 };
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
        row.child(title)
            .child(div().flex_shrink_0().text_color(t.col(t.definition.text3)).child(short_time(c.author.seconds)))
            .into_any_element()
    }
}

// MARK: - Times

fn now_seconds() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// A month and day from Unix seconds (UTC).
fn month_day(seconds: i64) -> (usize, i64) {
    // Howard Hinnant's civil-from-days.
    let z = seconds.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (month as usize, day)
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// History's time column: "2h" today, then "Nov 23".
pub(crate) fn short_time(seconds: i64) -> String {
    let elapsed = now_seconds() - seconds;
    match elapsed {
        e if e < 60 => "now".into(),
        e if e < 3600 => format!("{}m", e / 60),
        e if e < 86_400 => format!("{}h", e / 3600),
        _ => {
            let (m, d) = month_day(seconds);
            format!("{} {d}", MONTHS[m - 1])
        }
    }
}

/// "2 hours ago", as the commit header says it.
pub(crate) fn relative_time(seconds: i64) -> String {
    let elapsed = (now_seconds() - seconds).max(0);
    let (n, unit) = match elapsed {
        e if e < 60 => return "just now".into(),
        e if e < 3600 => (e / 60, "minute"),
        e if e < 86_400 => (e / 3600, "hour"),
        e if e < 30 * 86_400 => (e / 86_400, "day"),
        e if e < 365 * 86_400 => (e / (30 * 86_400), "month"),
        e => (e / (365 * 86_400), "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}
