// What the app keeps between launches: the repositories added, the one
// last open, and where clones and new repositories went last. A JSON file
// in %APPDATA%\Espalier, or the folder ESPALIER_DATA_DIR names (tests run
// with their own).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct RepositoryRecord {
    pub path: PathBuf,
    /// The origin remote's URL when it was last read, for grouping.
    #[serde(default)]
    pub remote: Option<String>,
    /// The branches the app rewrote after they were pushed, and their
    /// upstream's commit then.
    #[serde(default)]
    pub rewritten: std::collections::BTreeMap<String, String>,
    /// Pushes after each commit made here.
    #[serde(default)]
    pub pushes_after_committing: bool,
    /// Commits with AI: the composer is in Assisted.
    #[serde(default)]
    pub commits_with_ai: bool,
    /// What the user calls the repository in the app.
    #[serde(default)]
    pub alias: Option<String>,
    /// The account chosen for it, by its key: empty for none, and None
    /// while the app picks the one that fits.
    #[serde(default)]
    pub account: Option<String>,
    /// A fork worked on for its own sake, not its parent's.
    #[serde(default)]
    pub contributes_to_fork: bool,
    /// The fork's upstream remote points elsewhere, and stays so.
    #[serde(default)]
    pub ignores_upstream: bool,
    /// The tags made in the app that no push took along yet.
    #[serde(default)]
    pub tags_to_push: Vec<String>,
    /// When its merged branches were last looked through, in seconds.
    #[serde(default)]
    pub last_pruned: Option<i64>,
    /// What GitHub last said it is.
    #[serde(default)]
    pub is_private: bool,
    #[serde(default)]
    pub is_fork: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub repositories: Vec<RepositoryRecord>,
    #[serde(default)]
    pub selected: Option<PathBuf>,
    /// The repositories open before this one, the last first.
    #[serde(default)]
    pub recent: Vec<PathBuf>,
    #[serde(default)]
    pub last_clone_location: Option<PathBuf>,
    #[serde(default)]
    pub clone_source: crate::cloning::CloneSource,
    /// The sidebar's sections opened or closed by hand.
    #[serde(default)]
    pub sidebar_expanded: std::collections::BTreeMap<String, bool>,
    #[serde(default)]
    pub history_scope: crate::repo::HistoryScope,
    #[serde(default)]
    pub history_style: crate::simple::HistoryStyle,
    #[serde(default)]
    pub sidebar_hidden: bool,
    #[serde(default)]
    pub preferences: crate::preferences::Preferences,
    /// What was written for other git apps to use the accounts' identities.
    #[serde(default)]
    pub shared_identities: Option<crate::commit_identities::Shared>,
    #[serde(default)]
    pub has_shown_welcome: bool,
    /// How diffs show.
    #[serde(default)]
    pub diff: crate::diff_view::DiffPreferences,
}

pub(crate) fn data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ESPALIER_DATA_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    // Each test has a folder of its own, not the user's.
    #[cfg(test)]
    {
        thread_local!(static SCRATCH: tempfile::TempDir = tempfile::tempdir().expect("a scratch folder"));
        return Some(SCRATCH.with(|dir| dir.path().to_path_buf()));
    }
    #[cfg(not(test))]
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Espalier"))
}

fn file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("repositories.json"))
}

/// Paths compare without regard to case or slashes, as Windows does.
pub fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    norm(a) == norm(b)
}

impl Store {
    /// Keeps the three repositories open before `current`.
    pub fn note_recent(&mut self, previous: &Path, current: &Path) {
        if same_path(previous, current) {
            return;
        }
        self.recent.retain(|p| !same_path(p, previous) && !same_path(p, current));
        if !previous.as_os_str().is_empty() {
            self.recent.insert(0, previous.into());
        }
        self.recent.truncate(3);
        self.save();
    }

    pub fn load() -> Self {
        file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = file() else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            // Written beside and renamed over, so a crash can't leave half a file.
            let temp = path.with_extension("json.tmp");
            if std::fs::write(&temp, json).is_ok() {
                let _ = std::fs::rename(&temp, &path);
            }
        }
    }

    /// Adds a repository if it isn't there, and selects it.
    pub fn add(&mut self, path: &Path, remote: Option<String>) {
        match self.repositories.iter_mut().find(|r| same_path(&r.path, path)) {
            Some(record) => record.remote = remote.or(record.remote.take()),
            None => self.repositories.push(RepositoryRecord { path: path.to_path_buf(), remote, ..Default::default() }),
        }
        self.selected = Some(path.to_path_buf());
        self.save();
    }

    pub fn record(&self, path: &Path) -> Option<&RepositoryRecord> {
        self.repositories.iter().find(|r| same_path(&r.path, path))
    }

    /// A repository's alias, or its folder's name.
    pub fn display_name(&self, path: &Path) -> String {
        self.record(path).and_then(|r| r.alias.clone()).unwrap_or_else(|| crate::home::repository_name(path))
    }

    pub fn set_alias(&mut self, path: &Path, alias: Option<&str>) {
        let alias = alias.map(str::trim).filter(|a| !a.is_empty()).map(String::from);
        if let Some(record) = self.record_mut(path) {
            record.alias = alias;
            self.save();
        }
    }

    pub fn record_mut(&mut self, path: &Path) -> Option<&mut RepositoryRecord> {
        self.repositories.iter_mut().find(|r| same_path(&r.path, path))
    }

    /// Moves a repository to another of its worktrees and selects it. A
    /// worktree that has its own place in the list is selected there.
    pub fn move_repository(&mut self, from: &Path, to: &Path) {
        if self.record(to).is_none() {
            if let Some(record) = self.record_mut(from) {
                record.path = to.to_path_buf();
            }
        }
        self.selected = Some(to.to_path_buf());
        self.save();
    }

    pub fn remove(&mut self, path: &Path) {
        self.repositories.retain(|r| !same_path(&r.path, path));
        if self.selected.as_deref().is_some_and(|s| same_path(s, path)) {
            self.selected = self.repositories.first().map(|r| r.path.clone());
        }
        self.save();
    }
}

/// The folder clones and new repositories go in when none was used yet:
/// Developer in the home folder, as on the Mac.
pub fn default_location() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Developer")
}
