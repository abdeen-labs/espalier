// The repository popover under the location control
// (RepositoryPopover.swift): the worktrees, then the repositories by owner,
// each with its status. The arrows move the highlight, which the pointer
// takes too, and Return opens the highlighted row.

use crate::motion::Washed;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use espalier_git::parse_remote;
use espalier_theme::{metrics, text_style};
use gpui::{div, prelude::*, px, AnyElement, Context, Div, Entity, Focusable, MouseButton, ScrollHandle, SharedString, Window};

use crate::commands::Command;
use crate::formatting::count;
use crate::home::repository_name;
use crate::icons::{icon, Icon};
use crate::menu::MenuEntry;
use crate::store::same_path;
use crate::style::{card_shadow, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, ListKey, TextField};
use crate::views::MainWindow;
use crate::work::{key_of, short_path};

const WIDTH: f32 = 360.;
/// Lists longer than this start with the repositories used last.
const RECENT_THRESHOLD: usize = 7;
const LABEL_HEIGHT: f32 = 24.;
const LABEL_SPACING: f32 = 8.;
const GLYPH_WIDTH: f32 = 18.;
const GROUP_AVATAR: f32 = 18.;
const ROW_AVATAR: f32 = 16.;
const LIST_HEIGHT: f32 = 420.;

#[derive(Clone)]
pub struct RepositoryList {
    pub filter: Entity<TextField>,
    /// Show Worktrees lists them even when there's only the main one.
    pub reveals_worktrees: bool,
    highlighted: Option<RowId>,
    scroll: ScrollHandle,
    scrolls_to_highlight: std::cell::Cell<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowId {
    Worktree(PathBuf),
    /// A repository, in the group of this title: Recent repeats others.
    Repository(PathBuf, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Recent,
    Owner,
    Host,
    Other,
}

struct Group {
    title: String,
    /// The owner or host, without the account.
    name: String,
    mark: Mark,
    rows: Vec<PathBuf>,
}

/// A repository to list, where it is on GitHub (its host and owner), and
/// whose it is where the host has several accounts.
struct Listed {
    path: PathBuf,
    place: Option<(String, String)>,
    account: Option<String>,
}

/// The repositories by GitHub owner, then by Enterprise server, then those
/// elsewhere; a long list starts with the recent ones. Each group is by
/// name.
fn groups(listed: &[Listed], recent: &[PathBuf], name: impl Fn(&Path) -> String) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut other = Vec::new();
    for Listed { path, place, account } in listed {
        let Some((host, owner)) = place else {
            other.push(path.clone());
            continue;
        };
        let (name, mark) = if host == "github.com" { (owner, Mark::Owner) } else { (host, Mark::Host) };
        let title = match account {
            Some(account) => format!("{name} \u{2013} {account}"),
            None => name.clone(),
        };
        match groups.iter_mut().find(|g| g.title.eq_ignore_ascii_case(&title) && g.mark == mark) {
            Some(group) => group.rows.push(path.clone()),
            None => groups.push(Group { title, name: name.clone(), mark, rows: vec![path.clone()] }),
        }
    }
    groups.sort_by_key(|g| (g.mark == Mark::Host, g.name.to_lowercase(), g.title.to_lowercase()));
    if !other.is_empty() {
        groups.push(Group { title: "Other".into(), name: "Other".into(), mark: Mark::Other, rows: other });
    }
    if listed.len() > RECENT_THRESHOLD {
        let rows: Vec<PathBuf> = listed.iter().map(|l| l.path.clone()).filter(|p| recent.iter().any(|r| same_path(r, p))).collect();
        if !rows.is_empty() {
            groups.insert(0, Group { title: "Recent".into(), name: "Recent".into(), mark: Mark::Recent, rows });
        }
    }
    for group in &mut groups {
        group.rows.sort_by_key(|p| name(p).to_lowercase());
    }
    groups
}

/// What the ahead and behind counts say.
fn tracking_tooltip(ahead: usize, behind: usize) -> String {
    let commits = |n: usize| if n == 1 { "1 commit".to_string() } else { format!("{} commits", count(n)) };
    let behind_part = if behind > 0 { format!(" {} behind ", commits(behind)) } else { String::new() };
    let and = if behind > 0 && ahead > 0 { "and" } else { "" };
    let ahead_part = if ahead > 0 { format!(" {} ahead of ", commits(ahead)) } else { String::new() };
    format!("The currently checked out branch is{behind_part}{and}{ahead_part}its tracked branch.")
}

impl MainWindow {
    pub(crate) fn repository_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> RepositoryList {
        let look = FieldLook::body(&self.theme);
        let filter = cx.new(|cx| {
            let mut field = TextField::new(cx, "Filter", false, look);
            // The arrows and Escape are the list's.
            field.set_completing(true);
            field
        });
        cx.subscribe_in(&filter, window, |this, _, event, _, cx| {
            match event {
                FieldEvent::Changed => {
                    let first = this.listed_rows(cx).into_iter().next();
                    this.highlight_repository(first, true);
                }
                FieldEvent::Next | FieldEvent::Submit | FieldEvent::Key(ListKey::Accept) => this.open_highlighted(cx),
                FieldEvent::Key(key @ (ListKey::Up | ListKey::Down)) => this.step_repository(matches!(key, ListKey::Down), cx),
                FieldEvent::Key(ListKey::Close) => return this.close_front(cx),
                _ => return,
            }
            cx.notify();
        })
        .detach();
        window.focus(&filter.read(cx).focus_handle(cx), cx);
        RepositoryList { filter, reveals_worktrees: false, highlighted: None, scroll: ScrollHandle::new(), scrolls_to_highlight: Default::default() }
    }

