// The command palette: the actions that can run now, the repositories and
// the branches, found by typing (CommandPalette.swift,
// CommandPaletteContent.swift).

use crate::motion::Washed;
use std::path::PathBuf;

use espalier_core::palette::{search, Query, SearchText, Source};
use espalier_theme::text_style;
use gpui::{div, prelude::*, px, AnyElement, Context, Div, Entity, Focusable, HighlightStyle, MouseButton, ScrollHandle, StyledText, Window};

use crate::commands::Command;
use crate::icons::{icon, Icon};
use crate::menu::MenuAction;
use crate::store::same_path;
use crate::style::{card_shadow, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, ListKey, TextField};
use crate::views::MainWindow;

/// How many repositories and branches a query lists at most.
const LISTED: usize = 50;
const SECTIONS: [&str; 3] = ["Actions", "Repositories", "Branches"];

#[derive(Clone)]
enum Target {
    Command(Command),
    Repository(PathBuf),
    /// By its full ref.
    Branch(String),
}

#[derive(Clone)]
struct Item {
    icon: Icon,
    title: SearchText,
    context: Option<SearchText>,
    detail: Option<String>,
    shortcut: Option<String>,
    is_checked: bool,
    target: Target,
}

/// An item listed, by its section and place there, with the characters of
/// its title that matched.
#[derive(Clone)]
struct Row {
    section: usize,
    item: usize,
    positions: Vec<usize>,
}

#[derive(Clone)]
pub struct Palette {
    field: Entity<TextField>,
    query: String,
    /// Each section's items, and the ones shown before anything's typed.
    items: [Vec<Item>; 3],
    first: [Vec<usize>; 3],
    rows: Vec<Row>,
    highlighted: usize,
    scroll: ScrollHandle,
}

impl Palette {
    fn list(&mut self) {
        let row = |section, item, positions| Row { section, item, positions };
        self.rows = match Query::new(&self.query) {
            None => self.first.iter().enumerate().flat_map(|(section, items)| items.iter().map(move |&item| row(section, item, Vec::new()))).collect(),
            Some(query) => {
                let sources: Vec<Source> = self
                    .items
                    .iter()
                    .enumerate()
                    .map(|(s, items)| Source { items: items.iter().map(|i| (&i.title, i.context.as_ref())).collect(), limit: if s == 0 { usize::MAX } else { LISTED } })
                    .collect();
                let found = search(&query, &sources);
                found.into_iter().flat_map(|(section, found)| found.into_iter().map(move |(item, m)| row(section, item, m.positions))).collect()
            }
        };
        self.highlighted = 0;
        self.scroll = ScrollHandle::new();
    }

    /// Moves the highlight, stopping at the ends, and shows it.
    fn step(&mut self, forward: bool) {
        self.highlighted = if forward { (self.highlighted + 1).min(self.rows.len().saturating_sub(1)) } else { self.highlighted.saturating_sub(1) };
        // The list's children are the rows and a label over each section.
        let labels = self.rows.iter().take(self.highlighted + 1).enumerate().filter(|(i, r)| *i == 0 || self.rows[i - 1].section != r.section).count();
        let child = self.highlighted + labels;
        let starts_section = self.highlighted == 0 || self.rows.get(self.highlighted - 1).map(|r| r.section) != self.rows.get(self.highlighted).map(|r| r.section);
        self.scroll.scroll_to_item(if starts_section && !forward { child - 1 } else { child });
    }
}

