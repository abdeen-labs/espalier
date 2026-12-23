// Worktrees: their group in the repository popover, the sheets that add and
// rename one, and deleting one (the Mac app's Worktrees folder). A
// repository keeps one place in the list, whose folder is the worktree in
// use. The branches the app rewrote, which a push has to force, are here
// too (ForcePushState).

use std::path::{Path, PathBuf};

use espalier_git::{
    add_worktree, is_ancestor, remove_worktree, rename_worktree, same_folder, sanitized_ref_name, split_upstream, ExecOptions, GitError, Worktree,
    WorktreeBranch,
};
use espalier_theme::text_style;
use gpui::{div, prelude::*, px, AnyElement, Context, Div, Entity, Focusable, SharedString, Window};

use crate::branches::{describe_branch_error, Notice, Sheet};
use crate::discarding::Confirmed;
use crate::home::Popover;
use crate::icons::{icon, Icon};
use crate::menu::{MenuAction, MenuEntry};
use crate::store::default_location;
use crate::style::{mono, sans, ThemeExt};
use crate::text_field::{FieldEvent, FieldLook, TextField};
use crate::views::MainWindow;

/// "Add Worktree": its name, the folder it goes in, and its branch, which
/// takes the worktree's name when it's left empty.
pub struct AddWorktreeSheet {
    pub name: Entity<TextField>,
    pub directory: Entity<TextField>,
    pub branch: Entity<TextField>,
}

/// What the Add Worktree sheet's fields come to.
struct AddFacts {
    path: Option<PathBuf>,
    path_problem: Option<String>,
    branch: Option<WorktreeBranch>,
    /// Whether it's an error, and what it says.
    branch_message: Option<(bool, String)>,
    placeholder: String,
}

/// A branch's rewrite in progress: where it and its upstream were when it
/// started.
#[derive(Clone, Debug)]
pub struct RewriteStart {
    branch: String,
    tip: String,
    upstream_tip: String,
}

/// The worktrees' leaf.
const WORKTREES: espalier_theme::Dynamic = espalier_theme::Dynamic::fixed(0x3E9A57, 0x338448);
const SUGGESTIONS: usize = 10;

/// A worktree's branch, or its commit's short name.
fn worktree_detail(worktree: &Worktree) -> String {
    worktree.branch_name().map_or_else(|| worktree.head.chars().take(7).collect(), str::to_string)
}

impl MainWindow {
    pub(crate) fn worktrees(&self) -> &[Worktree] {
        self.snapshot.as_ref().map_or(&[], |s| &s.worktrees)
    }

    /// Moves this repository to the worktree at `path`.
    pub(crate) fn switch_worktree(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.popover = None;
        self.store.move_repository(&self.path, &path);
        self.show_repository(path, cx);
    }

    pub(crate) fn open_worktree(&mut self, worktree: &Worktree, cx: &mut Context<Self>) {
        self.popover = None;
        if worktree.is_missing() {
            self.request_remove_worktree(worktree.path.clone(), None, cx);
        } else if !same_folder(&worktree.path, &self.path) && self.busy.is_none() {
            self.switch_worktree(worktree.path.clone(), cx);
        }
        cx.notify();
    }

    // MARK: Adding

