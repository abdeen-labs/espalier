// The toolbar's search field (ToolbarSearchField): it searches the listed
// commits, dimming those that don't match, and filters the changed or
// stashed files. History's status under its header (HistorySearchStatus),
// loading older commits, and the changed files' filter (FileListFilter,
// FilterMenu) are here too.

use crate::motion::Washed;
use espalier_core::search::{commit_id, fuzzy_matches, SearchQuery};
use espalier_git::{AppFileStatusKind, ExecOptions, WorkingDirectoryFile};
use gpui::{div, prelude::*, px, AnyElement, Context, Div, Focusable};

use crate::branches::Notice;
use crate::changes::Check;
use crate::formatting::count;
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::repo::HISTORY_PAGE;
use crate::style::{card_shadow, hsla, sans, ThemeExt};
use crate::views::{MainWindow, Place};

/// The next page loads when the list shows this close to its end.
const PREFETCH_DISTANCE: usize = 300;
/// How many commits a search looks further back at a time.
const SEARCH_PAGE: usize = 5_000;
/// What doesn't match a search shows this faintly.
pub const SEARCH_DIMMING: f32 = 0.35;

/// What the search field asks for, and in History what it found.
#[derive(Default)]
pub struct SearchState {
    pub text: String,
    /// The place the text belongs to: another one starts without it.
    place: Option<(std::path::PathBuf, Place)>,
    query: Option<SearchQuery>,
    /// The matching commits, by their place in the list.
    matches: Vec<usize>,
    current: Option<String>,
    /// How many matches there were when a search for older ones began.
    looking_from: Option<usize>,
}

impl SearchState {
    /// Whether a commit of the list is dimmed.
    pub fn dims(&self, ix: usize) -> bool {
        self.query.is_some() && self.matches.binary_search(&ix).is_err()
    }

    pub fn is_on(&self) -> bool {
        self.query.is_some()
    }
}

/// An option of the changed files' filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterOption {
    Included,
    Excluded,
    New,
    Modified,
    Deleted,
}

impl FilterOption {
    const ALL: [Self; 5] = [Self::Included, Self::Excluded, Self::New, Self::Modified, Self::Deleted];

    fn title(self) -> &'static str {
        match self {
            Self::Included => "Included in Commit",
            Self::Excluded => "Excluded from Commit",
            Self::New => "New Files",
            Self::Modified => "Modified Files",
            Self::Deleted => "Deleted Files",
        }
    }
}

/// The narrowest the search field gets.
const MIN_WIDTH: f32 = 150.;

