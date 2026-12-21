// Merges, rebases, and resolves conflicts in throwaway repositories with the
// bundled git: clean, squashed, conflicted, aborted, and each way a side
// can be taken.

#![allow(dead_code)]

use std::fs;
use std::path::Path;

use espalier_git::{
    abort_merge, abort_rebase, commit_merge, conflicted_files, continue_rebase, create_commit, get_status, get_working_directory_diff, git_dir,
    in_progress, mark_resolved, merge, rebase, resolve_block_in_file, resolve_with_side, undo_resolution, BlockChoice, ExecOptions, FileDiff, FileToCommit, GitRuntime,
    InProgress, OperationResult, Side, WorkingDirectoryFile,
};

struct Repo {
    rt: GitRuntime,
    opts: ExecOptions,
    _home: tempfile::TempDir,
    dir: tempfile::TempDir,
}

impl Repo {
    /// An empty repository on `main`, with a hermetic environment: no
    /// inherited global config and a fixed author.
    fn new() -> Self {
        let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let home = tempfile::tempdir().unwrap();
        let mut opts = ExecOptions::default();
        for (k, v) in [
            ("HOME", home.path().to_str().unwrap()),
            ("GIT_CONFIG_GLOBAL", home.path().join(".gitconfig").to_str().unwrap()),
            ("GIT_AUTHOR_NAME", "Joe Bloggs"),
            ("GIT_AUTHOR_EMAIL", "joe.bloggs@somewhere.com"),
            ("GIT_COMMITTER_NAME", "Joe Bloggs"),
            ("GIT_COMMITTER_EMAIL", "joe.bloggs@somewhere.com"),
        ] {
            opts.env.insert(k.into(), Some(v.into()));
        }
        let repo = Self { rt, opts, _home: home, dir: tempfile::tempdir().unwrap() };
        repo.git(&["init", "-b", "main"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn git(&self, args: &[&str]) -> String {
        self.rt.git(args, self.path(), "test", &self.opts).unwrap().stdout_text()
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        fs::write(self.path().join(name), bytes).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.path().join(name)).unwrap()
    }

    /// Commits everything as it is.
    fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-m", message]);
    }

    /// A file's bytes in HEAD.
    fn committed(&self, name: &str) -> Vec<u8> {
        self.rt.git(&["show", &format!("HEAD:{name}")], self.path(), "test", &self.opts).unwrap().stdout
    }

    fn files(&self) -> Vec<WorkingDirectoryFile> {
        get_status(&self.rt, self.path(), true).unwrap().unwrap().files
    }

    fn file(&self, name: &str) -> WorkingDirectoryFile {
        self.files().into_iter().find(|f| f.path == name).unwrap_or_else(|| panic!("{name} isn't changed"))
    }

    fn diff(&self, file: &WorkingDirectoryFile) -> FileDiff {
        get_working_directory_diff(&self.rt, self.path(), file, &self.opts).unwrap()
    }

    fn commit(&self, message: &str, files: &[FileToCommit]) -> Result<String, espalier_git::GitError> {
        create_commit(&self.rt, self.path(), message, files, &self.opts)
    }

    fn head_message(&self) -> String {
        self.git(&["log", "-1", "--format=%B"]).trim_end().to_string()
    }
}


impl Repo {
    fn branch(&self, name: &str) {
        self.git(&["checkout", "-q", "-b", name]);
    }
    fn checkout(&self, name: &str) {
        self.git(&["checkout", "-q", name]);
    }
    fn progress(&self) -> Option<InProgress> {
        in_progress(&git_dir(&self.rt, self.path(), &self.opts).unwrap())
    }
    fn count(&self) -> usize {
        self.git(&["rev-list", "--count", "HEAD"]).trim().parse().unwrap()
    }
    fn exists(&self, name: &str) -> bool {
        self.path().join(name).exists()
    }
}

/// main and feature both change a.txt's one line.
fn conflicting() -> Repo {
    let repo = Repo::new();
    repo.write("a.txt", b"base\n");
    repo.write("keep.txt", b"kept\n");
    repo.commit_all("Start");
    repo.branch("feature");
    repo.write("a.txt", b"feature\n");
    repo.write("f.txt", b"from feature\n");
    repo.commit_all("Feature work");
    repo.checkout("main");
    repo.write("a.txt", b"main\n");
    repo.commit_all("Main work");
    repo
}

#[test]
fn merges_cleanly_and_says_when_up_to_date() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    repo.branch("feature");
    repo.write("b.txt", b"two\n");
    repo.commit_all("Add b");
    repo.checkout("main");
    repo.write("c.txt", b"three\n");
    repo.commit_all("Add c");
    assert_eq!(merge(&repo.rt, repo.path(), "feature", false, &repo.opts).unwrap(), OperationResult::Completed);
    assert!(repo.exists("b.txt"));
    assert_eq!(repo.git(&["log", "-1", "--format=%P"]).split_whitespace().count(), 2, "a merge commit");
    assert_eq!(merge(&repo.rt, repo.path(), "feature", false, &repo.opts).unwrap(), OperationResult::AlreadyUpToDate);
}