    /// Highlights the open worktree or repository, as the list opens.
    pub(crate) fn highlight_open_repository(&mut self, cx: &Context<Self>) {
        let rows = self.listed_rows(cx);
        let is_open = |row: &&RowId| match row {
            RowId::Worktree(path) | RowId::Repository(path, _) => self.shows_repository() && same_path(path, &self.repo.path),
        };
        let open = rows.iter().find(is_open).cloned();
        self.highlight_repository(open, true);
    }

    fn repository_groups(&self) -> Vec<Group> {
        use crate::account_repositories::{github_place, hosts_with_several_accounts, login_of_key};
        let accounts = self.github.accounts.accounts();
        let several = hosts_with_several_accounts(&self.store.repositories, accounts);
        // A clone's among them from the start.
        let clones: Vec<crate::store::RepositoryRecord> = self
            .cloning
            .tasks
            .iter()
            .filter(|t| self.store.record(&t.request.path).is_none())
            .map(|t| crate::store::RepositoryRecord { path: t.request.path.clone(), remote: Some(t.request.url.clone()), account: t.request.account.clone(), ..Default::default() })
            .collect();
        let listed: Vec<_> = self
            .store
            .repositories
            .iter()
            .chain(&clones)
            .map(|record| {
                let place = github_place(record, accounts);
                let account = place.as_ref().filter(|(host, _)| several.contains(host)).map(|_| {
                    crate::commit_identities::account_of(record, accounts).map_or("Unassociated".into(), |key| format!("@{}", login_of_key(&key)))
                });
                Listed { path: record.path.clone(), place, account }
            })
            .collect();
        groups(&listed, &self.store.recent, |p| self.store.display_name(p))
    }

    /// Whether a repository's name or alias has `text`, in lowercase.
    fn repository_matches(&self, path: &Path, text: &str) -> bool {
        text.is_empty() || repository_name(path).to_lowercase().contains(text) || self.store.display_name(path).to_lowercase().contains(text)
    }

    fn listed_rows(&self, cx: &Context<Self>) -> Vec<RowId> {
        let Some(list) = self.shown_repositories() else { return Vec::new() };
        let text = list.filter.read(cx).text().to_lowercase();
        let worktrees = self.listed_worktrees(&text, list.reveals_worktrees).into_iter().map(|w| RowId::Worktree(w.path.clone()));
        let repositories = self.repository_groups().into_iter().flat_map(|g| {
            let title = g.title;
            g.rows.into_iter().filter(|p| self.repository_matches(p, &text)).map(move |p| RowId::Repository(p, title.clone())).collect::<Vec<_>>()
        });
        worktrees.chain(repositories).collect()
    }

    fn shown_repositories(&self) -> Option<&RepositoryList> {
        match &self.popover {
            Some(crate::home::Popover::Repositories(list)) => Some(list),
            _ => None,
        }
    }

    pub(crate) fn highlight_repository(&mut self, row: Option<RowId>, scrolls: bool) {
        if let Some(crate::home::Popover::Repositories(list)) = &mut self.popover {
            list.highlighted = row;
            // The list finds the row's place as it draws.
            list.scrolls_to_highlight.set(scrolls);
        }
    }

