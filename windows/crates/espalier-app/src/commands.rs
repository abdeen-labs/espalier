// The app's commands (MenuCatalog.swift, ActionID.swift): the menus behind
// the toolbar's menu button, their shortcuts, and the Keyboard Shortcuts
// sheet. The Mac's Command is Ctrl here, and its Option is Alt.

use espalier_git::SyncAction;
use gpui::{div, prelude::*, px, Context, Div, Focusable, KeyBinding, Window};

use crate::branch_place::MergeMethod;
use crate::branches::{Notice, Question, Sheet};
use crate::diff_images::ImageDiffType;
use crate::discarding::Confirmed;
use crate::integrations;
use crate::menu::{MenuAction, MenuEntry};
use crate::repo::HistoryScope;
use crate::style::{sans, ThemeExt};
use crate::text_field::Edit;
use crate::views::{MainWindow, Place};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    NewRepository,
    AddLocalRepository,
    CloneRepository,
    Settings,
    Quit,
    Edit(Edit),
    ShowChanges,
    ReviewChanges,
    ShowHistory,
    NextPlace,
    PreviousPlace,
    ToggleSidebar,
    ToggleInspector,
    FilterSidebar,
    Search,
    FindInDiff,
    NextMatch,
    PreviousMatch,
    FindSelection,
    SplitDiff,
    HideWhitespace,
    WrapLines,
    Scope(HistoryScope),
    Bigger,
    Smaller,
    ActualSize,
    FirstParent,
    SecondParent,
    Child,
    Push,
    ForcePush,
    Pull,
    Fetch,
    StashAll,
    DiscardAll,
    SwitchRepository,
    RemoveRepository,
    RepositorySettings,
    Alias,
    RemoveAlias,
    PublishRepository,
    OpenInEditor,
    OpenWith,
    OpenInTerminal,
    ShowInExplorer,
    NewWorktree,
    ShowWorktrees,
    NewBranch,
    RenameBranch,
    DeleteBranch,
    Commit,
    GenerateMessage,
    GoToMessage,
    Amend,
    UndoCommit,
    ResetToCommit,
    RevertCommit,
    CheckOutCommit,
    BranchFromCommit,
    CreateTag,
    CherryPick,
    Squash,
    Reorder,
    CopySha,
    Delete,
    CopyPath,
    ViewOnGitHub,
    CreateIssue,
    CompareOnGitHub,
    ViewBranchOnGitHub,
    AllWork,
    MarkViewed,
    PreviewPullRequest,
    CreatePullRequest,
    ViewCommitOnGitHub,
    ReportIssue,
    KeyboardShortcuts,
    InstallCommandLineTool,
    ShowLogs,
    About,
    Home,
    WatchFolder,
    CommandPalette,
    SwitchBranch,
    UpdateFromDefault,
    CompareToBranch,
    Integrate(MergeMethod),
    StashedChanges,
    ImageDiff(ImageDiffType),
    Back,
    Forward,
    GoToCommit,
}

use Command as C;

