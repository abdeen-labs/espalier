// The settings (Preferences.swift), saved with the rest of the store. A
// change applies at once.

use espalier_theme::{Appearance, Color, Look, Theme};
use gpui::{Context, WindowAppearance};
use serde::{Deserialize, Serialize};

use crate::formatting::{self, Formatting, NumberFormat, DATE_FORMATS, TIME_FORMATS};
use crate::views::MainWindow;

/// Windows' appearance, or always light or dark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppAppearance {
    #[default]
    System,
    Light,
    Dark,
}

/// What switching branches does with uncommitted changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangesStrategy {
    #[default]
    Ask,
    Bring,
    Stash,
}

/// The sizes the diff's code steps through, as shares of its own.
const CODE_SIZES: [f32; 10] = [0.67, 0.75, 0.8, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2.];

/// What asks before it happens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Confirmations {
    pub remove_repository: bool,
    pub discard: bool,
    pub discard_permanently: bool,
    pub discard_stash: bool,
    pub checkout_commit: bool,
    pub force_push: bool,
    pub undo_commit: bool,
    pub override_message: bool,
    pub remove_worktree: bool,
    pub commit_filtered: bool,
    pub quit_with_message: bool,
}

impl Default for Confirmations {
    fn default() -> Self {
        Self {
            remove_repository: true,
            discard: true,
            discard_permanently: true,
            discard_stash: true,
            checkout_commit: true,
            force_push: true,
            undo_commit: true,
            override_message: true,
            remove_worktree: true,
            commit_filtered: true,
            quit_with_message: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub look: Look,
    pub appearance: AppAppearance,
    /// A share of the code's own size.
    pub code_size: f32,
    pub prefers_absolute_dates: bool,
    /// Patterns; None is the default, which follows Windows' region.
    pub date_format: Option<String>,
    pub time_format: Option<String>,
    pub number_format: Option<NumberFormat>,
    pub always_shows_worktrees: bool,
    pub sidebar_style: crate::rail::SidebarStyle,
    /// Links in messages and comments are underlined, not only colored.
    pub underlines_links: bool,
    /// GitHub Desktop's links open here, and the commands that had them.
    /// Git Credential Manager signs in to servers that aren't GitHub.
    pub uses_credential_manager: bool,
    pub opens_desktop_links: bool,
    pub previous_link_apps: std::collections::BTreeMap<String, String>,
    pub confirm: Confirmations,
    pub changes_strategy: ChangesStrategy,
    /// Changes suggests creating a pull request, not previewing one.
    pub suggests_creating_pull_requests: bool,
    pub warns_of_long_summaries: bool,
    /// Shows what happens on the open repository's pull requests.
    pub notifies: bool,
    /// Commits take each repository's account's name and email, not git's.
    pub commits_as_accounts: bool,
    /// The accounts' names and emails, kept after they sign out.
    pub identities: Vec<crate::commit_identities::AccountIdentity>,
    /// Other git apps use them too.
    pub shares_identities: bool,
    /// Off hides every AI feature and sends nothing.
    pub ai_enabled: bool,
    pub always_uses_ai_for_conflicts: bool,
    /// The editor and shell picked by name; a custom one by its command.
    pub editor: Option<String>,
    pub shell: Option<String>,
    pub custom_editor: Option<crate::integrations::CustomTool>,
    pub custom_shell: Option<crate::integrations::CustomTool>,
    pub uses_custom_editor: bool,
    pub uses_custom_shell: bool,
    /// Windows open to Home, and the toolbar has its button.
    pub shows_home: bool,
    /// Keeps every listed repository's status up to date.
    pub shows_status_icons: bool,
    pub work: espalier_core::work::WorkSettings,
    /// The folders whose repositories are added, and those the user removed.
    pub watched_folders: Vec<std::path::PathBuf>,
    pub watched_folder_exclusions: Vec<std::path::PathBuf>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            look: Look::default(),
            appearance: AppAppearance::System,
            code_size: 1.,
            prefers_absolute_dates: false,
            date_format: None,
            time_format: None,
            number_format: None,
            always_shows_worktrees: false,
            sidebar_style: Default::default(),
            underlines_links: true,
            uses_credential_manager: false,
            opens_desktop_links: false,
            previous_link_apps: Default::default(),
            confirm: Confirmations::default(),
            changes_strategy: ChangesStrategy::Ask,
            suggests_creating_pull_requests: false,
            warns_of_long_summaries: false,
            notifies: true,
            commits_as_accounts: false,
            identities: Vec::new(),
            shares_identities: false,
            ai_enabled: true,
            always_uses_ai_for_conflicts: false,
            editor: None,
            shell: None,
            custom_editor: None,
            custom_shell: None,
            uses_custom_editor: false,
            uses_custom_shell: false,
            shows_home: true,
            shows_status_icons: true,
            work: Default::default(),
            watched_folders: Vec::new(),
            watched_folder_exclusions: Vec::new(),
        }
    }
}

