// Finding the repositories in a watched folder, ported from EspalierCore's
// RepositoryDiscovery.

use std::path::{Path, PathBuf};

/// Folders that hold other people's repositories, or none.
const LEFT_OUT: [&str; 8] = ["library", "node_modules", "deriveddata", "sourcepackages", "carthage", "pods", "vendor", "$recycle.bin"];

/// The repositories in `folder` at any depth, those inside a repository
/// too, in order. A folder whose `.git` is a file, a linked worktree or a
/// submodule, isn't one, and isn't looked into. Links aren't followed.
pub fn repositories_in(folder: &Path, is_cancelled: &dyn Fn() -> bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![folder.to_path_buf()];
    while let Some(path) = pending.pop() {
        if is_cancelled() {
            break;
        }
        match path.join(".git").symlink_metadata() {
            Ok(entry) if entry.is_dir() => found.push(path.clone()),
            Ok(_) => continue,
            Err(_) => {}
        }
        let Ok(entries) = std::fs::read_dir(&path) else { continue };
        let mut names: Vec<_> = entries
            .flatten()
            // A junction isn't a folder here, so a loop of them ends.
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| !n.starts_with('.') && !LEFT_OUT.contains(&n.to_lowercase().as_str()))
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        pending.extend(names.into_iter().rev().map(|n| path.join(n)));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_repositories_at_any_depth_and_leaves_out_the_rest() {
        let root = tempfile::tempdir().unwrap();
        let make = |path: &str| std::fs::create_dir_all(root.path().join(path)).unwrap();
        for path in ["b/.git", "a/deep/er/.git", "b/inner/.git", "node_modules/x/.git", ".hidden/.git", "Vendor/y/.git", "worktree/inside/.git", "plain"] {
            make(path);
        }
        // A linked worktree.
        std::fs::write(root.path().join("worktree/.git"), "gitdir: elsewhere").unwrap();
        let found = repositories_in(root.path(), &|| false);
        assert_eq!(found, ["a/deep/er", "b", "b/inner"].map(|p| root.path().join(p.replace('/', "\\"))));
        assert_eq!(repositories_in(&root.path().join("gone"), &|| false), Vec::<PathBuf>::new());
    }
}