    /// Opens Add Worktree, for the branch `reference` names in full when
    /// one is given.
    pub(crate) fn open_add_worktree(&mut self, reference: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        let Ok(s) = &self.snapshot else { return };
        let branch = reference.and_then(|r| s.branch_at(r)).map(|(n, _)| n.to_string());
        // A repository's own name, whichever worktree is in use.
        let repository = self.worktrees().iter().find(|w| w.is_main).map_or(s.name.clone(), Worktree::name);
        let short = reference.and_then(|r| s.checkout_target(r)).map(|t| t.local_name().to_string());
        let name = short.map(|b| format!("{repository}-{b}").replace('/', "-")).unwrap_or_default();
        let directory = self.store.last_clone_location.clone().unwrap_or_else(default_location);
        let look = FieldLook::body(&self.theme);
        let field = |placeholder: &'static str, text: String, cx: &mut Context<Self>| {
            let look = look.clone();
            let field = cx.new(|cx| {
                let mut field = TextField::new(cx, placeholder, false, look);
                field.set_text(&text, cx);
                field
            });
            cx.subscribe(&field, |this, _, event, cx| match event {
                FieldEvent::DeleteBeforeStart | FieldEvent::Key(_) => {}
                FieldEvent::Submit => this.confirm_sheet(cx),
                FieldEvent::Changed | FieldEvent::Next => cx.notify(),
            })
            .detach();
            field
        };
        let name = field("Worktree name", name, cx);
        let directory = field("Folder", directory.to_string_lossy().into_owned(), cx);
        let branch = field("Branch name", branch.unwrap_or_default(), cx);
        let handle = name.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.sheet = Some(Sheet::AddWorktree(AddWorktreeSheet { name, directory, branch }));
        cx.notify();
    }

    fn resolve_worktree_branch(&self, name: &str) -> Option<WorktreeBranch> {
        let s = self.snapshot.as_ref().ok()?;
        let locals: Vec<_> = s
            .branches
            .iter()
            .map(|b| (b.name.clone(), b.upstream.as_deref().map(|u| u.trim_start_matches("refs/remotes/").to_string())))
            .collect();
        let remotes: Vec<_> = s.remote_branches.iter().map(|(n, _)| (n.clone(), split_upstream(n, &s.remotes).1)).collect();
        Some(WorktreeBranch::resolve(name, &locals, &remotes))
    }

    fn add_facts(&self, sheet: &AddWorktreeSheet, cx: &gpui::App) -> AddFacts {
        let text = |f: &Entity<TextField>| f.read(cx).text().to_string();
        let (name, directory, typed) = (text(&sheet.name), text(&sheet.directory), text(&sheet.branch));
        let path = (!name.trim().is_empty() && !directory.trim().is_empty()).then(|| Path::new(directory.trim()).join(name.trim()));
        let path_problem = path.as_deref().and_then(|p| {
            if !p.is_absolute() {
                return Some("Choose the folder for the worktree by its full path.".to_string());
            }
            let is_free = match std::fs::read_dir(p) {
                Ok(mut items) => items.next().is_none(),
                Err(_) => p.symlink_metadata().is_err(),
            };
            (!is_free).then(|| format!("There's already a file or folder at {}.", p.display()))
        });
        let placeholder = sanitized_ref_name(&name);
        let sanitized = sanitized_ref_name(&typed);
        let effective = if sanitized.is_empty() { placeholder.clone() } else { sanitized.clone() };
        let branch = if effective.is_empty() { None } else { self.resolve_worktree_branch(&effective) };
        let conflict = match &branch {
            Some(WorktreeBranch::New(new) | WorktreeBranch::Remote { name: new, .. }) => self.snapshot.as_ref().ok().and_then(|s| {
                let conflict = espalier_git::ref_name_conflict(new, s.branches.iter().map(|b| b.name.as_str()))?;
                Some(if conflict.is_same_name {
                    format!("A branch named {} already exists.", conflict.existing)
                } else {
                    format!("A branch named {} already exists, so {new} can't be used.", conflict.existing)
                })
            }),
            _ => None,
        };
        let branch_message = if !typed.is_empty() && sanitized.is_empty() {
            Some((true, format!("{typed} is not a valid name.")))
        } else if typed.is_empty() && !name.trim().is_empty() && placeholder.is_empty() {
            Some((true, format!("{name} is not a valid name.")))
        } else if let Some(conflict) = conflict {
            Some((true, conflict))
        } else {
            match &branch {
                Some(WorktreeBranch::Existing(name)) => Some((false, format!("Will check out existing branch {name}."))),
                Some(WorktreeBranch::Remote { remote_name, .. }) => Some((false, format!("Will check out remote branch {remote_name}."))),
                _ if !typed.is_empty() && sanitized != typed => Some((false, format!("Will be created as {sanitized}."))),
                _ => None,
            }
        };
        AddFacts { path, path_problem, branch, branch_message, placeholder }
    }

    pub(crate) fn can_add_worktree(&self, sheet: &AddWorktreeSheet, cx: &gpui::App) -> bool {
        let facts = self.add_facts(sheet, cx);
        facts.path.is_some() && facts.path_problem.is_none() && facts.branch.is_some() && !facts.branch_message.is_some_and(|(is_error, _)| is_error)
    }

    pub(crate) fn add_worktree_now(&mut self, sheet: AddWorktreeSheet, cx: &mut Context<Self>) {
        let facts = self.add_facts(&sheet, cx);
        let (Some(path), Some(branch)) = (facts.path, facts.branch) else { return };
        let label = format!("Creating worktree {}", path.file_name().unwrap_or_default().to_string_lossy());
        self.run(label, cx, move |rt, repository, opts| add_worktree(rt, repository, &path, &branch, opts), move |this, result| match result {
            Ok(worktree) => this.next_worktree = Some(worktree.path),
            Err(error) => {
                // The sheet comes back with what was typed.
                this.sheet = Some(Sheet::AddWorktree(sheet));
                this.notice = Some(Notice::error(describe_branch_error(&error)));
            }
        });
    }

    pub(crate) fn add_worktree_content(&self, sheet: &AddWorktreeSheet, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let facts = self.add_facts(sheet, cx);
        let label = |text: &'static str| sans(div().w(px(112.)).flex_shrink_0(), &t, text_style::BODY, 500).text_color(t.col(d.text2)).child(text);
        let field_box = |field: &Entity<TextField>, placeholder: Option<String>| {
            div()
                .flex_1()
                .min_w_0()
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .relative()
                .rounded(px(d.radii.small))
                .bg(t.col(d.quiet))
                .border_1()
                .border_color(t.col(d.line2))
                .child(div().flex_1().min_w_0().overflow_hidden().child(field.clone()))
                .children(placeholder.map(|p| {
                    // The name an empty field takes, over the field's own prompt.
                    sans(div().absolute().left(px(10.)).right(px(10.)).truncate().bg(t.col(d.quiet)), &t, text_style::BODY, 400).text_color(t.col(d.text3)).child(p)
                }))
        };
        let row = |name: &'static str, field: Div| div().flex().items_center().gap(px(10.)).child(label(name)).child(field);
        let message = |glyph: Icon, tint, color, text: String| div().pl(px(122.)).child(self.icon_line(glyph, tint, color, text));
        let error = |text: String| message(Icon::StatusInvalid, d.delete, d.delete, text);
        let typed = sheet.branch.read(cx).text().to_string();
        let implied = (typed.is_empty() && !facts.placeholder.is_empty()).then(|| facts.placeholder.clone());
        let branch_row = row("Branch Name", field_box(&sheet.branch, implied)).relative().children(self.branch_suggestions(&typed, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(row("Worktree Name", field_box(&sheet.name, None)))
            .child(
                row("Local Path", field_box(&sheet.directory, None)).child(
                    self.small_button("choose-folder", "Choose…").h(px(28.)).on_click(cx.listener(|this, _, _, cx| this.choose_sheet_folder(cx))),
                ),
            )
            .children(facts.path_problem.clone().map(error))
            .child(branch_row)
            .children(facts.branch_message.map(|(is_error, text)| if is_error { error(text) } else { message(Icon::Info, d.text3, d.text2, text) }))
            .children(facts.path.map(|p| {
                sans(div(), &t, 11., 400).text_color(t.col(d.text3)).child(format!("Worktree will be created at {}.", p.display()))
            }))
    }

    /// The branches whose names have what's typed, under the field.
    fn branch_suggestions(&self, typed: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.snapshot.as_ref().ok()?;
        let query = typed.to_lowercase();
        let names = || s.branches.iter().map(|b| &b.name).chain(s.remote_branches.iter().map(|(n, _)| n));
        if query.is_empty() || names().any(|n| n == typed) {
            return None;
        }
        let matching: Vec<String> = names().filter(|n| n.to_lowercase().contains(&query)).take(SUGGESTIONS).cloned().collect();
        if matching.is_empty() {
            return None;
        }
        let t = self.theme;
        let d = &t.definition;
        let mut list = div()
            .id("branch-suggestions")
            .absolute()
            .top(px(32.))
            .left(px(122.))
            .right_0()
            .p(px(5.))
            .max_h(px(150.))
            .overflow_y_scroll()
            .rounded(px(d.radii.small + 4.))
            .bg(t.col(d.background))
            .border_1()
            .border_color(t.col(d.line))
            .shadow(crate::style::card_shadow(&t))
            .occlude();
        for name in matching {
            let chosen = name.clone();
            list = list.child(
                sans(div(), &t, text_style::BODY, 400)
                    .id(SharedString::from(format!("suggest:{name}")))
                    .h(px(26.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(d.radii.small))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.col(d.selection)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Sheet::AddWorktree(sheet)) = &this.sheet {
                            sheet.branch.clone().update(cx, |f, cx| f.set_text(&chosen, cx));
                        }
                        cx.notify();
                    }))
                    .child(div().truncate().child(name)),
            );
        }
        Some(gpui::deferred(list).into_any_element())
    }

    // MARK: Renaming

    pub(crate) fn open_rename_worktree(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        let current = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if let Some(name) = self.name_field("Worktree name", window, cx) {
            name.update(cx, |field, cx| field.set_text(&current, cx));
            self.sheet = Some(Sheet::RenameWorktree { name, path });
            cx.notify();
        }
    }

    /// Why a worktree can't have the typed name.
    pub(crate) fn worktree_name_problem(path: &Path, name: &str) -> Option<String> {
        if name.contains(['/', '\\']) {
            return Some("Worktree names can't contain “/” or “\\”.".into());
        }
        let current = path.file_name().unwrap_or_default().to_string_lossy();
        // A rename that only changes case finds the folder itself.
        let is_taken = !name.trim().is_empty() && name.to_lowercase() != current.to_lowercase() && path.with_file_name(name).symlink_metadata().is_ok();
        is_taken.then(|| format!("The name “{name}” is already taken. Choose a different name."))
    }

    pub(crate) fn rename_worktree_now(&mut self, path: PathBuf, name: String, cx: &mut Context<Self>) {
        let is_current = same_folder(&path, &self.path);
        let label = format!("Renaming {}", path.file_name().unwrap_or_default().to_string_lossy());
        self.run(label, cx, move |rt, repository, opts| rename_worktree(rt, repository, &path, &name, opts), move |this, result| match result {
            Ok(moved) if is_current => this.next_worktree = Some(moved),
            Ok(_) => {}
            Err(error) => this.notice = Some(Notice::error(describe_branch_error(&error))),
        });
    }

    // MARK: Deleting

    /// Asks before deleting a worktree. `for_branch`, a full ref, is checked
    /// out once a missing worktree that holds it is gone.
    pub(crate) fn request_remove_worktree(&mut self, path: PathBuf, for_branch: Option<String>, cx: &mut Context<Self>) {
        self.popover = None;
        let Some(worktree) = self.worktrees().iter().find(|w| same_folder(&w.path, &path)) else { return };
        let (name, is_missing) = (worktree.name(), worktree.is_missing());
        let (title, message, button) = match (&for_branch, is_missing) {
            (Some(_), true) => {
                let branch = worktree.branch_name().unwrap_or_default();
                (
                    "Remove Missing Worktree?",
                    format!("{branch} is checked out in the worktree {name}, whose folder no longer exists. Removing the worktree lets you check out {branch} here."),
                    "Remove and Check Out",
                )
            }
            (_, true) => ("Remove Missing Worktree?", format!("The folder for the worktree {name} no longer exists."), "Remove"),
            _ => ("Delete Worktree?", format!("Are you sure you want to delete the worktree {name}?"), "Delete"),
        };
        let action = Confirmed::RemoveWorktree { path, force: false, is_missing, for_branch };
        self.ask(crate::branches::Question { title: title.into(), message, button: button.into(), action }, cx);
    }

    pub(crate) fn remove_worktree_now(&mut self, path: PathBuf, force: bool, is_missing: bool, for_branch: Option<String>, cx: &mut Context<Self>) {
        let is_current = same_folder(&path, &self.path);
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let target = path.clone();
        self.run(
            format!("Deleting worktree {name}"),
            cx,
            move |rt, repository, opts| remove_worktree(rt, repository, &target, force, is_missing, opts),
            move |this, result| match result {
                Ok(main) => {
                    if is_current {
                        this.next_worktree = Some(main);
                    }
                    this.next_checkout = for_branch;
                }
                // Git keeps a worktree with changes unless it's forced.
                Err(error @ GitError::Failed { .. }) if !force => {
                    this.sheet = Some(Sheet::Confirm {
                        title: "Delete Worktree Failed".into(),
                        message: format!("Couldn't delete the worktree {name}.\n\n{}", describe_branch_error(&error)),
                        button: "Delete Anyway".into(),
                        action: Confirmed::RemoveWorktree { path, force: true, is_missing, for_branch },
                        alternative: None,
                    });
                }
                Err(error) => this.notice = Some(Notice::error(describe_branch_error(&error))),
            },
        );
    }

    // MARK: The popover's group

    pub(crate) fn worktree_menu(&self, worktree: &Worktree) -> Vec<MenuEntry> {
        let can_change = worktree.can_change() && self.busy.is_none();
        let item = |label: &str, action| if can_change { MenuEntry::item(label, action) } else { MenuEntry::disabled(label, action) };
        let path = worktree.path.clone();
        vec![
            item("Rename Worktree…", MenuAction::RenameWorktree(path.clone())),
            MenuEntry::item("Copy Worktree Name", MenuAction::Copy(worktree.name())),
            MenuEntry::item("Copy Worktree Path", MenuAction::Copy(path.display().to_string())),
            MenuEntry::item("Show in Explorer", MenuAction::ShowInExplorer(path.clone())),
            MenuEntry::Separator,
            item("Delete Worktree…", MenuAction::DeleteWorktree(path)),
        ]
    }

    /// The worktrees the popover lists: with more than one, or when asked
    /// for.
    pub(crate) fn listed_worktrees(&self, filter: &str, revealed: bool) -> Vec<&Worktree> {
        let all = self.worktrees();
        if all.len() < 2 && !revealed && !(self.store.preferences.always_shows_worktrees && !all.is_empty()) {
            return Vec::new();
        }
        let matches = |w: &&Worktree| filter.is_empty() || w.name().to_lowercase().contains(filter) || worktree_detail(w).to_lowercase().contains(filter);
        all.iter().filter(matches).collect()
    }

    /// The Worktrees group's label: a title, or Frost's group label.
    pub(crate) fn worktrees_label(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let d = &t.definition;
        let label = self.picker_label("Worktrees", icon(Icon::Worktrees, 12., t.col(d.text3)));
        let label = if d.is_frost() { label } else { label.font_weight(gpui::FontWeight(700.)) };
        label.child(
            div()
                .id("new-worktree")
                .cursor_pointer()
                .tooltip(crate::tooltip::tooltip(&t, "New Worktree…"))
                .on_click(cx.listener(|this, _, window, cx| this.open_add_worktree(None, window, cx)))
                .child(icon(Icon::Plus, 14., t.col(d.text3))),
        )
    }

    pub(crate) fn worktree_row(&self, worktree: &Worktree, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let d = &t.definition;
        let is_current = same_folder(&worktree.path, &self.path);
        let (opened, menu) = (worktree.clone(), worktree.clone());
        let mark = if worktree.is_missing() {
            div().w(px(15.)).flex().justify_center().child(icon(Icon::StatusUnknown, 13., t.col(d.text3)))
        } else {
            self.branch_dot(WORKTREES, is_current)
        };
        let detail_text = div().flex_shrink(2.).min_w_0().truncate();
        let detail_text = if worktree.branch.is_some() { sans(detail_text, &t, 12., 400) } else { mono(detail_text, &t, 11., 400) };
        let path = worktree.path.display();
        let tip = match (worktree.is_locked, worktree.is_missing()) {
            (true, _) => format!("{path}\nThis worktree is locked."),
            (_, true) => format!("{path}\nThis worktree's folder no longer exists."),
            _ => path.to_string(),
        };
        self.picker_row(format!("worktree:{path}"), crate::repository_popover::RowId::Worktree(worktree.path.clone()), cx)
            .when(self.menu.is_none(), |r| r.tooltip(crate::tooltip::tooltip(&t, tip)))
            .on_click(cx.listener(move |this, _, _, cx| this.open_worktree(&opened, cx)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    let entries = this.worktree_menu(&menu);
                    this.open_menu(event.position, entries, cx);
                }),
            )
            .child(mark)
            .child(
                sans(div().flex_1().min_w_0().truncate(), &t, text_style::BODY, if is_current { 600 } else { 400 })
                    .text_color(t.col(d.text))
                    .child(worktree.name()),
            )
            .children(worktree.is_locked.then(|| icon(Icon::Locked, 11., t.col(d.text3))))
            .child(detail_text.text_color(t.col(d.text3)).child(worktree_detail(worktree)))
            .into_any_element()
    }

    /// A repository's right-click menu in the popover.
    pub(crate) fn repository_menu(&self, path: &Path) -> Vec<MenuEntry> {
        let is_missing = !path.join(".git").exists();
        let has_alias = self.store.record(path).is_some_and(|r| r.alias.is_some());
        let item = |label: &str, action, enabled: bool| if enabled { MenuEntry::item(label, action) } else { MenuEntry::disabled(label, action) };
        let path = path.to_path_buf();
        let web = self.store.repositories.iter().find(|r| crate::store::same_path(&r.path, &path)).and_then(|r| r.remote.as_deref());
        let web = web.and_then(espalier_git::parse_remote).filter(|r| r.hostname == "github.com");
        let url = web.as_ref().map(|r| format!("https://github.com/{}/{}", r.owner, r.name)).unwrap_or_default();
        let alias = if has_alias { "Change Alias…" } else { "Create Alias…" };
        let mut entries = vec![MenuEntry::item(alias, MenuAction::RepositoryAlias(path.clone()))];
        entries.extend(has_alias.then(|| MenuEntry::item("Remove Alias", MenuAction::RemoveAlias(path.clone()))));
        entries.extend([
            item("Show Worktrees", MenuAction::ShowWorktrees(path.clone()), !is_missing),
            item("New Worktree…", MenuAction::NewWorktree { repository: Some(path.clone()), branch: None }, !is_missing),
        ]);
        entries.extend((!is_missing).then(|| MenuEntry::item("Repository Settings…", MenuAction::RepositorySettings(path.clone()))));
        let (shell, editor) = (self.shell(), self.editor());
        let open_in = |tool: &Option<crate::integrations::Tool>, other: &str| format!("Open in {}", tool.as_ref().map_or(other, |t| &t.name));
        let removal = if is_missing || !self.store.preferences.confirm.remove_repository { "Remove" } else { "Remove…" };
        entries.extend([
            MenuEntry::item("Copy Repository Name", MenuAction::Copy(path.file_name().unwrap_or_default().to_string_lossy().into_owned())),
            MenuEntry::item("Copy Repository Path", MenuAction::Copy(path.display().to_string())),
            MenuEntry::Separator,
            item("View on GitHub", MenuAction::OpenUrl(url), web.is_some()),
            item(&open_in(&shell, "Shell"), MenuAction::OpenInShell(path.clone()), !is_missing && shell.is_some()),
            item("Show in Explorer", MenuAction::ShowInExplorer(path.clone()), !is_missing),
            item(&open_in(&editor, "External Editor"), MenuAction::OpenInEditor(path.clone()), !is_missing && editor.is_some()),
            MenuEntry::Separator,
            MenuEntry::item(removal, MenuAction::RemoveRepository(path)),
        ]);
        entries
    }

    pub(crate) fn request_remove_repository(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !path.join(".git").exists() {
            self.remove_repository(&path, cx);
            return;
        }
        self.popover = None;
        let name = self.store.display_name(&path);
        self.ask(crate::branches::Question {
            title: "Remove Repository?".into(),
            message: match self.watched_folder_of(&path) {
                Some(folder) => format!("Remove “{name}” from Espalier? It's in “{}”, a folder Espalier watches, and stays removed until you add it again.", self.folder_name(folder)),
                None => format!("Remove “{name}” from Espalier?"),
            },
            button: "Remove".into(),
            action: Confirmed::RemoveRepository(path),
        }, cx);
    }

    pub(crate) fn show_worktrees(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::store::same_path(&path, &self.path) && !self.open_repository(&path, cx) {
            return;
        }
        self.popover = None;
        self.toggle_repository_popover(window, cx);
        if let Some(Popover::Repositories(list)) = &mut self.popover {
            list.reveals_worktrees = true;
        }
        self.highlight_open_repository(cx);
    }

    // MARK: Rewritten branches

    fn upstream_tip(&self, branch: &str) -> Option<String> {
        self.snapshot.as_ref().ok()?.upstream_tips.get(branch).cloned()
    }

    /// Notes where the current branch is before the app rewrites it. A
    /// rewrite that stopped for conflicts keeps its start.
    pub(crate) fn begin_rewrite(&mut self) {
        let Ok(s) = &self.snapshot else { return };
        if s.in_progress.is_some() {
            return;
        }
        let (Some(branch), Some(tip)) = (s.status.current_branch.clone(), s.status.current_tip.clone()) else { return };
        self.rewrite = self.upstream_tip(&branch).map(|upstream_tip| RewriteStart { branch, tip, upstream_tip });
    }

    /// Once a rewrite is done, remembers that pushing the branch has to
    /// replace the upstream it was pushed to. Only when the branch had all
    /// of the upstream before, so forcing drops nothing the user never had.
    pub(crate) fn finish_rewrite(&mut self) {
        let (Ok(s), Some(start)) = (self.snapshot.clone(), &self.rewrite) else { return };
        if s.in_progress.is_some() {
            return;
        }
        let start = start.clone();
        self.rewrite = None;
        let tip = s.branches.iter().find(|b| b.name == start.branch).map(|b| b.tip.clone());
        let Some(runtime) = self.runtime.clone().filter(|_| tip.is_some_and(|t| t != start.tip)) else { return };
        let had_all = is_ancestor(&runtime, &self.path, &start.upstream_tip, &start.tip, &ExecOptions::default()).unwrap_or(false);
        if let Some(record) = self.store.record_mut(&self.path) {
            if had_all {
                record.rewritten.insert(start.branch, start.upstream_tip);
            } else {
                record.rewritten.remove(&start.branch);
            }
            self.store.save();
        }
    }

    /// The upstream's commit a rewritten branch replaces, while the
    /// upstream is still there.
    pub(crate) fn rewrite_lease(&self, branch: &str) -> Option<String> {
        let recorded = self.store.record(&self.path)?.rewritten.get(branch)?.clone();
        (self.upstream_tip(branch).as_ref() == Some(&recorded)).then_some(recorded)
    }

    pub(crate) fn request_force_push(&mut self, cx: &mut Context<Self>) {
        let Some(upstream) = self.snapshot.as_ref().ok().and_then(|s| s.status.current_upstream_branch.clone()) else { return };
        self.ask(crate::branches::Question {
            title: "Force Push?".into(),
            message: format!("Force pushing rewrites the history of {upstream}. Anyone working on this branch will need to reset their local branch to match it."),
            button: "Force Push".into(),
            action: Confirmed::ForcePush,
        }, cx);
    }

    pub(crate) fn force_push_now(&mut self, cx: &mut Context<Self>) {
        let Ok(s) = self.snapshot.clone() else { return };
        let (Some(branch), Some(upstream)) = (s.status.current_branch.clone(), s.status.current_upstream_branch.clone()) else { return };
        let (remote, remote_branch) = split_upstream(&upstream, &s.remotes);
        // The commit History shows as the upstream's, not one fetched since.
        let lease = self.upstream_tip(&branch);
        let pushed = branch.clone();
        self.run(
            format!("Pushing to {remote}"),
            cx,
            move |rt, path, opts| espalier_git::force_push(rt, path, &remote, &branch, &remote_branch, lease.as_deref(), opts),
            move |this, result| match result {
                Ok(()) => {
                    if let Some(record) = this.store.record_mut(&this.path.clone()) {
                        record.rewritten.remove(&pushed);
                    }
                    this.store.save();
                }
                Err(error) => this.notice = Some(Notice::error(espalier_git::describe_error(&error))),
            },
        );
    }

    /// The arrow beside the sync button: what else it can do.
    pub(crate) fn sync_menu(&self) -> Vec<MenuEntry> {
        use espalier_git::SyncAction;
        let mut entries = Vec::new();
        let action = self.sync_action();
        if let Some(SyncAction::PublishBranch { remote } | SyncAction::Push { remote, .. } | SyncAction::Pull { remote, .. } | SyncAction::ForcePush { remote, .. }) = &action {
            entries.push(MenuEntry::choice(&format!("Fetch {remote}"), &format!("Fetch the latest changes from {remote}"), false, MenuAction::Fetch));
        }
        if let Some(SyncAction::Pull { remote, ahead: 1.., .. }) = &action {
            let description = format!("Overwrite any changes on {remote} with your local changes");
            entries.push(MenuEntry::choice(&format!("Force Push {remote}…"), &description, false, MenuAction::ForcePush));
        }
        entries
    }
}
