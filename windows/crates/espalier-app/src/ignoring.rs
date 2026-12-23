// Ignoring a changed file, a folder it's in, or files of its kind, from its
// menu (GitIgnoreOperations.swift's menu items).

use espalier_git::{escape_ignore_pattern, AppFileStatusKind, Ignore};
use gpui::Context;

use crate::branches::Notice;
use crate::menu::{MenuAction, MenuEntry};
use crate::repository_settings::described;
use crate::views::MainWindow;

/// A file's extension with its dot; a name that only starts with one has none.
fn extension(name: &str) -> Option<&str> {
    name.rfind('.').filter(|&dot| dot > 0 && dot + 1 < name.len()).map(|dot| &name[dot..])
}

/// The folders a file is in, the nearest first, from the repository's root.
fn folders(path: &str) -> Vec<String> {
    path.match_indices('/').map(|(ix, _)| format!("/{}", &path[..ix])).rev().collect()
}

impl MainWindow {
    pub(crate) fn ignore_entries(&self, path: &str) -> Vec<MenuEntry> {
        // While rebasing, a changed .gitignore would go in the commit.
        if self.snapshot.as_ref().is_ok_and(|s| matches!(s.in_progress, Some(espalier_git::InProgress::Rebase { .. }))) {
            return Vec::new();
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        let item = |label: &str, what| {
            let action = MenuAction::Ignore(what);
            if name == ".gitignore" { MenuEntry::disabled(label, action) } else { MenuEntry::item(label, action) }
        };
        let mut entries = vec![item("Ignore File (Add to .gitignore)", Ignore::Files(vec![path.into()]))];
        let folders = folders(path);
        if !folders.is_empty() {
            const FOLDER: &str = "Ignore Folder (Add to .gitignore)";
            entries.push(if name == ".gitignore" {
                item(FOLDER, Ignore::Files(Vec::new()))
            } else {
                MenuEntry::Submenu { label: FOLDER.into(), entries: folders.into_iter().map(|f| MenuEntry::item(&f, MenuAction::Ignore(Ignore::Files(vec![f.clone()])))).collect() }
            });
        }
        if let Some(extension) = extension(name) {
            let pattern = format!("*{}", escape_ignore_pattern(extension));
            entries.push(MenuEntry::item(&format!("Ignore All {extension} Files (Add to .gitignore)"), MenuAction::Ignore(Ignore::Patterns(vec![pattern]))));
        }
        entries.push(MenuEntry::Separator);
        entries
    }

    /// The same for several files at once.
    pub(crate) fn ignore_entries_for(&self, paths: &[String]) -> Vec<MenuEntry> {
        let name = |path: &str| path.rsplit('/').next().unwrap_or(path).to_string();
        let ignorable: Vec<String> = paths.iter().filter(|p| name(p) != ".gitignore").cloned().collect();
        let label = format!("Ignore {} Selected Files (Add to .gitignore)", paths.len());
        let can_ignore = !ignorable.is_empty();
        let action = MenuAction::Ignore(Ignore::Files(ignorable));
        let mut entries = vec![if can_ignore { MenuEntry::item(label, action) } else { MenuEntry::disabled(label, action) }];
        let mut extensions: Vec<String> = Vec::new();
        for found in paths.iter().filter_map(|p| extension(&name(p)).map(str::to_string)) {
            if !extensions.contains(&found) {
                extensions.push(found);
            }
        }
        entries.extend(extensions.iter().take(5).map(|extension| {
            let pattern = format!("*{}", escape_ignore_pattern(extension));
            MenuEntry::item(format!("Ignore All {extension} Files (Add to .gitignore)"), MenuAction::Ignore(Ignore::Patterns(vec![pattern])))
        }));
        entries.push(MenuEntry::Separator);
        entries
    }

    pub(crate) fn ignore_changes(&mut self, what: Ignore, cx: &mut Context<Self>) {
        let Ok(s) = &self.snapshot else { return };
        let tracked: Vec<String> = s.status.files.iter().filter(|f| f.status.kind() != AppFileStatusKind::Untracked).map(|f| f.path.clone()).collect();
        self.run("Saving .gitignore".into(), cx, move |rt, path, opts| espalier_git::ignore(rt, path, &what, &tracked, opts), |this, result| {
            this.notice = match result {
                Err(error) => Some(Notice { message: format!("Couldn't save .gitignore: {}", described(&error)), is_error: true }),
                Ok(still) => match still.as_slice() {
                    [] => None,
                    [one] => Some(format!("{} is still tracked, so its changes still show.", one.rsplit('/').next().unwrap_or(one))),
                    many => Some(format!("{} files are still tracked, so their changes still show.", many.len())),
                }
                .map(|message| Notice { message, is_error: false }),
            };
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_kind_and_folders() {
        assert_eq!(["a.tar.gz", ".gitignore", "Makefile", "a."].map(extension), [Some(".gz"), None, None, None]);
        assert_eq!(folders("a/b/c.txt"), ["/a/b", "/a"]);
        assert!(folders("c.txt").is_empty());
    }
}