/// A row of a menu: a command with its shortcut, or a line between groups.
type Row = Option<(Command, Option<&'static str>)>;

const LINE: Row = None;

const fn row(command: Command) -> Row {
    Some((command, None))
}

const fn keyed(command: Command, key: &'static str) -> Row {
    Some((command, Some(key)))
}

const MENUS: [(&str, &[Row]); 8] = [
    (
        "File",
        &[
            keyed(C::NewRepository, "ctrl-n"),
            keyed(C::AddLocalRepository, "ctrl-o"),
            row(C::WatchFolder),
            keyed(C::CloneRepository, "ctrl-shift-o"),
            LINE,
            keyed(C::Settings, "ctrl-,"),
            row(C::InstallCommandLineTool),
            LINE,
            row(C::Quit),
        ],
    ),
    (
        "Edit",
        &[
            keyed(C::Edit(Edit::Undo), "ctrl-z"),
            keyed(C::Edit(Edit::Redo), "ctrl-y"),
            LINE,
            keyed(C::Edit(Edit::Cut), "ctrl-x"),
            keyed(C::Edit(Edit::Copy), "ctrl-c"),
            keyed(C::Edit(Edit::Paste), "ctrl-v"),
            keyed(C::Delete, "delete"),
            keyed(C::Edit(Edit::SelectAll), "ctrl-a"),
            LINE,
            keyed(C::CopyPath, "ctrl-alt-c"),
            LINE,
            keyed(C::FindInDiff, "ctrl-f"),
            keyed(C::NextMatch, "ctrl-g"),
            keyed(C::PreviousMatch, "ctrl-shift-g"),
            keyed(C::FindSelection, "ctrl-e"),
        ],
    ),
    (
        "View",
        &[
            keyed(C::ShowChanges, "ctrl-1"),
            keyed(C::ShowHistory, "ctrl-2"),
            keyed(C::NextPlace, "ctrl-tab"),
            keyed(C::PreviousPlace, "ctrl-shift-tab"),
            LINE,
            keyed(C::ToggleSidebar, "ctrl-s"),
            keyed(C::ToggleInspector, "ctrl-alt-i"),
            keyed(C::FilterSidebar, "ctrl-alt-j"),
            keyed(C::Search, "ctrl-alt-f"),
            keyed(C::CommandPalette, "ctrl-k"),
            LINE,
            row(C::SplitDiff),
            row(C::HideWhitespace),
            row(C::WrapLines),
            row(C::ImageDiff(ImageDiffType::TwoUp)),
            row(C::ImageDiff(ImageDiffType::Swipe)),
            row(C::ImageDiff(ImageDiffType::OnionSkin)),
            row(C::ImageDiff(ImageDiffType::Difference)),
            LINE,
            row(C::Scope(HistoryScope::CurrentBranch)),
            row(C::Scope(HistoryScope::LocalBranches)),
            row(C::Scope(HistoryScope::AllBranches)),
            keyed(C::StashedChanges, "ctrl-h"),
            keyed(C::MarkViewed, "ctrl-alt-v"),
            LINE,
            keyed(C::Bigger, "ctrl-="),
            keyed(C::Smaller, "ctrl--"),
            keyed(C::ActualSize, "ctrl-0"),
        ],
    ),
    ("Go", &[keyed(C::Home, "ctrl-alt-h"), keyed(C::Back, "ctrl-["), keyed(C::Forward, "ctrl-]"), LINE, keyed(C::GoToCommit, "ctrl-shift-j"), keyed(C::FirstParent, "ctrl-alt-down"), keyed(C::SecondParent, "ctrl-alt-shift-down"), keyed(C::Child, "ctrl-alt-up")]),
    (
        "Repository",
        &[
            keyed(C::Push, "ctrl-p"),
            row(C::ForcePush),
            keyed(C::Pull, "ctrl-shift-p"),
            keyed(C::Fetch, "ctrl-shift-t"),
            LINE,
            keyed(C::StashAll, "ctrl-shift-s"),
            keyed(C::DiscardAll, "ctrl-shift-backspace"),
            LINE,
            keyed(C::SwitchRepository, "ctrl-t"),
            keyed(C::RepositorySettings, "ctrl-alt-,"),
            row(C::Alias),
            row(C::RemoveAlias),
            row(C::RemoveRepository),
            LINE,
            keyed(C::OpenInEditor, "ctrl-shift-a"),
            keyed(C::OpenWith, "ctrl-alt-shift-a"),
            keyed(C::OpenInTerminal, "ctrl-`"),
            keyed(C::ShowInExplorer, "ctrl-shift-f"),
            keyed(C::ViewOnGitHub, "ctrl-alt-shift-g"),
            keyed(C::CreateIssue, "ctrl-i"),
            row(C::PublishRepository),
            LINE,
            keyed(C::NewWorktree, "ctrl-shift-w"),
            keyed(C::ShowWorktrees, "ctrl-alt-w"),
        ],
    ),
    (
        "Branch",
        &[
            keyed(C::SwitchBranch, "ctrl-b"),
            keyed(C::NewBranch, "ctrl-shift-n"),
            keyed(C::RenameBranch, "ctrl-shift-r"),
            keyed(C::DeleteBranch, "ctrl-shift-d"),
            LINE,
            keyed(C::UpdateFromDefault, "ctrl-shift-u"),
            keyed(C::CompareToBranch, "ctrl-shift-b"),
            keyed(C::Integrate(MergeMethod::Merge), "ctrl-shift-m"),
            keyed(C::Integrate(MergeMethod::Squash), "ctrl-shift-h"),
            keyed(C::Integrate(MergeMethod::Rebase), "ctrl-shift-e"),
            LINE,
            keyed(C::CompareOnGitHub, "ctrl-shift-c"),
            keyed(C::ViewBranchOnGitHub, "ctrl-alt-b"),
            LINE,
            keyed(C::AllWork, "ctrl-alt-a"),
            keyed(C::PreviewPullRequest, "ctrl-alt-p"),
            keyed(C::CreatePullRequest, "ctrl-r"),
        ],
    ),
    (
        "Commit",
        &[
            keyed(C::Commit, "ctrl-enter"),
            keyed(C::GenerateMessage, "ctrl-alt-g"),
            keyed(C::GoToMessage, "ctrl-j"),
            row(C::Amend),
            LINE,
            row(C::UndoCommit),
            row(C::ResetToCommit),
            row(C::RevertCommit),
            LINE,
            row(C::CheckOutCommit),
            row(C::BranchFromCommit),
            row(C::CreateTag),
            row(C::CherryPick),
            row(C::Squash),
            row(C::Reorder),
            LINE,
            row(C::CopySha),
            row(C::ViewCommitOnGitHub),
        ],
    ),
    ("Help", &[row(C::ReportIssue), row(C::KeyboardShortcuts), row(C::ShowLogs), LINE, row(C::About)]),
];

#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = espalier, no_json)]
struct RunCommand(usize, usize);

#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = espalier, no_json)]
pub(crate) struct CloseFront;

/// Presses the default button of the sheet in front.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = espalier, no_json)]
pub(crate) struct ConfirmFront;

/// "ctrl-shift-n" as Windows writes it: "Ctrl+Shift+N".
pub fn shortcut_label(key: &str) -> String {
    // A shortcut on the minus key ends in one of its own.
    let (rest, last) = key.strip_suffix("--").map_or_else(|| key.rsplit_once('-').unwrap_or(("", key)), |rest| (rest, "-"));
    let named = |part: &str| match part {
        "down" => "↓".to_string(),
        "up" => "↑".to_string(),
        "-" => "−".to_string(),
        part => part[..1].to_uppercase() + &part[1..],
    };
    rest.split('-').filter(|p| !p.is_empty()).map(named).chain([named(last)]).collect::<Vec<_>>().join("+")
}

/// The menu a command is in, and its shortcut as Windows writes it.
pub fn place_of(command: Command) -> (&'static str, Option<String>) {
    let found = MENUS.iter().find_map(|(menu, rows)| rows.iter().flatten().find(|(c, _)| *c == command).map(|(_, key)| (*menu, *key)));
    found.map_or(("", None), |(menu, key)| (menu, key.map(shortcut_label)))
}

impl Command {
    /// The menu within its menu the command is in.
    fn submenu(self) -> Option<&'static str> {
        match self {
            C::ImageDiff(_) => Some("Image Diff"),
            C::Scope(_) => Some("History"),
            _ => None,
        }
    }

    fn title(self) -> &'static str {
        match self {
            C::NewRepository => "New Repository…",
            C::AddLocalRepository => "Add Local Repository…",
            C::CloneRepository => "Clone Repository…",
            C::Settings => "Settings…",
            C::Quit => "Quit Espalier",
            C::Edit(edit) => edit.title(),
            C::ShowChanges => "Changes",
            C::ReviewChanges => "Review Changes",
            C::AllWork => "Show All Work",
            C::MarkViewed => "Mark Viewed",
            C::ShowHistory => "History",
            C::NextPlace => "Next Place",
            C::PreviousPlace => "Previous Place",
            C::ToggleSidebar => "Show Sidebar",
            C::ToggleInspector => "Show Inspector",
            C::FilterSidebar => "Filter Sidebar",
            C::Search => "Search",
            C::FindInDiff => "Find…",
            C::FindSelection => "Use Selection for Find",
            C::NextMatch => "Find Next",
            C::PreviousMatch => "Find Previous",
            C::SplitDiff => "Split Diff",
            C::HideWhitespace => "Hide Whitespace Changes",
            C::WrapLines => "Wrap Lines",
            C::Scope(scope) => scope.title(),
            C::Bigger => "Bigger",
            C::Smaller => "Smaller",
            C::ActualSize => "Actual Size",
            C::FirstParent => "First Parent",
            C::SecondParent => "Second Parent",
            C::Child => "Child",
            C::Push => "Push",
            C::ForcePush => "Force Push…",
            C::Pull => "Pull",
            C::Fetch => "Fetch",
            C::StashAll => "Stash All Changes",
            C::DiscardAll => "Discard All Changes…",
            C::SwitchRepository => "Switch Repository…",
            C::RemoveRepository => "Remove…",
            C::RepositorySettings => "Repository Settings…",
            C::Alias => "Create Alias…",
            C::RemoveAlias => "Remove Alias",
            C::PublishRepository => "Publish Repository…",
            C::OpenInEditor => "Open in External Editor",
            C::OpenWith => "Open With…",
            C::OpenInTerminal => "Open in Terminal",
            C::ShowInExplorer => "Show in Explorer",
            C::NewWorktree => "New Worktree…",
            C::ShowWorktrees => "Show Worktrees",
            C::NewBranch => "New Branch…",
            C::RenameBranch => "Rename…",
            C::DeleteBranch => "Delete…",
            C::Commit => "Commit Changes",
            C::GenerateMessage => "Generate Commit Message",
            C::GoToMessage => "Go to Commit Message",
            C::Amend => "Amend Last Commit",
            C::UndoCommit => "Undo Commit…",
            C::ResetToCommit => "Reset to Commit…",
            C::RevertCommit => "Revert Changes in Commit",
            C::CheckOutCommit => "Check Out Commit",
            C::BranchFromCommit => "Create Branch from Commit…",
            C::CreateTag => "Create Tag…",
            C::CherryPick => "Cherry-pick Commit…",
            C::Squash => "Squash Commits…",
            C::Reorder => "Reorder Commit",
            C::Delete => "Delete",
            C::CopyPath => "Copy Path",
            C::CopySha => "Copy SHA",
            C::ViewOnGitHub | C::ViewCommitOnGitHub => "View on GitHub",
            C::CreateIssue => "Create Issue on GitHub",
            C::CompareOnGitHub => "Compare on GitHub",
            C::ViewBranchOnGitHub => "View Branch on GitHub",
            C::PreviewPullRequest => "Preview Pull Request",
            C::CreatePullRequest => "Create Pull Request…",
            C::ReportIssue => "Report Issue…",
            C::KeyboardShortcuts => "Keyboard Shortcuts…",
            C::InstallCommandLineTool => "Install Command Line Tool…",
            C::ShowLogs => "Show Logs in Explorer",
            C::About => "About Espalier",
            C::Home => "Home",
            C::WatchFolder => "Watch Folder…",
            C::CommandPalette => "Command Palette…",
            C::SwitchBranch => "Switch Branch…",
            C::UpdateFromDefault => "Update from Default Branch",
            C::CompareToBranch => "Compare to Branch…",
            C::Integrate(MergeMethod::Merge) => "Merge into Current Branch…",
            C::Integrate(MergeMethod::Squash) => "Squash and Merge into Current Branch…",
            C::Integrate(MergeMethod::Rebase) => "Rebase Current Branch…",
            C::StashedChanges => "Show Stashed Changes",
            C::ImageDiff(kind) => kind.title(),
            C::Back => "Back",
            C::Forward => "Forward",
            C::GoToCommit => "Go to Commit…",
        }
    }
}