impl MainWindow {
    /// What the field asks for in each place.
    fn search_prompt(&self) -> &'static str {
        match self.repo.place {
            Place::Changes => "Filter Changed Files",
            Place::History | Place::Tag(_) | Place::Branch(_) => "Search Commits",
            Place::Stash(_) => "Filter Stashed Files",
            Place::PullRequest(_) => "Filter Changed Files",
        }
    }

    /// Changing places or repositories clears the search.
    pub(crate) fn follow_place(&mut self, cx: &mut Context<Self>) {
        let place = Some((self.repo.path.clone(), self.repo.place.clone()));
        if self.repo.search.place == place {
            return;
        }
        self.repo.search = SearchState { place, ..Default::default() };
        self.sync_line();
        let prompt = self.search_prompt();
        self.search_field.update(cx, |field, cx| {
            field.set_placeholder(prompt, cx);
            if !field.text().is_empty() {
                field.set_text("", cx);
            }
        });
        self.reconcile_filter();
    }

    /// The field's text changed.
    pub(crate) fn search_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.search_field.read(cx).text().to_string();
        if text == self.repo.search.text {
            return;
        }
        self.repo.search.text = text;
        self.repo.search.current = None;
        self.repo.search.looking_from = None;
        self.update_search();
        self.reconcile_filter();
        cx.notify();
    }

    pub(crate) fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.search_field.update(cx, |field, cx| field.set_text("", cx));
    }

    // MARK: Commits

    /// Finds the matches among the listed commits again.
    pub(crate) fn update_search(&mut self) {
        let shows_commits = !matches!(self.repo.place, Place::Changes | Place::Stash(_) | Place::PullRequest(_));
        self.repo.search.query = SearchQuery::new(&self.repo.search.text).filter(|_| shows_commits);
        self.repo.search.matches = match (&self.repo.search.query, &self.repo.snapshot) {
            (Some(query), Ok(s)) => {
                let matches = |c: &espalier_git::Commit| query.matches(&c.sha, [c.summary.as_str(), &c.author.name, &c.author.email, &c.body]);
                self.listed_commits(s).iter().enumerate().filter(|(_, c)| matches(c)).map(|(ix, _)| ix).collect()
            }
            _ => Vec::new(),
        };
    }

    /// The match `current` names, by its place among them.
    fn current_match(&self) -> Option<usize> {
        let (sha, s) = (self.repo.search.current.as_ref()?, self.repo.snapshot.as_ref().ok()?);
        let commits = self.listed_commits(s);
        self.repo.search.matches.iter().position(|ix| commits.get(*ix).is_some_and(|c| c.sha == *sha))
    }

    /// Selects the match after or before the last one, else the selected
    /// commit.
    pub(crate) fn step_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        let next = next_match(&self.repo.search.matches, self.current_match(), self.repo.selected_commit, forward);
        if let Some(next) = next {
            self.show_match(next);
        }
        cx.notify();
    }

    fn show_match(&mut self, position: usize) {
        let Some(&ix) = self.repo.search.matches.get(position) else { return };
        let Some(sha) = self.repo.snapshot.as_ref().ok().and_then(|s| self.listed_commits(s).get(ix)).map(|c| c.sha.clone()) else { return };
        self.repo.search.current = Some(sha);
        self.select_commit(ix);
        self.history_scroll.scroll_to_item(ix + self.first_commit_row(), gpui::ScrollStrategy::Center);
    }

    fn can_load_more(&self) -> bool {
        if self.is_simple() {
            return self.repo.simple.line.as_ref().is_some_and(|l| !l.is_complete);
        }
        self.listed_comparison().is_none() && self.repo.snapshot.as_ref().is_ok_and(|s| !s.is_complete)
    }

    /// Loads the next page once the list shows near its end.
    pub(crate) fn load_more_near_end(&mut self, last_shown: usize, cx: &mut Context<Self>) {
        let (count, listed) = match &self.repo.simple.line {
            Some(line) if self.is_simple() => (line.len(), self.repo.simple.commits.len()),
            _ => self.repo.snapshot.as_ref().map_or((0, 0), |s| (s.commits.len(), s.commits.len())),
        };
        // A larger limit than what's loaded is already on its way.
        if self.can_load_more() && last_shown + PREFETCH_DISTANCE >= listed && self.repo.history_limit <= count {
            self.repo.history_limit += HISTORY_PAGE;
            self.refresh(cx);
        }
    }

    fn search_older(&mut self, cx: &mut Context<Self>) {
        self.repo.search.looking_from = Some(self.repo.search.matches.len());
        self.repo.history_limit += SEARCH_PAGE;
        self.refresh(cx);
        cx.notify();
    }

    /// After more commits loaded: shows the first new match, or looks
    /// further back.
    pub(crate) fn continue_search(&mut self, cx: &mut Context<Self>) {
        let Some(before) = self.repo.search.looking_from else { return };
        if self.repo.search.matches.len() > before {
            self.repo.search.looking_from = None;
            self.show_match(before);
        } else if self.can_load_more() {
            self.search_older(cx);
        } else {
            self.repo.search.looking_from = None;
        }
    }

    /// Selects the commit `id` begins, wherever it is.
    fn go_to_named_commit(&mut self, id: &str, cx: &mut Context<Self>) {
        let revision = format!("{id}^{{commit}}");
        let short: String = id.chars().take(7).collect();
        let place = self.repo.place.clone();
        self.read(
            move |runtime, path| {
                let options = ExecOptions { success_exit_codes: vec![0, 1, 128], ..Default::default() };
                let found = runtime.git(&["rev-parse", "--verify", "--quiet", "--end-of-options", &revision], path, "findCommit", &options);
                found.ok().filter(|o| o.exit_code == 0).and_then(|o| o.stdout_text().lines().last().map(str::to_string))
            },
            move |this, sha, _| match sha {
                _ if this.repo.place != place => {}
                Some(sha) => this.reveal(&sha, &short),
                None => this.repo.notice = Some(Notice::error(format!("Commit {short} wasn\u{2019}t found."))),
            },
        );
        cx.notify();
    }

    /// The search's status under History's header: the matches, the arrows
    /// between them, and searching further back.
    pub(crate) fn search_status(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.repo.search.is_on() {
            return None;
        }
        let t = &self.theme;
        let d = &t.definition;
        let loaded = self.repo.snapshot.as_ref().map_or(0, |s| self.listed_commits(s).len());
        let text = status_text(self.repo.search.matches.len(), self.current_match(), loaded);
        let can_move = !self.repo.search.matches.is_empty();
        let arrow = |id: &'static str, glyph: Icon, tip: &'static str, forward: bool, cx: &mut Context<Self>| {
            let theme = *t;
            div()
                .id(id)
                .h(px(26.))
                .w(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(t.col(d.field))
                .child(icon(glyph, 11., t.col(d.text2)))
                .tooltip(crate::tooltip::tooltip(&theme, tip))
                .when(!can_move, |b| b.opacity(0.45))
                .when(can_move, |b| b.cursor_pointer().button_wash(t.col(d.hover)).on_click(cx.listener(move |this, _, _, cx| this.step_match(forward, cx))))
        };
        let first = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(icon(Icon::Search, 12., t.col(d.text3)))
            .child(sans(div().flex_1().min_w_0().truncate(), t, 11., 400).text_color(t.col(d.text2)).child(text))
            .child(arrow("previous-match", Icon::ChevronUp, "Previous Match (Ctrl+Shift+G)", false, cx))
            .child(arrow("next-match", Icon::ChevronDown, "Next Match (Ctrl+G)", true, cx));
        let can_search_older = self.can_load_more();
        let id = commit_id(&self.repo.search.text);
        let second = (can_search_older || id.is_some()).then(|| {
            let mut row = div().flex().items_center().gap(px(8.));
            if self.repo.search.looking_from.is_some() && can_search_older {
                row = row
                    .child(sans(div(), t, 11., 400).text_color(t.col(d.text3)).child("Searching older commits\u{2026}"))
                    .child(self.small_button("stop-search", "Stop").on_click(cx.listener(|this, _, _, cx| {
                        this.repo.search.looking_from = None;
                        cx.notify();
                    })));
            } else if can_search_older {
                row = row.child(self.small_button("search-older", "Search Older Commits").on_click(cx.listener(|this, _, _, cx| this.search_older(cx))));
            }
            row.children(id.map(|id| {
                let label = format!("Go to Commit {}", &id[..7]);
                self.small_button("search-go-to-commit", &label).on_click(cx.listener(move |this, _, _, cx| this.go_to_named_commit(&id, cx)))
            }))
        });
        Some(div().flex_shrink_0().px(px(14.)).pb(px(8.)).flex().flex_col().gap(px(8.)).child(first).children(second))
    }

    /// The field in the toolbar.
    pub(crate) fn search_box(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let handle = self.search_field.read(cx).focus_handle(cx);
        // The shortcut, while there's no text and the field isn't focused.
        let key_cap = (self.repo.search.text.is_empty() && !self.is_search_focused).then(|| crate::commands::place_of(crate::commands::Command::Search).1).flatten();
        div()
            .flex_shrink_0()
            .w(px(espalier_theme::metrics::toolbar::SEARCH_WIDTH))
            .min_w(px(MIN_WIDTH))
            .ml(px(espalier_theme::metrics::toolbar::SEARCH_SPACING))
            .map(|mut field| {
                // Narrows well before the names beside it do.
                field.style().flex_shrink = Some(100.);
                field
            })
            .h(px(espalier_theme::metrics::control::TOOLBAR))
            .pl(px(12.))
            .pr(px(8.))
            .flex()
            .items_center()
            .rounded_full()
            .bg(t.col(d.quiet_control))
            .gap(px(8.))
            .when(!d.is_frost(), |b| b.shadow(card_shadow(t)))
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| window.focus(&handle, cx))
            .child(icon(Icon::Search, 14., t.col(d.text3)))
            .child(div().flex_1().min_w_0().child(self.search_field.clone()))
            .children((!self.repo.search.text.is_empty()).then(|| {
                div()
                    .id("clear-search")
                    .p(px(4.))
                    .cursor_pointer().icon_wash(self.hover_color())
                    .on_click(cx.listener(|this, _, _, cx| this.clear_search(cx)))
                    .child(icon(Icon::Close, 12., t.col(d.text3)))
            }))
            .children(key_cap.map(|keys| self.key_cap(&keys)))
    }

    // MARK: Changed files

    /// The changed files the list shows.
    pub(crate) fn visible_files(&self) -> Vec<WorkingDirectoryFile> {
        let mut files = self.changed_files();
        if self.is_filtering() {
            files.retain(|f| self.shows_file(f));
        }
        files
    }

    pub(crate) fn is_filtering(&self) -> bool {
        !self.repo.changes.filter.is_empty() || !self.filter_text().is_empty()
    }

    /// Whether the search field's text finds a path in Changes.
    pub(crate) fn matches_search(&self, path: &str) -> bool {
        fuzzy_matches(self.filter_text(), path)
    }

    fn filter_text(&self) -> &str {
        if self.repo.place == Place::Changes { &self.repo.search.text } else { "" }
    }

    fn shows_file(&self, file: &WorkingDirectoryFile) -> bool {
        self.repo.changes.filter.iter().all(|option| self.has_option(file, *option)) && fuzzy_matches(self.filter_text(), &file.path)
    }

    fn has_option(&self, file: &WorkingDirectoryFile, option: FilterOption) -> bool {
        let kind = file.status.kind();
        match option {
            FilterOption::Included => self.repo.changes.check(&file.path) != Check::Off,
            FilterOption::Excluded => self.repo.changes.check(&file.path) == Check::Off,
            FilterOption::New => matches!(kind, AppFileStatusKind::New | AppFileStatusKind::Untracked),
            FilterOption::Modified => kind == AppFileStatusKind::Modified,
            FilterOption::Deleted => kind == AppFileStatusKind::Deleted,
        }
    }

    /// The files in the commit that the filter hides.
    pub(crate) fn hidden_included_files(&self) -> usize {
        if !self.is_filtering() {
            return 0;
        }
        self.changed_files().iter().filter(|f| self.repo.changes.check(&f.path) != Check::Off && !self.shows_file(f)).count()
    }

    /// Keeps a file selected that the list shows.
    pub(crate) fn reconcile_filter(&mut self) {
        if self.repo.place == Place::Changes {
            let files = self.visible_files();
            self.repo.changes.chosen.retain(|p| files.iter().any(|f| f.path == *p));
            if !files.iter().any(|f| Some(&f.path) == self.repo.changes.selected.as_ref()) {
                if let Some(first) = files.first() {
                    self.repo.changes.selected = Some(first.path.clone());
                    self.load_change_diff();
                }
            }
        } else if matches!(self.repo.place, Place::PullRequest(_)) {
            self.reconcile_pull_filter();
        } else if matches!(self.repo.place, Place::Stash(_)) {
            let shown = self.shown_stash_files();
            if self.repo.stash.selected.is_none_or(|ix| !shown.contains(&ix)) {
                if let Some(first) = shown.first() {
                    self.select_stash_file(*first);
                }
            }
        }
    }

    pub(crate) fn toggle_filter(&mut self, option: FilterOption, cx: &mut Context<Self>) {
        let filter = &mut self.repo.changes.filter;
        match filter.iter().position(|o| *o == option) {
            Some(ix) => {
                filter.remove(ix);
            }
            None => filter.push(option),
        }
        self.reconcile_filter();
        cx.notify();
    }

    pub(crate) fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.repo.changes.filter.clear();
        self.clear_search(cx);
        self.reconcile_filter();
        cx.notify();
    }

    fn show_included(&mut self, cx: &mut Context<Self>) {
        self.repo.changes.filter = vec![FilterOption::Included];
        self.clear_search(cx);
        self.reconcile_filter();
        cx.notify();
    }

    /// The header's filter menu, with how many of the files shown each
    /// option has.
    pub(crate) fn filter_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let theme = *t;
        let is_on = !self.repo.changes.filter.is_empty();
        let color = if is_on { t.definition.palette.accent } else { t.definition.text2 };
        div()
            .id("filter-options")
            .p(px(4.))
            .rounded(px(6.))
            .cursor_pointer()
            .button_wash(t.col(t.definition.hover))
            .when(is_on, |b| b.bg(hsla(t.c(color).with_alpha(0.14))))
            // Not over its own menu.
            .when(self.menu.is_none(), |b| b.tooltip(crate::tooltip::tooltip(&theme, "Filter Options")))
            .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                let files = this.visible_files();
                let mut entries: Vec<MenuEntry> = FilterOption::ALL
                    .map(|option| {
                        let label = format!("{} ({})", option.title(), count(files.iter().filter(|f| this.has_option(f, option)).count()));
                        MenuEntry::choice(&label, "", this.repo.changes.filter.contains(&option), MenuAction::ToggleFilter(option))
                    })
                    .to_vec();
                if this.is_filtering() {
                    entries.push(MenuEntry::Separator);
                    entries.push(MenuEntry::item("Clear Filters", MenuAction::ClearFilters));
                }
                this.open_menu(event.position(), entries, cx);
            }))
            .child(icon(Icon::Filter, 15., t.col(color)))
    }

    /// "No Matching Files", when the filter hides every one.
    pub(crate) fn no_matching_files(&self, message: String, cx: &mut Context<Self>) -> Div {
        let clear = (self.repo.place == Place::Changes)
            .then(|| self.quiet_button("clear-filters", "Clear Filters").on_click(cx.listener(|this, _, _, cx| this.clear_filters(cx))).into_any_element());
        self.plain_message(Icon::Filter, "No Matching Files", Some(&message), None, clear)
    }

    pub(crate) fn no_matching_changes(&self, cx: &mut Context<Self>) -> Div {
        let text = self.filter_text();
        let message = match (text.is_empty(), self.repo.changes.filter.is_empty()) {
            (false, false) => format!("No changed files match \u{201c}{text}\u{201d} and the filter options."),
            (false, true) => format!("No changed files match \u{201c}{text}\u{201d}."),
            _ => "No changed files match the filter options.".into(),
        };
        self.no_matching_files(message, cx)
    }

    /// "2 hidden files will be committed.", with Show.
    pub(crate) fn hidden_files_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hidden = self.hidden_included_files();
        if hidden == 0 {
            return None;
        }
        let t = &self.theme;
        let d = &t.definition;
        let text = if hidden == 1 { "1 hidden file will be committed.".to_string() } else { format!("{} hidden files will be committed.", count(hidden)) };
        let color = t.c(d.modified);
        let is_flat = d.is_frost();
        let show = self.small_button("show-hidden", "Show").on_click(cx.listener(|this, _, _, cx| this.show_included(cx)));
        Some(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(14.))
                .py(px(8.))
                .when(!is_flat, |b| b.mx(px(8.)).mb(px(8.)).px(px(8.)).rounded(px(d.radii.card)).bg(hsla(color.with_alpha(0.14))))
                .child(icon(if is_flat { Icon::StatusWarning } else { Icon::Hidden }, 13., hsla(color)))
                .child(sans(div().flex_1().min_w_0(), t, 12., if is_flat { 400 } else { 500 }).child(text))
                .child(show)
                .into_any_element(),
        )
    }

    // MARK: Stashed files

    /// The stash's files the list shows, by their place in it.
    pub(crate) fn shown_stash_files(&self) -> Vec<usize> {
        let Some(Ok(set)) = &self.repo.stash.files else { return Vec::new() };
        set.files.iter().enumerate().filter(|(_, f)| fuzzy_matches(&self.repo.search.text, &f.path)).map(|(ix, _)| ix).collect()
    }
}