impl Preferences {
    fn code_size_index(&self) -> usize {
        let distance = |ix: &usize| (CODE_SIZES[*ix] - self.code_size).abs();
        (0..CODE_SIZES.len()).min_by(|a, b| distance(a).total_cmp(&distance(b))).unwrap_or(4)
    }

    /// The next size up or down, or None at the last.
    pub fn code_size_stepped(&self, up: bool) -> Option<f32> {
        let ix = self.code_size_index();
        let next = if up { Some(ix + 1) } else { ix.checked_sub(1) };
        next.and_then(|ix| CODE_SIZES.get(ix).copied())
    }

    pub fn formatting(&self) -> Formatting {
        let known = |stored: &Option<String>, all: &[&'static str], default: &'static str| {
            all.iter().copied().find(|f| Some(*f) == stored.as_deref()).unwrap_or(default)
        };
        Formatting {
            prefers_absolute_dates: self.prefers_absolute_dates,
            date: known(&self.date_format, &DATE_FORMATS, DATE_FORMATS[0]),
            time: known(&self.time_format, &TIME_FORMATS, formatting::default_time_format()),
            number: self.number_format.filter(|f| NumberFormat::ALL.contains(f)).unwrap_or_else(formatting::default_number_format),
        }
    }

    /// The theme the settings draw in, when Windows is `system`.
    pub fn theme(&self, system: Appearance) -> Theme {
        let appearance = match (self.appearance, std::env::var("ESPALIER_APPEARANCE").as_deref()) {
            (_, Ok("dark")) | (AppAppearance::Dark, _) => Appearance::Dark,
            (AppAppearance::Light, _) => Appearance::Light,
            (AppAppearance::System, _) => system,
        };
        let mut theme = Theme::new(self.look.definition(system_accent()), appearance);
        theme.code_zoom = self.code_size.clamp(CODE_SIZES[0], CODE_SIZES[CODE_SIZES.len() - 1]);
        theme
    }
}

/// Windows' accent color, from where the title bars take it.
pub fn system_accent() -> Color {
    let stored = windows_registry::CURRENT_USER.open("Software\\Microsoft\\Windows\\DWM").and_then(|key| key.get_u32("AccentColor"));
    // Stored as alpha, blue, green, red.
    let [r, g, b, _] = stored.unwrap_or(0xFFD4_7800).to_le_bytes();
    Color::hex(u32::from_be_bytes([0, r, g, b]))
}

pub fn appearance_of(window: WindowAppearance) -> Appearance {
    match window {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Appearance::Dark,
        WindowAppearance::Light | WindowAppearance::VibrantLight => Appearance::Light,
    }
}

impl MainWindow {
    /// Changes a setting, saves it, and applies it.
    pub(crate) fn change_preferences(&mut self, change: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        let before = self.store.preferences.clone();
        change(&mut self.store.preferences);
        if self.store.preferences != before {
            self.store.save();
            if !self.store.preferences.ai_enabled {
                self.reset_generation(cx);
            }
            self.apply_preferences(cx);
        }
    }

    /// Draws in the settings' look and formats.
    pub(crate) fn apply_preferences(&mut self, cx: &mut Context<Self>) {
        formatting::set_current(self.store.preferences.formatting());
        crate::markdown::UNDERLINES_LINKS.store(self.store.preferences.underlines_links, std::sync::atomic::Ordering::Relaxed);
        let theme = self.store.preferences.theme(self.system_appearance);
        if theme != self.theme {
            let recolors = theme.definition != self.theme.definition;
            self.theme = theme;
            self.repo.changes.restyle(&theme, cx);
            for field in [&self.sidebar_filter, &self.search_field] {
                field.update(cx, |field, cx| field.set_look(crate::text_field::FieldLook::body(&theme), cx));
            }
            // The snapshot holds the branches' colors.
            if recolors {
                self.reload(cx);
            }
        }
        cx.notify();
    }

    /// Frost's window is glass: a blur of what's behind it.
    pub(crate) fn apply_glass(&mut self, window: &mut gpui::Window) {
        let is_glass = self.theme.definition.is_frost();
        if self.is_glass != is_glass {
            self.is_glass = is_glass;
            window.set_background_appearance(if is_glass { gpui::WindowBackgroundAppearance::Blurred } else { gpui::WindowBackgroundAppearance::Opaque });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_size_steps_and_stops_at_the_ends() {
        let at = |code_size| Preferences { code_size, ..Default::default() };
        assert_eq!(at(1.).code_size_stepped(true), Some(1.1));
        assert_eq!(at(1.02).code_size_stepped(false), Some(0.9));
        assert_eq!(at(2.).code_size_stepped(true), None);
        assert_eq!(at(0.1).code_size_stepped(false), None);
    }

    #[test]
    fn settings_from_an_older_version_keep_their_defaults() {
        let stored: Preferences = serde_json::from_str(r#"{"look":{"theme":"frost"},"confirm":{"discard":false}}"#).unwrap();
        assert_eq!(stored.look.theme, espalier_theme::DesignTheme::Frost);
        assert!(!stored.confirm.discard && stored.confirm.force_push);
        assert_eq!(stored.code_size, 1.);
    }
}