    fn step_repository(&mut self, forward: bool, cx: &Context<Self>) {
        let rows = self.listed_rows(cx);
        let Some(last) = rows.len().checked_sub(1) else { return };
        let at = self.shown_repositories().and_then(|l| l.highlighted.as_ref()).and_then(|h| rows.iter().position(|r| r == h));
        let next = match at {
            Some(ix) if forward => (ix + 1).min(last),
            Some(ix) => ix.saturating_sub(1),
            None if forward => 0,
            None => last,
        };
        self.highlight_repository(Some(rows[next].clone()), true);
    }

    fn open_highlighted(&mut self, cx: &mut Context<Self>) {
        let row = self.shown_repositories().and_then(|l| l.highlighted.clone()).or_else(|| self.listed_rows(cx).into_iter().next());
        match row {
            Some(RowId::Repository(path, _)) => self.switch_to(path, cx),
            Some(RowId::Worktree(path)) => {
                if let Some(worktree) = self.worktrees().iter().find(|w| same_path(&w.path, &path)).cloned() {
                    self.open_worktree(&worktree, cx);
                }
            }
            None => {}
        }
    }

    /// A list row's look and highlight; its click and menu are the caller's.
    pub(crate) fn picker_row(&self, id: String, row: RowId, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let t = self.theme;
        let d = &t.definition;
        let is_highlighted = self.shown_repositories().is_some_and(|l| l.highlighted.as_ref() == Some(&row));
        div()
            .id(SharedString::from(id))
            .mx(px(6.))
            .my(px(1.))
            .h(px(if d.is_frost() { 30. } else { 34. }))
            .flex_shrink_0()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(d.radii.row))
            .when(is_highlighted, |r| r.bg(t.col(d.selection)))
            .cursor_pointer().row_wash(self.hover_color())
            .on_hover(cx.listener(move |this, is_over: &bool, _, cx| {
                if *is_over {
                    this.highlight_repository(Some(row.clone()), false);
                    cx.notify();
                }
            }))
    }

    pub(crate) fn picker_label(&self, title: &str, mark: impl IntoElement) -> Div {
        let t = &self.theme;
        div()
            .mt(px(LABEL_SPACING))
            .mx(px(6.))
            .px(px(8.))
            .h(px(LABEL_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().w(px(GLYPH_WIDTH)).flex_shrink_0().flex().justify_center().child(mark))
            .child(sans(div().flex_1().min_w_0().truncate(), t, 12., 600).text_color(t.col(t.definition.text2)).child(title.to_string()))
    }

    fn repository_row(&self, path: &Path, group: &Group, is_ambiguous: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let record = self.store.record(path);
        let remote = record.and_then(|r| r.remote.as_deref()).and_then(parse_remote);
        let owner = remote.as_ref().filter(|r| r.hostname == "github.com").map(|r| r.owner.clone());
        let clone = self.clone_into(path);
        let is_missing = clone.is_none() && !path.join(".git").exists();
        let is_open = !is_missing && self.shows_repository() && same_path(path, &self.repo.path);
        let title = self.store.display_name(path);
        let kind = record.filter(|_| owner.is_some() && !is_missing).and_then(|r| if r.is_private { Some(Icon::Locked) } else { r.is_fork.then_some(Icon::Branch) });
        let glyph = div().w(px(GLYPH_WIDTH)).flex_shrink_0().flex().justify_center();
        let glyph = match (is_missing, group.mark, &owner) {
            _ if clone.is_some() => glyph.child(self.spinner(12.)),
            (true, ..) => glyph.child(icon(Icon::FileSearchFolder, 14., t.col(d.text3))),
            (_, Mark::Recent, Some(owner)) => glyph.child(self.avatar_of(espalier_github::AvatarUser::owner(owner, espalier_github::DOT_COM_API), ROW_AVATAR)),
            (_, Mark::Recent, None) => glyph.child(icon(Icon::Folder, 14., t.col(d.text3))),
            _ => glyph,
        };
        let subtitle = is_ambiguous.then(|| owner.clone().unwrap_or_else(|| path.parent().map(short_path).unwrap_or_default()));
        let full_name = match &remote {
            Some(r) if owner.is_some() => format!("{}/{}", r.owner, r.name),
            _ => repository_name(path),
        };
        let alias = record.and_then(|r| r.alias.as_ref()).map(|a| format!(" ({a})")).unwrap_or_default();
        let tip = format!("{full_name}{alias}\n{}", path.display());
        let (opened, menu) = (path.to_path_buf(), path.to_path_buf());
        self.picker_row(format!("repo:{}:{}", group.title, path.display()), RowId::Repository(path.to_path_buf(), group.title.clone()), cx)
            .on_click(cx.listener(move |this, _, _, cx| this.switch_to(opened.clone(), cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let entries = this.clone_menu(&menu).unwrap_or_else(|| this.repository_menu(&menu));
                    this.open_menu(event.position, entries, cx);
                }),
            )
            .when(self.menu.is_none(), |r| r.tooltip(crate::tooltip::tooltip(&t, tip)))
            .child(glyph)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(sans(div().min_w_0().truncate(), &t, text_style::BODY, if is_open { 600 } else { 400 }).text_color(t.col(d.text)).child(title))
                    .children(kind.map(|glyph| icon(glyph, 10., t.col(d.text3)))),
            )
            .children(subtitle.map(|s| sans(div().flex_shrink(2.).min_w_0().truncate(), &t, 12., 400).text_color(t.col(d.text3)).child(s)))
            .children(if is_missing || clone.is_some() { None } else { self.repository_status(path) })
            .into_any_element()
    }