/// The match to go to from `current`, or with none from the selected
/// commit, around the ends.
fn next_match(matches: &[usize], current: Option<usize>, selected: Option<usize>, forward: bool) -> Option<usize> {
    let count = matches.len();
    if count == 0 {
        return None;
    }
    Some(match (current, selected) {
        (Some(at), _) if forward => (at + 1) % count,
        (Some(at), _) => (at + count - 1) % count,
        (None, Some(commit)) if forward => matches.partition_point(|m| *m <= commit) % count,
        (None, Some(commit)) => (matches.partition_point(|m| *m < commit) + count - 1) % count,
        (None, None) if forward => 0,
        (None, None) => count - 1,
    })
}

fn status_text(matches: usize, current: Option<usize>, loaded: usize) -> String {
    let commits = format!("{} loaded commit{}", count(loaded), if loaded == 1 { "" } else { "s" });
    let found = format!("{} match{} in {commits}", count(matches), if matches == 1 { "" } else { "es" });
    match current {
        _ if matches == 0 => format!("No matches in {commits}"),
        Some(at) => format!("{} of {found}", count(at + 1)),
        None => found,
    }
}

#[cfg(test)]
mod tests {
    use super::next_match;

    #[test]
    fn matches_go_round_and_start_from_the_selected_commit() {
        let matches = [2, 5, 9];
        assert_eq!(next_match(&matches, Some(2), None, true), Some(0));
        assert_eq!(next_match(&matches, Some(0), None, false), Some(2));
        // From a commit between matches, and from a match itself.
        assert_eq!(next_match(&matches, None, Some(3), true), Some(1));
        assert_eq!(next_match(&matches, None, Some(3), false), Some(0));
        assert_eq!(next_match(&matches, None, Some(5), true), Some(2));
        assert_eq!(next_match(&matches, None, Some(5), false), Some(0));
        assert_eq!(next_match(&matches, None, Some(9), true), Some(0));
        assert_eq!(next_match(&matches, None, Some(1), false), Some(2));
        assert_eq!(next_match(&[], None, Some(1), true), None);
    }
}
