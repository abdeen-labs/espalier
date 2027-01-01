// Merges, rebases, and resolves conflicts in throwaway repositories with the
// bundled git: clean, squashed, conflicted, aborted, and each way a side
// can be taken.

#![allow(dead_code)]

use std::fs;
use std::path::Path;

use espalier_git::{unmergeable_files, 
    abort_merge, abort_rebase, clear_leftover_rebase, commit_merge, leftover_rebase, conflicted_files, continue_rebase, create_commit, get_status, get_working_directory_diff, git_dir,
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
fn clearing_a_leftover_rebase_keeps_the_branch_and_the_changes() {
    let repo = conflicting();
    let dir = git_dir(&repo.rt, repo.path(), &repo.opts).unwrap();
    let onto = "refs/heads/feature";
    rebase(&repo.rt, repo.path(), onto, &repo.opts).unwrap();
    // One that can go on is never cleared.
    assert_eq!(leftover_rebase(&dir), None);
    assert!(clear_leftover_rebase(&repo.rt, repo.path(), &repo.opts).is_err());
    assert!(in_progress(&dir).is_some());
    abort_rebase(&repo.rt, repo.path(), &repo.opts).unwrap();

    let tip = repo.git(&["rev-parse", "HEAD"]);
    repo.write("kept.txt", b"kept\n");
    fs::create_dir(dir.join("rebase-merge")).unwrap();
    fs::write(dir.join("rebase-merge").join("head-name"), "refs/heads/main\n").unwrap();
    assert_eq!(in_progress(&dir), None);
    assert_eq!(leftover_rebase(&dir).map(|l| l.has_autostash), Some(false));
    assert!(rebase(&repo.rt, repo.path(), onto, &repo.opts).is_err());
    clear_leftover_rebase(&repo.rt, repo.path(), &repo.opts).unwrap();
    assert_eq!(leftover_rebase(&dir), None);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "main");
    assert_eq!(repo.read("kept.txt"), b"kept\n");
    assert_eq!(rebase(&repo.rt, repo.path(), onto, &repo.opts).unwrap(), OperationResult::Conflicts);

    // `git am` stopped on a patch isn't a rebase to clear.
    abort_rebase(&repo.rt, repo.path(), &repo.opts).unwrap();
    fs::create_dir(dir.join("rebase-apply")).unwrap();
    fs::write(dir.join("rebase-apply").join("applying"), "").unwrap();
    assert_eq!(leftover_rebase(&dir), None);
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

// MARK: Resolutions made elsewhere

use espalier_git::{apply_resolutions, commits_of_sides, merge_head_branch, read_conflicted, resolution_source, ConflictedText, FileChange, NotApplied};

/// main and feature conflict in every file of `names`, and in "gone.txt",
/// which main deleted.
fn conflicting_in(names: &[&str]) -> Repo {
    let repo = Repo::new();
    let write = |text: &[u8]| names.iter().for_each(|n| repo.write(n, text));
    write(b"base\n");
    repo.write("gone.txt", b"base\n");
    repo.commit_all("Start");
    repo.branch("feature");
    write(b"feature\n");
    repo.write("gone.txt", b"feature\n");
    repo.commit_all("Feature work");
    repo.checkout("main");
    write(b"main\n");
    fs::remove_file(repo.path().join("gone.txt")).unwrap();
    repo.commit_all("Main work");
    assert_eq!(merge(&repo.rt, repo.path(), "feature", false, &repo.opts).unwrap(), OperationResult::Conflicts);
    repo
}

fn text(repo: &Repo, name: &str) -> String {
    match read_conflicted(repo.path(), &repo.file(name), 1_000) {
        ConflictedText::Text(text) => text,
        other => panic!("{other:?}"),
    }
}

fn apply(repo: &Repo, changes: &[(&str, FileChange)]) -> Vec<(String, NotApplied)> {
    let changes: Vec<_> = changes.iter().map(|(path, change)| (path.to_string(), change.clone())).collect();
    apply_resolutions(&repo.rt, repo.path(), &changes, &repo.opts).unwrap()
}

#[test]
fn resolutions_are_written_and_staged_only_over_what_was_resolved() {
    let repo = conflicting_in(&["[a].txt", "a", "edited.txt", "fixed.txt", "staged.txt", "side.txt"]);
    let resolved = |name: &str| FileChange::Text { expected: text(&repo, name), resolved: "both\r\n".into() };
    let names = ["[a].txt", "edited.txt", "fixed.txt", "staged.txt"];
    let mut changes: Vec<_> = names.iter().map(|n| (*n, resolved(n))).collect();
    changes.extend([("side.txt", FileChange::Side(Side::Theirs)), ("gone.txt", FileChange::Keep), ("a", FileChange::Delete)]);
    let edited = [text(&repo, "edited.txt").as_bytes(), b"more\n"].concat();
    repo.write("edited.txt", &edited);
    repo.write("fixed.txt", b"mine\n");
    repo.write("staged.txt", b"mine\n");
    repo.git(&["add", "staged.txt"]);
    let left = apply(&repo, &changes);
    assert_eq!(
        left,
        [
            ("edited.txt".into(), NotApplied::ChangedSinceResolution),
            ("fixed.txt".into(), NotApplied::AlreadyResolved),
            ("staged.txt".into(), NotApplied::AlreadyResolved),
            // Neither side deleted it.
            ("a".into(), NotApplied::AlreadyResolved),
        ]
    );
    assert_eq!(conflicted_files(&repo.rt, repo.path(), &repo.opts).unwrap(), ["a", "edited.txt", "fixed.txt"]);
    assert_eq!(repo.git(&["show", ":[a].txt"]), "both\r\n");
    assert_eq!(repo.read("[a].txt"), b"both\r\n");
    assert_eq!(repo.read("edited.txt"), edited);
    assert_eq!((repo.read("fixed.txt"), repo.read("staged.txt")), (b"mine\n".to_vec(), b"mine\n".to_vec()));
    assert_eq!(repo.read("side.txt"), b"feature\n");
    assert_eq!(repo.read("gone.txt"), b"feature\n");
}

#[test]
fn a_deletion_can_be_accepted() {
    let repo = conflicting_in(&["a.txt"]);
    assert_eq!(read_conflicted(repo.path(), &repo.file("gone.txt"), 1_000), ConflictedText::DeletedBy(Side::Ours));
    assert_eq!(apply(&repo, &[("gone.txt", FileChange::Delete)]), []);
    assert!(!repo.exists("gone.txt"));
    assert_eq!(conflicted_files(&repo.rt, repo.path(), &repo.opts).unwrap(), ["a.txt"]);
}

#[test]
fn conflicted_files_that_cannot_be_written_back_are_not_read() {
    let repo = conflicting_in(&["a.txt"]);
    let mut file = repo.file("a.txt");
    assert_eq!(read_conflicted(repo.path(), &file, 5), ConflictedText::TooLarge);
    repo.write("a.txt", b"caf\xe9\n<<<<<<< a\n=======\n>>>>>>> b\n");
    assert_eq!(read_conflicted(repo.path(), &file, 1_000), ConflictedText::Unreadable);
    let outside = tempfile::NamedTempFile::new().unwrap();
    file.path = format!("../{}", outside.path().file_name().unwrap().to_string_lossy());
    let found = read_conflicted(repo.path(), &file, 1_000);
    assert_eq!(found, ConflictedText::OutsideRepository);
    file.path = "missing.txt".into();
    assert_eq!(read_conflicted(repo.path(), &file, 1_000), ConflictedText::UnresolvablePath);
}

#[test]
fn a_resolution_is_shown_against_the_file_on_disk() {
    let repo = conflicting_in(&["a.txt"]);
    repo.git(&["config", "core.autocrlf", "true"]);
    let lines = |change: Result<&str, Side>, path: &str| {
        let source = resolution_source(&repo.rt, repo.path(), path, change, &repo.opts).unwrap();
        let shown = source.load(&repo.rt, repo.path(), &repo.opts, false).unwrap();
        let changed = shown.lines.iter().filter(|l| matches!(l.kind, espalier_git::DiffLineKind::Add | espalier_git::DiffLineKind::Delete)).count();
        (source.texts(&repo.rt, repo.path(), 1_000).1.unwrap(), changed)
    };
    assert_eq!(lines(Ok("main\n"), "a.txt"), ("main\n".into(), 4));
    // As a checkout would write it.
    assert_eq!(lines(Err(Side::Theirs), "a.txt").0, "feature\r\n");
    assert_eq!(lines(Err(Side::Ours), "gone.txt").0, "");
}

#[test]
fn each_sides_commits_are_the_ones_since_they_parted() {
    let repo = conflicting_in(&["a.txt"]);
    assert_eq!(merge_head_branch(&repo.rt, repo.path(), &repo.opts).as_deref(), Some("feature"));
    let commits = |theirs: &str| commits_of_sides(&repo.rt, repo.path(), "main", theirs, 10, &repo.opts);
    let summaries = commits("feature").map(|(a, b)| [a, b].map(|c| c.into_iter().map(|c| c.summary).collect::<Vec<_>>()));
    assert_eq!(summaries.unwrap(), [["Main work"], ["Feature work"]]);
    assert!(commits("nowhere").is_none());
    repo.git(&["branch", "twin", "feature"]);
    assert_eq!(merge_head_branch(&repo.rt, repo.path(), &repo.opts), None);
}

/// `name` changed to `ours` on main and `theirs` on side, and merged.
fn conflicted(name: &str, start: &[u8], ours: &[u8], theirs: &[u8], attributes: &str) -> Repo {
    let repo = Repo::new();
    repo.write(".gitattributes", attributes.as_bytes());
    repo.write(name, start);
    repo.commit_all("Start");
    repo.branch("side");
    repo.write(name, theirs);
    repo.commit_all("Theirs");
    repo.checkout("main");
    repo.write(name, ours);
    repo.commit_all("Ours");
    assert_eq!(merge(&repo.rt, repo.path(), "side", false, &repo.opts).unwrap(), OperationResult::Conflicts);
    repo
}

#[test]
fn a_conflicted_file_without_markers_waits_for_a_side() {
    let cases: [(&str, &str, [&[u8]; 3], &str); 3] = [
        ("an image", "[a].png", [b"\x89PNG\0one", b"\x89PNG\0two", b"\x89PNG\0three"], ""),
        ("merge=binary", "a.txt", [b"one\n", b"two\n", b"three\n"], "*.txt merge=binary\n"),
        ("-merge", "a.txt", [b"one\n", b"two\n", b"three\n"], "*.txt -merge\n"),
    ];
    for (case, name, [start, ours, theirs], attributes) in cases {
        let repo = conflicted(name, start, ours, theirs, attributes);
        assert_eq!(unmergeable_files(&repo.rt, repo.path(), &repo.opts).unwrap().into_iter().collect::<Vec<_>>(), [name], "{case}");
        assert!(commit_merge(&repo.rt, repo.path(), "Merge", &repo.opts).is_err(), "{case}");
        assert_eq!(conflicted_files(&repo.rt, repo.path(), &repo.opts).unwrap(), [name], "{case}: still in conflict");
        let file = get_status(&repo.rt, repo.path(), true).unwrap().unwrap().files.into_iter().find(|f| f.path == name).unwrap();
        resolve_with_side(&repo.rt, repo.path(), &file, Side::Theirs, &repo.opts).unwrap();
        commit_merge(&repo.rt, repo.path(), "Merge", &repo.opts).unwrap();
        assert_eq!(fs::read(repo.path().join(name)).unwrap(), theirs, "{case}");
        assert!(in_progress(&git_dir(&repo.rt, repo.path(), &repo.opts).unwrap()).is_none(), "{case}");
    }
}

#[test]
fn text_with_its_markers_taken_out_is_resolved() {
    let repo = conflicted("a.txt", b"one\n", b"two\n", b"three\n", "");
    assert!(unmergeable_files(&repo.rt, repo.path(), &repo.opts).unwrap().is_empty());
    // Just as our side has it: taking it is a choice too.
    repo.write("a.txt", b"two\n");
    commit_merge(&repo.rt, repo.path(), "Merge", &repo.opts).unwrap();
}

#[test]
fn a_rebase_that_fails_without_conflicts_is_aborted() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    repo.branch("side");
    repo.write("b.txt", b"b\n");
    repo.commit_all("Side");
    repo.checkout("main");
    repo.write("c.txt", b"c\n");
    repo.commit_all("Main");
    let head = repo.git(&["rev-parse", "HEAD"]);
    fs::write(repo.path().join(".git/hooks/prepare-commit-msg"), "#!/bin/sh\nexit 1\n").unwrap();
    assert!(rebase(&repo.rt, repo.path(), "refs/heads/side", &repo.opts).is_err());
    assert!(in_progress(&git_dir(&repo.rt, repo.path(), &repo.opts).unwrap()).is_none());
    assert_eq!(repo.git(&["rev-parse", "main"]), head);
}