    /// A repository's changed files, and its branch's commits to push and
    /// pull.
    fn repository_status(&self, path: &Path) -> Option<Div> {
        if !self.store.preferences.shows_status_icons {
            return None;
        }
        let t = self.theme;
        let d = &t.definition;
        let state = self.work_record(&key_of(path))?.state.as_ref()?;
        let (ahead, behind) = state.ahead_behind.map_or((0, 0), |(a, b)| (a as usize, b as usize));
        if state.changed_files + ahead + behind == 0 {
            return None;
        }
        let changed = (state.changed_files > 0).then(|| {
            let text = if state.changed_files > 999 { "999+".into() } else { count(state.changed_files) };
            let mark = if d.is_frost() { sans(div(), &t, 11., 500).text_color(t.col(d.text2)).child(text) } else { self.candy_pill(text, d.palette.accent, false) };
            div().id("changed").tooltip(crate::tooltip::tooltip(&t, "There are uncommitted changes in this repository")).child(mark)
        });
        let tracking = (ahead + behind > 0).then(|| {
            div()
                .id("tracking")
                .flex()
                .gap(px(4.))
                .tooltip(crate::tooltip::tooltip(&t, tracking_tooltip(ahead, behind)))
                .children((ahead > 0).then(|| self.tracking_count(format!("↑{}", count(ahead)), d.palette.accent, 600)))
                .children((behind > 0).then(|| self.tracking_count(format!("↓{}", count(behind)), d.text3, 500)))
        });
        Some(div().flex_shrink_0().flex().items_center().gap(px(4.)).children(changed).children(tracking))
    }

    fn add_menu(&self) -> Vec<MenuEntry> {
        [(Command::CloneRepository, "Clone Repository…"), (Command::NewRepository, "Create New Repository…"), (Command::AddLocalRepository, "Add Existing Repository…"), (Command::WatchFolder, "Watch Folder…")]
            .map(|(command, label)| MenuEntry::Command { label: label.into(), shortcut: crate::commands::place_of(command).1, is_on: false, enabled: true, command })
            .into()
    }