#[test]
fn squash_merges_into_one_commit() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    repo.branch("feature");
    repo.write("b.txt", b"two\n");
    repo.commit_all("Add b");
    repo.write("c.txt", b"three\n");
    repo.commit_all("Add c");
    repo.checkout("main");
    let before = repo.count();
    assert_eq!(merge(&repo.rt, repo.path(), "feature", true, &repo.opts).unwrap(), OperationResult::Completed);
    assert_eq!(repo.count(), before + 1);
    assert_eq!(repo.git(&["log", "-1", "--format=%P"]).split_whitespace().count(), 1, "an ordinary commit");
    assert!(repo.exists("b.txt") && repo.exists("c.txt"));
    assert!(repo.progress().is_none());
    // Squashing it again has nothing to add.
    assert_eq!(merge(&repo.rt, repo.path(), "feature", true, &repo.opts).unwrap(), OperationResult::AlreadyUpToDate);
}

#[test]
fn a_conflicted_merge_waits_resolves_and_commits() {
    let repo = conflicting();
    assert_eq!(merge(&repo.rt, repo.path(), "feature", false, &repo.opts).unwrap(), OperationResult::Conflicts);
    assert_eq!(repo.progress(), Some(InProgress::Merge { theirs: Some("feature".into()) }));
    assert_eq!(conflicted_files(&repo.rt, repo.path(), &repo.opts).unwrap(), ["a.txt"]);
    // It can't be committed while a.txt has conflicts.
    assert!(commit_merge(&repo.rt, repo.path(), "Merge", &repo.opts).is_err());
    assert_eq!(conflicted_files(&repo.rt, repo.path(), &repo.opts).unwrap(), ["a.txt"], "and the refusal left it conflicted");
    let text = String::from_utf8(repo.read("a.txt")).unwrap();
    resolve_block_in_file(repo.path(), "a.txt", &text, 0, BlockChoice::Both).unwrap();
    assert_eq!(repo.read("a.txt"), b"main\nfeature\n");
    commit_merge(&repo.rt, repo.path(), "Merge feature", &repo.opts).unwrap();
    assert!(repo.progress().is_none());
    assert_eq!(repo.head_message(), "Merge feature");
    assert_eq!(repo.git(&["log", "-1", "--format=%P"]).split_whitespace().count(), 2);
    assert_eq!(repo.committed("f.txt"), b"from feature\n");
}

#[test]
fn a_merge_commit_takes_every_tracked_change() {
    let repo = conflicting();
    repo.write("keep.txt", b"kept, and edited\n");
    assert_eq!(merge(&repo.rt, repo.path(), "feature", false, &repo.opts).unwrap(), OperationResult::Conflicts);
    let file = repo.file("a.txt");
    resolve_with_side(&repo.rt, repo.path(), &file, Side::Theirs, &repo.opts).unwrap();
    commit_merge(&repo.rt, repo.path(), "Merge feature", &repo.opts).unwrap();
    assert_eq!(repo.committed("a.txt"), b"feature\n");
    // Git stages every tracked change for the merge, as the Mac does.
    assert_eq!(repo.committed("keep.txt"), b"kept, and edited\n");
}

#[test]
fn aborting_a_merge_puts_everything_back() {
    let repo = conflicting();
    let head = repo.git(&["rev-parse", "HEAD"]);
    assert_eq!(merge(&repo.rt, repo.path(), "feature", false, &repo.opts).unwrap(), OperationResult::Conflicts);
    abort_merge(&repo.rt, repo.path(), &repo.opts).unwrap();
    assert!(repo.progress().is_none());
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(repo.read("a.txt"), b"main\n");
    assert!(!repo.exists("f.txt"));
    assert!(repo.files().is_empty());
}