impl MainWindow {
    pub(crate) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            return cx.notify();
        }
        self.popover = None;
        let is_frost = self.theme.definition.is_frost();
        let mut look = FieldLook::body(&self.theme);
        look.size = px(if is_frost { 15. } else { 17. } * self.theme.definition.fonts.text_scale);
        look.line_height = px(24.);
        if !is_frost {
            look.font.weight = gpui::FontWeight(crate::style::drawn_weight(&self.theme, 500));
        }
        let field = cx.new(|cx| {
            let mut field = TextField::new(cx, "Search actions, repositories, and branches", false, look);
            // The arrows and Escape are the list's.
            field.set_completing(true);
            field
        });
        cx.subscribe_in(&field, window, |this, field, event, window, cx| {
            match event {
                FieldEvent::Changed => {
                    let query = field.read(cx).text().to_string();
                    if let Some(palette) = this.palette.as_mut().filter(|p| p.query != query) {
                        palette.query = query;
                        palette.list();
                    }
                }
                FieldEvent::Next | FieldEvent::Submit => {
                    if let Some(ix) = this.palette.as_ref().map(|p| p.highlighted) {
                        this.choose_from_palette(ix, window, cx);
                    }
                }
                FieldEvent::Key(key @ (ListKey::Up | ListKey::Down)) => {
                    if let Some(palette) = &mut this.palette {
                        palette.step(matches!(key, ListKey::Down));
                    }
                }
                FieldEvent::Key(ListKey::Close) => this.palette = None,
                _ => return,
            }
            cx.notify();
        })
        .detach();
        window.focus(&field.read(cx).focus_handle(cx), cx);
        let (items, first) = self.palette_items();
        let mut palette = Palette { field, query: String::new(), items, first, rows: Vec::new(), highlighted: 0, scroll: ScrollHandle::new() };
        palette.list();
        self.palette = Some(palette);
        cx.notify();
    }

    fn palette_items(&self) -> ([Vec<Item>; 3], [Vec<usize>; 3]) {
        let actions: Vec<Item> = self
            .listed_commands()
            .into_iter()
            .map(|(menu, command, title, shortcut, is_checked)| Item {
                icon: match menu {
                    _ if matches!(command, Command::Settings | Command::Quit) => Icon::Settings,
                    "File" => Icon::WatchFolder,
                    "View" => Icon::Eye,
                    "Go" => Icon::ArrowRight,
                    "Repository" => Icon::Book,
                    "Branch" => Icon::Branch,
                    "Commit" => Icon::DetachedHead,
                    _ => Icon::StatusUnknown,
                },
                title: SearchText::new(title),
                context: Some(SearchText::new(menu)),
                detail: Some(menu.into()),
                shortcut,
                is_checked,
                target: Target::Command(command),
            })
            .collect();
        let is_current = |path: &PathBuf| self.shows_repository() && same_path(path, &self.repo.path);
        let listed: Vec<&PathBuf> = self.store.repositories.iter().map(|r| &r.path).filter(|p| !is_current(p)).collect();
        let recent_repositories = self.store.recent.iter().filter_map(|recent| listed.iter().position(|p| same_path(p, recent))).collect();
        let repositories = listed.iter().map(|path| {
            let remote = self.store.record(path).and_then(|r| r.remote.as_deref()).and_then(espalier_git::parse_remote);
            Item {
                icon: Icon::Folder,
                title: SearchText::new(self.store.display_name(path)),
                context: remote.map(|r| SearchText::new(format!("{} {}", r.owner, r.name))),
                detail: Some(self.owner_of(path)),
                shortcut: None,
                is_checked: false,
                target: Target::Repository(path.to_path_buf()),
            }
        });
        let mut branches = Vec::new();
        let mut recent_branches: Vec<usize> = Vec::new();
        if let Some(s) = self.repo.snapshot.as_ref().ok().filter(|s| self.shows_repository() && self.repo.busy.is_none() && s.in_progress.is_none()) {
            let names: Vec<&str> = s.branches.iter().map(|b| b.name.as_str()).filter(|name| s.status.current_branch.as_deref() != Some(*name)).collect();
            let default = s.default_ref.as_deref().and_then(|r| r.strip_prefix("refs/heads/"));
            for name in default.into_iter().chain(s.recent.iter().map(String::as_str)) {
                recent_branches.extend(names.iter().position(|n| *n == name).filter(|ix| !recent_branches.contains(ix)));
            }
            branches.extend(names.iter().map(|name| Item {
                icon: Icon::Branch,
                title: SearchText::new(*name),
                context: None,
                detail: None,
                shortcut: None,
                is_checked: false,
                target: Target::Branch(format!("refs/heads/{name}")),
            }));
        }
        let first = [(0..actions.len()).collect(), recent_repositories, recent_branches];
        ([actions, repositories.collect(), branches], first)
    }

    fn choose_from_palette(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.palette.as_ref().and_then(|p| p.rows.get(ix).map(|r| p.items[r.section][r.item].target.clone()));
        let Some(target) = target else { return };
        self.palette = None;
        match target {
            Target::Command(command) => self.run_command(command, window, cx),
            Target::Repository(path) => self.switch_to(path, cx),
            Target::Branch(reference) => self.run_menu_action(MenuAction::CheckOutBranch(reference), window, cx),
        }
        cx.notify();
    }

    pub(crate) fn key_cap(&self, keys: &str) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        sans(div(), t, text_style::CAPTION, 500)
            .flex_shrink_0()
            .min_w(px(17.))
            .h(px(17.))
            .px(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(d.radii.small))
            .border_1()
            .border_color(t.col(d.line2))
            .text_color(t.col(d.text3))
            .child(keys.to_string())
    }

    pub(crate) fn palette_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let palette = self.palette.as_ref()?;
        let t = self.theme;
        let d = &t.definition;
        let is_frost = d.is_frost();
        let (width, header_height, results_height, footer_height) = if is_frost { (560., 48., 360., 34.) } else { (580., 54., 380., 36.) };
        let hairline = || div().h(px(1.)).flex_shrink_0().bg(t.col(d.line));
        let header = div()
            .h(px(header_height))
            .flex_shrink_0()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(icon(Icon::Search, if is_frost { 15. } else { 17. }, t.col(d.text3)))
            .child(div().flex_1().min_w_0().child(palette.field.clone()))
            .child(self.key_cap("Ctrl+K"));

        let mut list = div().id("palette-results").h(px(results_height)).flex_shrink_0().overflow_y_scroll().track_scroll(&palette.scroll).flex().flex_col().pb(px(8.));
        if palette.rows.is_empty() {
            let title = sans(div(), &t, 16., 600).text_color(t.col(d.text)).child("No Results");
            let message = sans(div().text_center(), &t, text_style::CALLOUT, 400).text_color(t.col(d.text2)).child("Try the name of an action, a repository, or a branch.");
            let empty = div().size_full().p(px(16.)).flex().flex_col().items_center().justify_center().gap(px(8.));
            list = list.child(empty.child(icon(Icon::Search, 26., t.col(d.text3))).child(title).child(message));
        }
        for (ix, row) in palette.rows.iter().enumerate() {
            if ix == 0 || palette.rows[ix - 1].section != row.section {
                let label = sans(div(), &t, text_style::SUBHEADLINE, 600).flex_shrink_0().px(px(18.)).pt(px(12.)).pb(px(4.));
                list = list.child(label.text_color(t.col(d.text3)).child(SECTIONS[row.section]));
            }
            let item = &palette.items[row.section][row.item];
            let text = &item.title.text;
            let accent = HighlightStyle { color: Some(t.col(d.palette.accent)), ..Default::default() };
            let mut characters = text.char_indices().enumerate();
            let highlights: Vec<_> = row
                .positions
                .iter()
                .filter_map(|&position| characters.find(|(n, _)| *n == position).map(|(_, (at, c))| (at..at + c.len_utf8(), accent)))
                .collect();
            let title = StyledText::new(text.clone()).with_highlights(highlights);
            let line = div()
                .id(("palette-row", ix))
                .h(px(if is_frost { 30. } else { 36. }))
                .px(px(if is_frost { 10. } else { 8. }))
                .flex()
                .items_center()
                .gap(px(if is_frost { 8. } else { 10. }))
                .rounded(px(d.radii.row))
                .cursor_pointer().row_wash(self.hover_color())
                .when(ix == palette.highlighted, |r| r.bg(t.col(d.selection)))
                // Only a pointer that moves takes the highlight.
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(palette) = this.palette.as_mut().filter(|p| p.highlighted != ix) {
                        palette.highlighted = ix;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.choose_from_palette(ix, window, cx)))
                .child(div().w(px(if is_frost { 16. } else { 20. })).flex_shrink_0().flex().justify_center().child(icon(item.icon, 14., t.col(d.text2))))
                .child(sans(div().min_w_0().truncate(), &t, text_style::BODY, if is_frost { 400 } else { 500 }).text_color(t.col(d.text)).child(title))
                .child(div().flex_1().min_w(px(12.)))
                .children(item.detail.as_ref().map(|detail| {
                    sans(div().max_w(px(220.)).flex_shrink_0().truncate(), &t, text_style::CALLOUT, 400).text_color(t.col(d.text3)).child(detail.clone())
                }))
                .children(item.is_checked.then(|| icon(Icon::Check, 12., t.col(d.palette.accent))))
                .children(item.shortcut.as_ref().map(|keys| self.key_cap(keys)));
            list = list.child(div().flex_shrink_0().px(px(8.)).py(px(1.)).child(line));
        }

        let hint = |keys: &[&str], label: &'static str| {
            let label = sans(div().pl(px(2.)), &t, text_style::SUBHEADLINE, 400).text_color(t.col(d.text3)).child(label);
            div().flex().items_center().gap(px(4.)).children(keys.iter().map(|k| self.key_cap(k))).child(label)
        };
        let footer = div()
            .h(px(footer_height))
            .flex_shrink_0()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(14.))
            .child(hint(&["↑", "↓"], "Navigate"))
            .child(hint(&["Enter"], "Open"))
            .child(hint(&["Esc"], "Close"));
        let height = header_height + 1. + results_height + 1. + footer_height;
        let card = div()
            .id("command-palette")
            .occlude()
            .w(px(width))
            .h(px(height))
            .mt(px(((self.window_height - height) / 4.).max(16.)))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(d.radii.card))
            .bg(t.col(d.background))
            .border_1()
            .border_color(t.col(d.line))
            .shadow(card_shadow(&t))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(hairline())
            .child(list)
            .child(hairline())
            .child(footer);
        let close = cx.listener(|this, _, _, cx| {
            this.palette = None;
            cx.notify();
        });
        Some(div().id("palette-layer").occlude().absolute().inset_0().flex().justify_center().items_start().on_mouse_down(MouseButton::Left, close).child(card).into_any_element())
    }
}