    pub(crate) fn repository_popover(&self, list: &RepositoryList, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let text = list.filter.read(cx).text().to_lowercase();
        let add = self
            .quiet_small("add-menu")
            .child(icon(Icon::Plus, 12., t.col(d.text2)))
            .child("Add")
            .child(icon(Icon::ChevronDown, 10., t.col(d.text3)))
            .when(self.menu.is_none(), |b| b.tooltip(crate::tooltip::tooltip(&t, "Add a repository")))
            .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                let entries = this.add_menu();
                this.open_menu(event.position(), entries, cx);
            }));
        let header = div()
            .h(px(42.))
            .pt(px(12.))
            .px(px(12.))
            .flex()
            .items_center()
            .child(sans(div().flex_1(), &t, text_style::HEADLINE, 700).text_color(t.col(d.text)).child("Repositories"))
            .child(add);
        let field = div()
            .m(px(12.))
            .h(px(metrics::control::REGULAR))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded_full()
            .bg(t.col(d.field))
            .child(icon(Icon::Search, 12., t.col(d.text3)))
            .child(div().flex_1().min_w_0().child(list.filter.clone()));

        // Every line is a child of the scrolling list, so the highlighted
        // one can be scrolled to by its place.
        let mut lines: Vec<AnyElement> = Vec::new();
        let mut highlighted_line = None;
        let worktrees: Vec<_> = self.listed_worktrees(&text, list.reveals_worktrees).into_iter().cloned().collect();
        if !worktrees.is_empty() {
            lines.push(self.worktrees_label(cx).into_any_element());
        }
        for worktree in &worktrees {
            if list.highlighted == Some(RowId::Worktree(worktree.path.clone())) {
                highlighted_line = Some(lines.len());
            }
            lines.push(self.worktree_row(worktree, cx));
        }
        let all = self.repository_groups();
        let mut titles: HashMap<String, usize> = HashMap::new();
        for path in all.iter().filter(|g| g.mark != Mark::Recent).flat_map(|g| &g.rows) {
            *titles.entry(self.store.display_name(path)).or_default() += 1;
        }
        for group in &all {
            let rows: Vec<&PathBuf> = group.rows.iter().filter(|p| self.repository_matches(p, &text)).collect();
            if rows.is_empty() {
                continue;
            }
            let mark = match group.mark {
                Mark::Recent => icon(Icon::Waiting, 12., t.col(d.text3)).into_any_element(),
                Mark::Owner => self.avatar_of(espalier_github::AvatarUser::owner(&group.name, espalier_github::DOT_COM_API), GROUP_AVATAR).into_any_element(),
                Mark::Host => icon(Icon::Server, 12., t.col(d.text3)).into_any_element(),
                Mark::Other => icon(Icon::Folder, 12., t.col(d.text3)).into_any_element(),
            };
            lines.push(self.picker_label(&group.title, mark).into_any_element());
            for path in rows {
                if list.highlighted == Some(RowId::Repository(path.clone(), group.title.clone())) {
                    highlighted_line = Some(lines.len());
                }
                // Owners tell the others' groups apart already.
                let is_ambiguous = group.mark == Mark::Recent && titles.get(&self.store.display_name(path)).is_some_and(|n| *n > 1);
                lines.push(self.repository_row(path, group, is_ambiguous, cx));
            }
        }
        if let Some(line) = highlighted_line.filter(|_| list.scrolls_to_highlight.take()) {
            list.scroll.scroll_to_item(line);
        }
        let body = if lines.is_empty() {
            let (glyph, message) = if self.store.repositories.is_empty() { (Icon::Folder, "No Repositories") } else { (Icon::Search, "No Matching Repositories") };
            div()
                .py(px(28.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .child(icon(glyph, 26., t.col(d.text3)))
                .child(sans(div(), &t, text_style::BODY, 600).text_color(t.col(d.text2)).child(message))
                .into_any_element()
        } else {
            div().id("repository-list").flex().flex_col().overflow_y_scroll().track_scroll(&list.scroll).max_h(px(LIST_HEIGHT)).pb(px(6.)).children(lines).into_any_element()
        };
        let card = div()
            .id("repository-popover")
            .absolute()
            .top(px(46.))
            .left(px(self.popover_left()))
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .shadow(card_shadow(&t))
            .border_1()
            .border_color(t.col(d.line))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(field)
            .child(div().h(px(1.)).flex_shrink_0().bg(t.col(d.line)))
            .child(body);
        div()
            .id("popover-layer")
            .occlude()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.popover = None;
                    cx.notify();
                }),
            )
            .child(card)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repositories_group_by_owner_then_host_and_long_lists_start_with_recent_ones() {
        let entry = |name: &str, place: Option<(&str, &str)>, account: Option<&str>| Listed {
            path: PathBuf::from(format!("C:\\work\\{name}")),
            place: place.map(|(host, owner)| (host.to_string(), owner.to_string())),
            account: account.map(String::from),
        };
        let mut listed = vec![
            entry("site", Some(("git.example.com", "team")), None),
            entry("zed", Some(("github.com", "Octo")), Some("@amal")),
            entry("notes", None, None),
            entry("api", Some(("github.com", "octo")), Some("@amal")),
            entry("cli", Some(("github.com", "octo")), Some("Unassociated")),
        ];
        let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
        let shape = |g: &[Group]| g.iter().map(|g| (g.title.clone(), g.rows.iter().map(|p| name(p)).collect::<Vec<_>>())).collect::<Vec<_>>();
        let recent = [PathBuf::from("c:/work/notes")];
        let expected = vec![
            ("Octo \u{2013} @amal".to_string(), vec!["api".to_string(), "zed".into()]),
            ("octo \u{2013} Unassociated".to_string(), vec!["cli".into()]),
            ("git.example.com".to_string(), vec!["site".into()]),
            ("Other".to_string(), vec!["notes".into()]),
        ];
        assert_eq!(shape(&groups(&listed, &recent, name)), expected);
        for i in 0..4 {
            listed.push(entry(&format!("r{i}"), None, None));
        }
        assert_eq!(shape(&groups(&listed, &recent, name))[0], ("Recent".to_string(), vec!["notes".to_string()]));
    }
}