#[test]
fn takes_either_side_of_each_kind_of_conflict() {
    // (setup on main, setup on feature, side, expected a.txt or None)
    type Change = fn(&Repo);
    let modify_main: Change = |r| r.write("a.txt", b"main\n");
    let modify_feature: Change = |r| r.write("a.txt", b"feature\n");
    let delete: Change = |r| fs::remove_file(r.path().join("a.txt")).unwrap();
    let cases: [(&str, Change, Change, Side, Option<&[u8]>); 6] = [
        ("both modified, ours", modify_main, modify_feature, Side::Ours, Some(b"main\n")),
        ("both modified, theirs", modify_main, modify_feature, Side::Theirs, Some(b"feature\n")),
        ("deleted by us, ours", delete, modify_feature, Side::Ours, None),
        ("deleted by us, theirs", delete, modify_feature, Side::Theirs, Some(b"feature\n")),
        ("deleted by them, ours", modify_main, delete, Side::Ours, Some(b"main\n")),
        ("deleted by them, theirs", modify_main, delete, Side::Theirs, None),
    ];
    for (name, on_main, on_feature, side, expected) in cases {
        let repo = Repo::new();
        repo.write("a.txt", b"base\n");
        repo.commit_all("Start");
        repo.branch("feature");
        on_feature(&repo);
        repo.commit_all("Feature");
        repo.checkout("main");
        on_main(&repo);
        repo.commit_all("Main");
        assert_eq!(merge(&repo.rt, repo.path(), "feature", false, &repo.opts).unwrap(), OperationResult::Conflicts, "{name}");
        if name.starts_with("deleted") {
            assert!(commit_merge(&repo.rt, repo.path(), "Merge", &repo.opts).is_err(), "{name}: no side taken yet");
        }
        resolve_with_side(&repo.rt, repo.path(), &repo.file("a.txt"), side, &repo.opts).unwrap();
        assert!(conflicted_files(&repo.rt, repo.path(), &repo.opts).unwrap().is_empty(), "{name}");
        commit_merge(&repo.rt, repo.path(), "Merge", &repo.opts).unwrap();
        match expected {
            Some(bytes) => assert_eq!(repo.committed("a.txt"), bytes, "{name}"),
            None => assert!(!repo.exists("a.txt") && repo.git(&["ls-files", "a.txt"]).is_empty(), "{name}"),
        }
    }
}

#[test]
fn both_added_takes_a_side() {
    let repo = Repo::new();
    repo.write("base.txt", b"x\n");
    repo.commit_all("Start");
    repo.branch("feature");
    repo.write("new.txt", b"feature's\n");
    repo.commit_all("Feature");
    repo.checkout("main");
    repo.write("new.txt", b"main's\n");
    repo.commit_all("Main");
    assert_eq!(merge(&repo.rt, repo.path(), "feature", false, &repo.opts).unwrap(), OperationResult::Conflicts);
    resolve_with_side(&repo.rt, repo.path(), &repo.file("new.txt"), Side::Theirs, &repo.opts).unwrap();
    commit_merge(&repo.rt, repo.path(), "Merge", &repo.opts).unwrap();
    assert_eq!(repo.committed("new.txt"), b"feature's\n");
}

#[test]
fn marks_a_hand_resolved_file() {
    let repo = conflicting();
    merge(&repo.rt, repo.path(), "feature", false, &repo.opts).unwrap();
    repo.write("a.txt", b"by hand\n");
    mark_resolved(&repo.rt, repo.path(), "a.txt", &repo.opts).unwrap();
    assert!(conflicted_files(&repo.rt, repo.path(), &repo.opts).unwrap().is_empty());
}

#[test]
fn refuses_a_block_resolution_after_the_file_changed() {
    let repo = conflicting();
    merge(&repo.rt, repo.path(), "feature", false, &repo.opts).unwrap();
    let text = String::from_utf8(repo.read("a.txt")).unwrap();
    repo.write("a.txt", b"edited meanwhile\n");
    assert!(resolve_block_in_file(repo.path(), "a.txt", &text, 0, BlockChoice::Ours).is_err());
    assert_eq!(repo.read("a.txt"), b"edited meanwhile\n");
}