impl MainWindow {
    /// Binds every command's shortcut, and runs them in this window.
    pub(crate) fn register_commands(window: &mut Window, cx: &mut Context<Self>) {
        let mut bindings = Vec::new();
        for (m, (_, rows)) in MENUS.iter().enumerate() {
            for (r, entry) in rows.iter().enumerate() {
                // The text and the lists with focus take the other editing
                // keys themselves.
                if let Some((_, Some(key))) = entry.filter(|(c, _)| !matches!(c, C::Edit(edit) if *edit != Edit::Undo)) {
                    bindings.push(KeyBinding::new(key, RunCommand(m, r), None));
                }
            }
        }
        bindings.push(KeyBinding::new("escape", CloseFront, None));
        bindings.push(KeyBinding::new("enter", ConfirmFront, Some("Sheet")));
        cx.bind_keys(bindings);
        // After the commands, so a field or a diff with focus has its keys
        // first: of the bindings that apply, the last one wins.
        crate::text_field::bind_keys(cx);
        crate::diff_select::bind_keys(cx);
        crate::row_menus::bind_keys(cx);
        let (this, handle) = (cx.entity().downgrade(), window.window_handle());
        // Escape closes what's in front in this window.
        let main = this.clone();
        gpui::App::on_action(cx, move |_: &CloseFront, cx: &mut gpui::App| {
            if cx.active_window().is_none_or(|active| active == handle) {
                let main = main.clone();
                cx.defer(move |cx| {
                    let _ = main.update(cx, |this, cx| this.close_front(cx));
                });
            }
        });
        gpui::App::on_action(cx, move |RunCommand(m, r): &RunCommand, cx: &mut gpui::App| {
            let Some((command, _)) = MENUS[*m].1[*r] else { return };
            let this = this.clone();
            // The window is in use while it sends the shortcut.
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        // A sheet or an alert has the window to itself.
                        if this.repo.sheet.is_none() && !this.shows_prompt() && this.command_action(command).is_some() {
                            this.menu = None;
                            if command != C::CommandPalette {
                                this.palette = None;
                            }
                            this.run_command(command, window, cx);
                        }
                    });
                });
            });
        });
    }

    /// The menus' commands that can run now, for the palette: each one's
    /// menu, title and shortcut, and whether it's on.
    pub(crate) fn listed_commands(&self) -> Vec<(&'static str, Command, String, Option<String>, bool)> {
        let commands = MENUS.iter().flat_map(|(menu, rows)| rows.iter().flatten().map(move |(command, key)| (*menu, *command, *key)));
        commands
            .filter(|(_, command, _)| !matches!(command, C::CommandPalette | C::Edit(_)) && self.command_action(*command).is_some())
            .map(|(menu, command, key)| (menu, command, self.command_title(command), key.map(shortcut_label), self.command_is_on(command)))
            .collect()
    }

    /// The app menu's entries.
    pub(crate) fn app_menu(&self) -> Vec<MenuEntry> {
        MENUS
            .iter()
            .map(|(title, rows)| {
                let mut entries = Vec::new();
                for row in rows.iter() {
                    let Some((command, key)) = row else {
                        entries.push(MenuEntry::Separator);
                        continue;
                    };
                    if *command == C::RemoveAlias && !self.has_alias() {
                        continue;
                    }
                    let entry = MenuEntry::Command {
                        label: self.command_title(*command),
                        shortcut: key.map(shortcut_label),
                        is_on: self.command_is_on(*command),
                        enabled: self.command_action(*command).is_some(),
                        command: *command,
                    };
                    match (command.submenu(), entries.last_mut()) {
                        (None, _) => entries.push(entry),
                        (Some(name), Some(MenuEntry::Submenu { label, entries })) if label == name => entries.push(entry),
                        (Some(name), _) => entries.push(MenuEntry::Submenu { label: name.into(), entries: vec![entry] }),
                    }
                }
                MenuEntry::Submenu { label: title.to_string(), entries }
            })
            .collect()
    }

    /// The toolbar's More menu: what opens the repository elsewhere, or on
    /// Home what adds one.
    pub(crate) fn more_menu(&self, is_repository: bool) -> Vec<MenuEntry> {
        let entry = |command: Command| {
            let key = MENUS.iter().flat_map(|(_, rows)| rows.iter().flatten()).find(|(c, _)| *c == command).and_then(|(_, key)| *key);
            MenuEntry::Command {
                label: self.command_title(command),
                shortcut: key.map(shortcut_label),
                is_on: false,
                enabled: self.command_action(command).is_some(),
                command,
            }
        };
        if !is_repository {
            return [C::NewRepository, C::AddLocalRepository, C::WatchFolder, C::CloneRepository].map(entry).into();
        }
        let groups = [vec![C::OpenInEditor, C::OpenInTerminal, C::ShowInExplorer], vec![C::ViewOnGitHub, C::CreatePullRequest], vec![C::RepositorySettings]];
        let mut entries = Vec::new();
        for group in groups {
            if !entries.is_empty() {
                entries.push(MenuEntry::Separator);
            }
            entries.extend(group.into_iter().map(entry));
        }
        entries
    }

    pub(crate) fn command_title(&self, command: Command) -> String {
        let named = |tool: Option<integrations::Tool>| tool.map(|t| format!("Open in {}", t.name));
        match command {
            C::Edit(Edit::Undo) => self.offered_undo().map(|u| format!("Undo {}", u.operation.kind.title())),
            C::ToggleInspector if self.shows_commit_info => Some("Hide Inspector".into()),
            C::ToggleSidebar if !self.is_sidebar_hidden() => Some("Hide Sidebar".into()),
            C::Amend if self.repo.changes.amending.is_some() => Some("Stop Amending".into()),
            C::DiscardAll if !self.store.preferences.confirm.discard && self.changed_count() < 2 => Some("Discard All Changes".into()),
            C::CreatePullRequest if self.current_pull_request().is_some() => Some("View Pull Request on GitHub".into()),
            C::AllWork if self.repo.place == Place::Changes && self.shows_all_work() => Some("Hide All Work".into()),
            C::MarkViewed if self.selected_is_viewed() == Some(true) => Some("Mark Not Viewed".into()),
            C::StashedChanges if matches!(self.repo.place, Place::Stash(_)) => Some("Hide Stashed Changes".into()),
            C::UpdateFromDefault => self.repo.snapshot.as_ref().ok().and_then(|s| s.base.as_ref()).map(|b| {
                let name = if b.name.chars().count() > 25 { b.name.chars().take(24).chain(['…']).collect() } else { b.name.clone() };
                format!("Update from {name}")
            }),
            C::Alias if self.has_alias() => Some("Change Alias…".into()),
            C::Delete if self.is_changes_list_focused => Some(self.discard_title(self.chosen_changes().len())),
            C::CherryPick | C::Squash | C::Reorder if self.repo.chosen_commits.len() > 1 && self.shows_commits() => {
                let n = crate::formatting::count(self.repo.chosen_commits.len());
                let verb = match command {
                    C::CherryPick => "Cherry-pick",
                    C::Squash => "Squash",
                    _ => "Reorder",
                };
                Some(format!("{verb} {n} Commits…"))
            }
            C::OpenInEditor => named(self.editor()),
            C::OpenInTerminal => named(self.shell()),
            _ => None,
        }
        .unwrap_or_else(|| command.title().into())
    }

    fn has_alias(&self) -> bool {
        self.store.record(&self.repo.path).is_some_and(|r| r.alias.is_some())
    }

    pub(crate) fn is_on_default_branch(&self) -> bool {
        let Ok(s) = &self.repo.snapshot else { return false };
        let current = s.status.current_branch.as_deref().unwrap_or_default();
        s.default_ref.as_deref().is_some_and(|r| r == format!("refs/heads/{current}"))
    }

    fn command_is_on(&self, command: Command) -> bool {
        match command {
            C::SplitDiff => self.store.diff.is_split,
            C::WrapLines => self.store.diff.wraps_lines,
            C::HideWhitespace => match self.repo.place {
                Place::Changes => self.store.diff.hides_whitespace_in_changes,
                Place::PullRequest(_) => self.store.diff.hides_whitespace_in_pull_requests,
                _ => self.store.diff.hides_whitespace_in_history,
            },
            C::Scope(scope) => self.store.history_scope == scope,
            C::ImageDiff(kind) => self.store.diff.image_type == kind,
            _ => false,
        }
    }

    fn changed_count(&self) -> usize {
        self.repo.snapshot.as_ref().map_or(0, |s| s.status.files.len())
    }

    pub(crate) fn editor(&self) -> Option<integrations::Tool> {
        let p = &self.store.preferences;
        if let Some(custom) = p.custom_editor.as_ref().filter(|_| p.uses_custom_editor) {
            return Some(integrations::Tool::custom(custom));
        }
        integrations::chosen(integrations::editors(), self.store.preferences.editor.as_deref())
    }

    pub(crate) fn shell(&self) -> Option<integrations::Tool> {
        let p = &self.store.preferences;
        if let Some(custom) = p.custom_shell.as_ref().filter(|_| p.uses_custom_shell) {
            return Some(integrations::Tool::custom(custom));
        }
        integrations::chosen(integrations::shells(), self.store.preferences.shell.as_deref())
    }

    /// The commit the Commit and Go menus are about.
    fn chosen_commit(&self) -> Option<(usize, &espalier_git::Commit)> {
        if matches!(self.repo.place, Place::Changes | Place::Stash(_) | Place::PullRequest(_)) {
            return None;
        }
        let ix = self.repo.selected_commit.filter(|_| self.repo.chosen_commits.is_empty())?;
        self.listed_commits(self.repo.snapshot.as_ref().ok()?).get(ix).map(|c| (ix, c))
    }

    /// The current branch's full ref, which the Branch menu is about.
    fn current_reference(&self) -> Option<String> {
        let current = self.repo.snapshot.as_ref().ok()?.status.current_branch.as_ref()?;
        Some(format!("refs/heads/{current}"))
    }

    pub(crate) fn can_switch_branches(&self) -> bool {
        self.command_action(C::SwitchBranch).is_some()
    }

    /// What a command does now, or None while it can't.
    pub(crate) fn can_run(&self, command: Command) -> bool {
        self.command_action(command).is_some()
    }

    fn command_action(&self, command: Command) -> Option<Option<MenuAction>> {
        // Home shows no repository for the others to act on.
        let is_general = matches!(
            command,
            C::NewRepository | C::AddLocalRepository | C::CloneRepository | C::WatchFolder | C::Settings | C::Quit | C::Edit(_) | C::SwitchRepository | C::ReportIssue | C::CommandPalette
                | C::InstallCommandLineTool | C::ShowLogs | C::About | C::KeyboardShortcuts | C::ToggleSidebar | C::SplitDiff | C::HideWhitespace | C::WrapLines | C::ImageDiff(_) | C::Bigger | C::Smaller | C::ActualSize
        );
        if self.welcome.is_some() && !matches!(command, C::Settings | C::Quit | C::Edit(_) | C::About | C::ReportIssue | C::ShowLogs) {
            return None;
        }
        if (self.is_on_home() || self.shown_clone().is_some()) && !is_general {
            return None;
        }
        let snapshot = self.repo.snapshot.as_ref().ok();
        let idle = self.repo.busy.is_none() && snapshot.is_some_and(|s| s.in_progress.is_none());
        let done = |can: bool| can.then_some(None);
        // The commit's own menu says what can be done with it.
        let from_commit = |matches: fn(&MenuAction) -> bool| {
            let (ix, _) = self.chosen_commit()?;
            self.commit_menu(ix).into_iter().find_map(|entry| match entry {
                MenuEntry::Item { action, enabled: true, .. } if matches(&action) => Some(Some(action)),
                _ => None,
            })
        };
        let page = |url: Option<String>| url.map(|url| Some(MenuAction::OpenUrl(url)));
        match command {
            C::ViewOnGitHub => page(self.github.link.as_ref().map(|l| l.web.clone())),
            C::CreateIssue => page(self.github.link.as_ref().map(|l| format!("{}/issues/new/choose", l.target_web))),
            C::CompareOnGitHub => page(self.branch_url(&self.current_reference()?, "compare")),
            C::ViewBranchOnGitHub => page(self.branch_url(&self.current_reference()?, "tree")),
            C::ViewCommitOnGitHub => page(self.commit_url(&self.chosen_commit()?.1.sha)),
            C::CreatePullRequest => match self.current_pull_request() {
                Some(pull) => page(self.pull_request_url(pull.number)),
                None => done(idle && self.github.link.is_some() && snapshot?.status.current_tip.is_some() && !self.is_on_default_branch()),
            },
            C::NewRepository | C::AddLocalRepository | C::CloneRepository | C::Settings | C::Quit | C::SwitchRepository | C::ReportIssue | C::KeyboardShortcuts | C::WatchFolder | C::InstallCommandLineTool | C::ShowLogs | C::About => {
                done(true)
            }
            C::SplitDiff | C::HideWhitespace | C::WrapLines | C::ToggleSidebar | C::ImageDiff(_) => done(true),
            C::Back => done(self.can_step_trail(false)),
            C::Forward => done(self.can_step_trail(true)),
            C::GoToCommit => done(self.repo.busy.is_none() && self.shows_commits() && self.listed_comparison().is_none()),
            C::Bigger => done(self.store.preferences.code_size_stepped(true).is_some()),
            C::Smaller => done(self.store.preferences.code_size_stepped(false).is_some()),
            C::ActualSize => done(self.store.preferences.code_size != 1.),
            C::ShowChanges | C::ReviewChanges | C::ShowHistory | C::NextPlace | C::PreviousPlace | C::Scope(_) | C::ShowInExplorer | C::ShowWorktrees | C::RemoveRepository => {
                done(snapshot.is_some())
            }
            C::PreviewPullRequest => done(self.repo.busy.is_none() && self.github.link.is_some() && snapshot?.status.current_tip.is_some() && !self.is_on_default_branch()),
            C::RepositorySettings => done(snapshot.is_some() && self.repo.busy.is_none()),
            C::Alias => snapshot.map(|_| Some(MenuAction::RepositoryAlias(self.repo.path.clone()))),
            C::RemoveAlias => self.has_alias().then(|| Some(MenuAction::RemoveAlias(self.repo.path.clone()))),
            C::PublishRepository => done(self.can_publish_repository()),
            C::AllWork => done(self.can_show_all_work()),
            C::MarkViewed => done(self.selected_is_viewed().is_some()),
            C::CommandPalette => done(!self.store.repositories.is_empty()),
            C::Home => done(self.store.preferences.shows_home && !self.store.repositories.is_empty()),
            C::Search => done(snapshot.is_some()),
            C::FindInDiff => done(self.shown_diff.get().is_some() || snapshot.is_some()),
            C::FindSelection => done(self.shown_diff.get().and_then(|p| self.selection_to_find(p)).is_some()),
            C::NextMatch | C::PreviousMatch => done(self.shown_diff.get().is_some() || self.repo.search.is_on()),
            C::FilterSidebar => done(snapshot.is_some()),
            C::ToggleInspector => done(snapshot.is_some() && self.place_shows_commits()),
            C::OpenWith => done(snapshot.is_some()),
            C::OpenInEditor => done(snapshot.is_some() && self.editor().is_some()),
            C::OpenInTerminal => done(snapshot.is_some() && self.shell().is_some()),
            C::FirstParent => done(self.relative_of_commit(command).is_some() || self.unloaded_parent(0).is_some()),
            C::SecondParent => done(self.relative_of_commit(command).is_some() || self.unloaded_parent(1).is_some()),
            C::Child => done(self.relative_of_commit(command).is_some()),
            C::Push => done(self.repo.busy.is_none() && matches!(self.sync_action(), Some(SyncAction::Push { .. } | SyncAction::PublishBranch { .. }))),
            C::ForcePush => done(self.repo.busy.is_none() && matches!(self.sync_action(), Some(SyncAction::ForcePush { .. }))),
            C::Pull => done(self.repo.busy.is_none() && matches!(self.sync_action(), Some(SyncAction::Pull { .. }))),
            C::Fetch => done(self.repo.busy.is_none() && snapshot.is_some_and(|s| !s.remotes.is_empty())),
            C::StashAll => done(idle && self.changed_count() > 0 && self.stash_refusal().is_none()),
            C::DiscardAll => done(idle && self.changed_count() > 0),
            C::NewWorktree | C::NewBranch | C::SwitchBranch => done(idle),
            C::UpdateFromDefault => done(idle && snapshot.is_some_and(|s| s.status.current_branch.is_some() && s.base.is_some()) && !self.is_on_default_branch()),
            C::CompareToBranch | C::Integrate(_) => done(idle && snapshot.is_some_and(|s| s.status.current_branch.is_some())),
            C::StashedChanges => done(snapshot.is_some_and(|s| s.current_stashes().next().is_some())),
            C::RenameBranch => {
                // The default branch keeps its name once it's published.
                let current = snapshot?.status.current_branch.clone().filter(|_| idle)?;
                let is_published = snapshot?.branches.iter().any(|b| b.name == current && b.upstream.is_some() && !b.is_gone);
                (!is_published || !self.is_on_default_branch()).then_some(Some(MenuAction::RenameBranch(current)))
            }
            C::DeleteBranch => {
                let current = self.current_reference().filter(|_| idle && !self.is_on_default_branch())?;
                Some(Some(MenuAction::DeleteBranch(current)))
            }
            C::Commit => done(self.repo.busy.is_none() && self.repo.place == Place::Changes && !self.shows_all_work()),
            C::GenerateMessage => done(self.can_generate_message() && !self.ai.is_generating()),
            C::GoToMessage => done(snapshot.is_some()),
            C::Amend => done(idle && self.can_amend()),
            C::Edit(edit) => Some(Some(MenuAction::Edit(edit))),
            C::UndoCommit => self.undoable_commit().filter(|_| idle).map(|c| Some(MenuAction::UndoCommit(c.sha.clone()))),
            C::ResetToCommit => from_commit(|a| matches!(a, MenuAction::ResetToCommit(_))),
            C::RevertCommit => from_commit(|a| matches!(a, MenuAction::RevertCommit(_))),
            C::CheckOutCommit => from_commit(|a| matches!(a, MenuAction::CheckoutCommit(_))),
            C::BranchFromCommit => from_commit(|a| matches!(a, MenuAction::BranchFromCommit(_))),
            C::CreateTag => from_commit(|a| matches!(a, MenuAction::TagCommit(_))),
            C::CherryPick | C::Squash | C::Reorder | C::CopySha => {
                let shas = Some(self.chosen_shas()).filter(|shas| self.shows_commits() && !shas.is_empty())?;
                let can = match command {
                    C::CherryPick => idle,
                    C::Squash => self.can_squash(&shas),
                    C::Reorder => self.can_reorder(&shas),
                    _ => true,
                };
                can.then_some(Some(match command {
                    C::CherryPick => MenuAction::CherryPick(shas),
                    C::Squash => MenuAction::Squash { shas, onto: None },
                    C::Reorder => MenuAction::Reorder(shas),
                    _ => MenuAction::Copy(shas.join("\n")),
                }))
            }
            C::Delete | C::CopyPath => {
                let paths = Some(self.chosen_changes()).filter(|paths| self.is_changes_list_focused && !paths.is_empty())?;
                if command == C::CopyPath {
                    return Some(Some(MenuAction::Copy(self.full_paths(&paths))));
                }
                self.can_discard(&paths).then_some(Some(MenuAction::DiscardFiles(paths)))
            }
        }
    }

    /// The listed commit a Go command leads to.
    fn relative_of_commit(&self, command: Command) -> Option<usize> {
        let (_, commit) = self.chosen_commit()?;
        let commits = self.listed_commits(self.repo.snapshot.as_ref().ok()?);
        match command {
            // The child on the commit's own line, or else the nearest.
            C::Child => {
                let mut children = commits.iter().enumerate().filter(|(_, c)| c.parent_shas.contains(&commit.sha)).map(|(ix, _)| ix);
                let track = |ix: usize| self.listed_track(ix);
                let own = commits.iter().position(|c| c.sha == commit.sha).and_then(track);
                let nearest = children.clone().next();
                children.find(|ix| track(*ix) == own).or(nearest)
            }
            _ => {
                let parent = commit.parent_shas.get(usize::from(command == C::SecondParent))?;
                commits.iter().position(|c| c.sha == *parent)
            }
        }
    }

    pub(crate) fn run_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match self.command_action(command) {
            None => return,
            Some(Some(action)) => {
                self.run_menu_action(action, window, cx);
                cx.notify();
                return;
            }
            Some(None) => {}
        }
        match command {
            C::NewRepository => self.open_create_sheet(None, window, cx),
            C::AddLocalRepository => self.add_repository(cx),
            C::CloneRepository => self.open_clone_sheet(None, window, cx),
            C::Settings => self.open_settings(None, cx),
            C::RepositorySettings => self.open_repository_settings(self.repo.path.clone(), cx),
            C::PublishRepository => self.open_publish_sheet(cx),
            C::Alias | C::RemoveAlias => {}
            C::Quit => {
                if self.may_quit(cx) {
                    cx.quit();
                }
            }
            C::ShowChanges => self.show_place(Place::Changes, cx),
            C::ReviewChanges => self.review_changes(cx),
            C::ShowHistory => self.show_place(Place::History, cx),
            C::NextPlace => self.step_place(true, cx),
            C::PreviousPlace => self.step_place(false, cx),
            C::ToggleSidebar => self.toggle_sidebar(),
            C::ToggleInspector => self.shows_commit_info = !self.shows_commit_info,
            C::FilterSidebar => self.filter_sidebar(cx),
            C::Search => self.pending_focus = Some(self.search_field.read(cx).focus_handle(cx)),
            C::FindInDiff => match self.shown_diff.get() {
                Some(place) => self.show_diff_find(place, cx),
                None => self.pending_focus = Some(self.search_field.read(cx).focus_handle(cx)),
            },
            C::FindSelection => {
                if let Some(place) = self.shown_diff.get() {
                    self.find_selection(place, cx);
                }
            }
            // A search of the commits goes on while the diff isn't in use.
            C::NextMatch | C::PreviousMatch => {
                let forward = command == C::NextMatch;
                let is_in_diff = self.diff_find.get_mut().is_shown || self.diff_focus.is_focused(window) || !self.repo.search.is_on();
                match self.shown_diff.get().filter(|_| is_in_diff) {
                    Some(place) => self.step_diff_find(place, forward, cx),
                    None => self.step_match(forward, cx),
                }
            }
            C::SplitDiff => self.change_diff_preferences(|p| p.is_split = !p.is_split, cx),
            C::WrapLines => self.change_diff_preferences(|p| p.wraps_lines = !p.wraps_lines, cx),
            C::HideWhitespace => {
                if matches!(self.repo.place, Place::PullRequest(_)) {
                    self.change_diff_preferences(|p| p.hides_whitespace_in_pull_requests = !p.hides_whitespace_in_pull_requests, cx);
                    return;
                }
                let in_changes = self.repo.place == Place::Changes;
                self.change_diff_preferences(
                    |p| {
                        let hides = if in_changes { &mut p.hides_whitespace_in_changes } else { &mut p.hides_whitespace_in_history };
                        *hides = !*hides;
                    },
                    cx,
                );
            }
            C::Scope(scope) => self.set_history_scope(scope, cx),
            C::ImageDiff(kind) => self.change_diff_preferences(|p| p.image_type = kind, cx),
            C::Back | C::Forward => self.step_trail(command == C::Forward),
            C::GoToCommit => self.open_go_to_commit(window, cx),
            C::Bigger | C::Smaller => {
                if let Some(size) = self.store.preferences.code_size_stepped(command == C::Bigger) {
                    self.change_preferences(|p| p.code_size = size, cx);
                }
            }
            C::ActualSize => self.change_preferences(|p| p.code_size = 1., cx),
            C::FirstParent | C::SecondParent | C::Child => {
                if let Some(ix) = self.relative_of_commit(command) {
                    self.go_to_commit(ix, cx);
                } else if command != C::Child {
                    self.go_to_parent(usize::from(command == C::SecondParent), cx);
                }
            }
            C::Push | C::Pull | C::ForcePush => self.run_sync(cx),
            C::Fetch => self.fetch_now(cx),
            C::StashAll => self.stash_all(cx),
            C::DiscardAll => self.request_discard_all(cx),
            C::SwitchRepository => self.toggle_repository_popover(window, cx),
            C::RemoveRepository => self.request_remove_repository(self.repo.path.clone(), cx),
            C::OpenInEditor => {
                let opened = self.editor().map(|editor| integrations::open_in_editor(&editor, &self.repo.path));
                self.report_opening(opened);
            }
            C::OpenWith => self.open_with_sheet(self.repo.path.clone(), cx),
            C::OpenInTerminal => {
                let opened = self.shell().map(|shell| integrations::open_in_shell(&shell, &self.repo.path));
                self.report_opening(opened);
            }
            C::ShowInExplorer => self.report_opening(Some(std::process::Command::new("explorer.exe").arg(&self.repo.path).spawn().map(|_| ()))),
            C::NewWorktree => self.open_add_worktree(None, window, cx),
            C::ShowWorktrees => self.show_worktrees(self.repo.path.clone(), window, cx),
            C::NewBranch => self.open_new_branch(window, cx),
            C::SwitchBranch => self.toggle_branch_popover(None, window, cx),
            C::Integrate(method) => self.toggle_branch_popover(Some(method), window, cx),
            C::CompareToBranch => self.open_compare_to_branch(window, cx),
            C::UpdateFromDefault => {
                if let Some(name) = self.repo.snapshot.as_ref().ok().and_then(|s| s.base.as_ref()).map(|b| b.name.clone()) {
                    self.request_merge(name, false, cx);
                }
            }
            C::StashedChanges => {
                let stash = self.repo.snapshot.as_ref().ok().and_then(|s| s.current_stashes().next()).map(|e| Place::Stash(e.sha.clone()));
                let place = stash.filter(|_| !matches!(self.repo.place, Place::Stash(_))).unwrap_or(Place::Changes);
                self.show_place(place, cx);
            }
            C::PreviewPullRequest => self.open_preview(cx),
            C::CreatePullRequest => self.create_pull_request(None, cx),
            C::Commit => self.commit(cx),
            C::AllWork => self.toggle_all_work(cx),
            C::MarkViewed => self.toggle_selected_viewed(cx),
            C::GenerateMessage => {
                self.show_place(Place::Changes, cx);
                // The composer is with the uncommitted changes.
                self.choose_all_work(false, cx);
                self.generate_message(cx);
            }
            C::GoToMessage => {
                self.show_place(Place::Changes, cx);
                self.choose_all_work(false, cx);
                self.pending_focus = Some(self.repo.changes.summary.read(cx).focus_handle(cx));
            }
            C::Amend => self.toggle_amend(cx),
            C::ReportIssue => cx.open_url("https://github.com/abdeen-labs/espalier/issues/new"),
            C::Home => self.show_home(cx),
            C::CommandPalette => self.toggle_palette(window, cx),
            C::WatchFolder => self.choose_watched_folder(cx),
            C::KeyboardShortcuts => self.repo.sheet = Some(Sheet::KeyboardShortcuts),
            C::InstallCommandLineTool => self.install_command_line_tool(cx),
            C::ShowLogs => self.show_logs(cx),
            C::About => self.open_about(cx),
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn report_opening(&mut self, opened: Option<std::io::Result<()>>) {
        if let Some(Err(error)) = opened {
            self.repo.notice = Some(Notice::error(format!("Couldn't open the repository there: {error}")));
        }
    }

    /// The next or previous of the sidebar's places, around the ends.
    fn step_place(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Ok(s) = &self.repo.snapshot else { return };
        let mut places = vec![Place::Changes, Place::History];
        places.extend(self.github.pulls.iter().flatten().map(|p| Place::PullRequest(p.number)));
        places.extend(s.stashes.iter().map(|e| Place::Stash(e.sha.clone())));
        let at = places.iter().position(|p| *p == self.repo.place).unwrap_or(1);
        let next = if forward { at + 1 } else { at + places.len() - 1 } % places.len();
        self.show_place(places.swap_remove(next), cx);
    }

    /// Whether the app can quit now; asks when it would lose a commit
    /// message or stop an operation (QuitGuard).
    pub(crate) fn may_quit(&mut self, cx: &mut Context<Self>) -> bool {
        let mut drafts = self.parked_drafts(cx);
        if self.repo.changes.has_message(cx) {
            drafts.insert(0, self.repo.path.clone());
        }
        let loses_message = !drafts.is_empty() && self.store.preferences.confirm.quit_with_message;
        let mut messages = Vec::new();
        let is_busy = self.repo.busy.is_some() || self.parked_busy();
        if is_busy {
            messages.push("Quitting now can leave the repository in an unfinished state.".to_string());
        } else if self.is_cloning() {
            messages.push("Quitting now cancels the clone.".to_string());
        }
        if loses_message {
            let names: Vec<String> = drafts.iter().map(|path| self.store.display_name(path)).collect();
            let what = if names.len() == 1 { "commit message" } else { "commit messages" };
            messages.push(format!("Your {what} in {} will be lost.", crate::syncing::listed(&names)));
        }
        if messages.is_empty() {
            return true;
        }
        let title = if is_busy {
            "Quit while an operation is running?"
        } else if self.is_cloning() {
            "Quit while a clone is running?"
        } else { "Quit with an unfinished commit message?" };
        self.ask(Question { title: title.into(), message: messages.join("\n\n"), button: "Quit Anyway".into(), action: Confirmed::Quit }, cx);
        false
    }

    /// The Keyboard Shortcuts sheet's list, by menu.
    pub(crate) fn shortcuts_list(&self) -> Div {
        let t = &self.theme;
        let d = &t.definition;
        let mut list = div().id("shortcuts").h(px(420.)).overflow_y_scroll().p(px(8.)).rounded(px(d.radii.row)).bg(t.col(d.background)).border_1().border_color(t.col(d.line));
        for (title, rows) in MENUS {
            let mut keyed = rows.iter().flatten().filter_map(|(c, key)| key.map(|key| (*c, key))).peekable();
            if keyed.peek().is_none() {
                continue;
            }
            list = list.child(sans(div(), t, 11., 600).px(px(8.)).pt(px(10.)).pb(px(4.)).text_color(t.col(d.text3)).child(title));
            for (command, key) in keyed {
                list = list.child(
                    div()
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .child(div().flex_1().child(command.title()))
                        .child(
                            sans(div(), t, 11., 500)
                                .h(px(20.))
                                .px(px(7.))
                                .flex()
                                .items_center()
                                .rounded(px(d.radii.small))
                                .bg(t.col(d.field))
                                .text_color(t.col(d.text2))
                                .child(shortcut_label(key)),
                        ),
                );
            }
        }
        div().child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_commands_share_a_shortcut() {
        let mut seen = std::collections::HashMap::new();
        for (command, key) in MENUS.iter().flat_map(|(_, rows)| rows.iter().flatten()).filter_map(|(c, k)| k.map(|k| (c, k))) {
            assert!(gpui::Keystroke::parse(key).is_ok(), "{key}");
            assert_eq!(seen.insert(key, command), None, "{key}");
        }
    }

    #[test]
    fn the_minus_key_keeps_its_name() {
        assert_eq!(shortcut_label("ctrl--"), "Ctrl+−");
        assert_eq!(shortcut_label("ctrl-alt-shift-down"), "Ctrl+Alt+Shift+↓");
    }
}