#[test]
fn rebases_cleanly() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    repo.branch("topic");
    repo.write("t.txt", b"topic\n");
    repo.commit_all("Topic work");
    repo.checkout("main");
    repo.write("m.txt", b"main\n");
    repo.commit_all("Main work");
    repo.checkout("topic");
    assert_eq!(rebase(&repo.rt, repo.path(), "refs/heads/main", &repo.opts).unwrap(), OperationResult::Completed);
    assert_eq!(repo.git(&["log", "--format=%s"]).lines().collect::<Vec<_>>(), ["Topic work", "Main work", "Start"]);
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "topic", "the branch moved, not a detached HEAD");
    assert_eq!(rebase(&repo.rt, repo.path(), "refs/heads/main", &repo.opts).unwrap(), OperationResult::AlreadyUpToDate);
}

#[test]
fn a_conflicted_rebase_continues_after_resolving() {
    let repo = conflicting();
    repo.checkout("feature");
    assert_eq!(rebase(&repo.rt, repo.path(), "refs/heads/main", &repo.opts).unwrap(), OperationResult::Conflicts);
    assert!(matches!(repo.progress(), Some(InProgress::Rebase { branch: Some(b), step: Some((1, 1)), .. }) if b == "feature"));
    assert!(continue_rebase(&repo.rt, repo.path(), &repo.opts).is_err(), "not while a.txt has conflicts");
    resolve_with_side(&repo.rt, repo.path(), &repo.file("a.txt"), Side::Theirs, &repo.opts).unwrap();
    assert_eq!(continue_rebase(&repo.rt, repo.path(), &repo.opts).unwrap(), OperationResult::Completed);
    assert!(repo.progress().is_none());
    assert_eq!(repo.head_message(), "Feature work", "its message kept");
    assert_eq!(repo.committed("a.txt"), b"feature\n");
    assert_eq!(repo.git(&["log", "--format=%s"]).lines().collect::<Vec<_>>(), ["Feature work", "Main work", "Start"]);
}

#[test]
fn a_rebase_skips_a_commit_left_empty() {
    let repo = conflicting();
    repo.checkout("feature");
    rebase(&repo.rt, repo.path(), "refs/heads/main", &repo.opts).unwrap();
    // Taking main's side for everything leaves the commit with only f.txt;
    // remove that too and the commit has nothing left.
    resolve_with_side(&repo.rt, repo.path(), &repo.file("a.txt"), Side::Ours, &repo.opts).unwrap();
    repo.git(&["rm", "-q", "--cached", "f.txt"]);
    fs::remove_file(repo.path().join("f.txt")).unwrap();
    assert_eq!(continue_rebase(&repo.rt, repo.path(), &repo.opts).unwrap(), OperationResult::Completed);
    assert_eq!(repo.git(&["log", "--format=%s"]).lines().collect::<Vec<_>>(), ["Main work", "Start"]);
}

#[test]
fn aborting_a_rebase_puts_the_branch_back() {
    let repo = conflicting();
    repo.checkout("feature");
    let head = repo.git(&["rev-parse", "HEAD"]);
    rebase(&repo.rt, repo.path(), "refs/heads/main", &repo.opts).unwrap();
    abort_rebase(&repo.rt, repo.path(), &repo.opts).unwrap();
    assert!(repo.progress().is_none());
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "feature");
}

#[test]
fn undoing_a_side_brings_the_conflict_back() {
    let repo = conflicting();
    merge(&repo.rt, repo.path(), "feature", false, &repo.opts).unwrap();
    let marked = repo.read("a.txt");
    resolve_with_side(&repo.rt, repo.path(), &repo.file("a.txt"), Side::Ours, &repo.opts).unwrap();
    assert!(conflicted_files(&repo.rt, repo.path(), &repo.opts).unwrap().is_empty());
    undo_resolution(&repo.rt, repo.path(), "a.txt", &repo.opts).unwrap();
    assert_eq!(conflicted_files(&repo.rt, repo.path(), &repo.opts).unwrap(), ["a.txt"]);
    // The same sides come back; git labels them "ours" and "theirs" now.
    let sides = |bytes: Vec<u8>| {
        espalier_git::parse_conflicts(&String::from_utf8(bytes).unwrap())
            .into_iter()
            .map(|b| match b {
                espalier_git::ConflictBlock::Conflict { ours, theirs, .. } => (ours, theirs),
                espalier_git::ConflictBlock::Common(lines) => (lines, vec![]),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(sides(repo.read("a.txt")), sides(marked));
}
