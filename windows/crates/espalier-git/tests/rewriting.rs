// Cherry-picks, reverts, resets, squashes and reorders in throwaway
// repositories with the bundled git, conflicts and refusals included.

#![allow(dead_code)]

use std::fs;
use std::path::Path;

use espalier_git::{
    abort_sequencer, check_tag_name, checkout_commit, create_branch_at, create_tag, delete_tag, cherry_pick, continue_rebase, continue_sequencer, create_commit, get_status,
    get_working_directory_diff, git_dir, in_progress, reorder, reset_to, resolve_with_side, revert, squash, ExecOptions, FileDiff, FileToCommit,
    GitRuntime, InProgress, OperationResult, Side, WorkingDirectoryFile,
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


impl Repo {
    fn sha(&self, rev: &str) -> String {
        self.git(&["rev-parse", rev]).trim().to_string()
    }
    fn subjects(&self) -> Vec<String> {
        self.git(&["log", "--format=%s"]).lines().map(String::from).collect()
    }
    /// Commits `name` with `text` as its own commit.
    fn change(&self, name: &str, text: &str, message: &str) -> String {
        self.write(name, text.as_bytes());
        self.commit_all(message);
        self.sha("HEAD")
    }
}

#[test]
fn cherry_picks_commits_in_order() {
    let repo = Repo::new();
    repo.change("a.txt", "a\n", "Start");
    repo.branch("feature");
    let one = repo.change("b.txt", "b\n", "Add b");
    let two = repo.change("c.txt", "c\n", "Add c");
    repo.checkout("main");
    assert_eq!(cherry_pick(&repo.rt, repo.path(), &[one, two], &repo.opts).unwrap(), OperationResult::Completed);
    assert_eq!(repo.subjects(), ["Add c", "Add b", "Start"]);
    assert!(repo.exists("b.txt") && repo.exists("c.txt"));
}

#[test]
fn a_cherry_pick_conflict_continues_and_keeps_an_emptied_commit() {
    let repo = Repo::new();
    repo.change("a.txt", "base\n", "Start");
    repo.branch("feature");
    let picked = repo.change("a.txt", "feature\n", "Feature edit");
    repo.checkout("main");
    repo.change("a.txt", "main\n", "Main edit");
    assert_eq!(cherry_pick(&repo.rt, repo.path(), &[picked], &repo.opts).unwrap(), OperationResult::Conflicts);
    assert_eq!(repo.progress(), Some(InProgress::CherryPick));
    assert!(continue_sequencer(&repo.rt, repo.path(), &repo.opts).is_err(), "not while a.txt has conflicts");
    // Keeping main's side leaves the commit with nothing: it's kept, empty.
    resolve_with_side(&repo.rt, repo.path(), &repo.file("a.txt"), Side::Ours, &repo.opts).unwrap();
    assert_eq!(continue_sequencer(&repo.rt, repo.path(), &repo.opts).unwrap(), OperationResult::Completed);
    assert!(repo.progress().is_none());
    assert_eq!(repo.subjects(), ["Feature edit", "Main edit", "Start"]);
    assert_eq!(repo.read("a.txt"), b"main\n");
}

#[test]
fn a_conflicted_cherry_pick_of_two_continues_to_the_second() {
    let repo = Repo::new();
    repo.change("a.txt", "base\n", "Start");
    repo.branch("feature");
    let one = repo.change("a.txt", "feature\n", "Feature edit");
    let two = repo.change("b.txt", "b\n", "Add b");
    repo.checkout("main");
    repo.change("a.txt", "main\n", "Main edit");
    assert_eq!(cherry_pick(&repo.rt, repo.path(), &[one, two], &repo.opts).unwrap(), OperationResult::Conflicts);
    resolve_with_side(&repo.rt, repo.path(), &repo.file("a.txt"), Side::Theirs, &repo.opts).unwrap();
    assert_eq!(continue_sequencer(&repo.rt, repo.path(), &repo.opts).unwrap(), OperationResult::Completed);
    assert_eq!(repo.subjects(), ["Add b", "Feature edit", "Main edit", "Start"]);
    assert_eq!(repo.read("a.txt"), b"feature\n");
}

#[test]
fn aborting_a_cherry_pick_puts_the_branch_back() {
    let repo = Repo::new();
    repo.change("a.txt", "base\n", "Start");
    repo.branch("feature");
    let picked = repo.change("a.txt", "feature\n", "Feature edit");
    repo.checkout("main");
    let head = repo.change("a.txt", "main\n", "Main edit");
    cherry_pick(&repo.rt, repo.path(), &[picked], &repo.opts).unwrap();
    abort_sequencer(&repo.rt, repo.path(), &repo.opts).unwrap();
    assert!(repo.progress().is_none());
    assert_eq!(repo.sha("HEAD"), head);
    assert_eq!(repo.read("a.txt"), b"main\n");
}

#[test]
fn reverts_a_commit_and_a_merge() {
    let repo = Repo::new();
    repo.change("a.txt", "one\n", "Start");
    let added = repo.change("b.txt", "b\n", "Add b");
    assert_eq!(revert(&repo.rt, repo.path(), &added, &repo.opts).unwrap(), OperationResult::Completed);
    assert!(!repo.exists("b.txt"));
    assert_eq!(repo.subjects()[0], "Revert \"Add b\"");
    // A merge reverts against its first parent.
    repo.branch("feature");
    repo.change("c.txt", "c\n", "Add c");
    repo.checkout("main");
    repo.change("d.txt", "d\n", "Add d");
    repo.git(&["merge", "-q", "--no-edit", "feature"]);
    let merge = repo.sha("HEAD");
    assert_eq!(revert(&repo.rt, repo.path(), &merge, &repo.opts).unwrap(), OperationResult::Completed);
    assert!(!repo.exists("c.txt") && repo.exists("d.txt"));
}

#[test]
fn a_conflicted_revert_continues() {
    let repo = Repo::new();
    repo.change("a.txt", "one\n", "Start");
    let edit = repo.change("a.txt", "two\n", "Edit");
    repo.change("a.txt", "three\n", "Edit again");
    assert_eq!(revert(&repo.rt, repo.path(), &edit, &repo.opts).unwrap(), OperationResult::Conflicts);
    assert_eq!(repo.progress(), Some(InProgress::Revert));
    resolve_with_side(&repo.rt, repo.path(), &repo.file("a.txt"), Side::Theirs, &repo.opts).unwrap();
    assert_eq!(continue_sequencer(&repo.rt, repo.path(), &repo.opts).unwrap(), OperationResult::Completed);
    assert!(repo.progress().is_none());
    assert_eq!(repo.read("a.txt"), b"one\n");
    assert_eq!(repo.subjects()[0], "Revert \"Edit\"");
}

#[test]
fn resets_keeping_the_changes() {
    let repo = Repo::new();
    let start = repo.change("a.txt", "one\n", "Start");
    repo.change("a.txt", "two\n", "Edit");
    repo.change("b.txt", "b\n", "Add b");
    reset_to(&repo.rt, repo.path(), &start, &repo.opts).unwrap();
    assert_eq!(repo.sha("HEAD"), start);
    assert_eq!(repo.read("a.txt"), b"two\n");
    assert!(repo.exists("b.txt"));
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "main");
}

#[test]
fn checks_out_a_commit_without_a_branch() {
    let repo = Repo::new();
    let start = repo.change("a.txt", "one\n", "Start");
    repo.change("a.txt", "two\n", "Edit");
    checkout_commit(&repo.rt, repo.path(), &start, &repo.opts).unwrap();
    assert_eq!(repo.sha("HEAD"), start);
    assert!(repo.git(&["branch", "--show-current"]).trim().is_empty());
}

fn four() -> (Repo, Vec<String>) {
    let repo = Repo::new();
    let shas = vec![
        repo.change("a.txt", "a\n", "One"),
        repo.change("b.txt", "b\n", "Two"),
        repo.change("c.txt", "c\n", "Three"),
        repo.change("d.txt", "d\n", "Four"),
    ];
    (repo, shas)
}

#[test]
fn squashes_into_an_older_commit_with_a_new_message() {
    let (repo, s) = four();
    assert_eq!(squash(&repo.rt, repo.path(), &[s[3].clone()], &s[1], "Two and four\n\nTogether.", &repo.opts).unwrap(), OperationResult::Completed);
    assert_eq!(repo.subjects(), ["Three", "Two and four", "One"]);
    assert_eq!(repo.git(&["log", "-1", "--skip=1", "--format=%B"]).trim(), "Two and four\n\nTogether.");
    assert_eq!(repo.git(&["show", "--name-only", "--format=", "HEAD~1"]).lines().collect::<Vec<_>>(), ["b.txt", "d.txt"]);
    assert!(repo.files().is_empty());
}

#[test]
fn squashes_with_the_combined_messages_and_the_root() {
    let (repo, s) = four();
    assert_eq!(squash(&repo.rt, repo.path(), &[s[1].clone(), s[2].clone()], &s[0], "", &repo.opts).unwrap(), OperationResult::Completed);
    assert_eq!(repo.subjects(), ["Four", "One"]);
    assert_eq!(repo.git(&["log", "-1", "--skip=1", "--format=%B"]).trim(), "One\n\nTwo\n\nThree");
    assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]).trim(), "2");
}

#[test]
fn refuses_to_squash_into_itself_or_across_a_merge() {
    let (repo, s) = four();
    assert!(squash(&repo.rt, repo.path(), &[s[1].clone()], &s[1], "", &repo.opts).is_err());
    repo.branch("side");
    repo.change("e.txt", "e\n", "Side");
    repo.checkout("main");
    repo.change("f.txt", "f\n", "Five");
    repo.git(&["merge", "-q", "--no-edit", "side"]);
    let head = repo.sha("HEAD");
    assert!(squash(&repo.rt, repo.path(), &[head.clone()], &s[0], "", &repo.opts).is_err());
    assert_eq!(repo.sha("HEAD"), head, "nothing rewritten");
}

#[test]
fn moves_commits() {
    let (repo, s) = four();
    // Four below Two: One, Four, Two, Three.
    assert_eq!(reorder(&repo.rt, repo.path(), &[s[3].clone()], Some(&s[1]), &repo.opts).unwrap(), OperationResult::Completed);
    assert_eq!(repo.subjects(), ["Three", "Two", "Four", "One"]);
    // One to the top.
    let one = repo.git(&["rev-list", "--max-parents=0", "HEAD"]).trim().to_string();
    assert_eq!(reorder(&repo.rt, repo.path(), &[one], None, &repo.opts).unwrap(), OperationResult::Completed);
    assert_eq!(repo.subjects(), ["One", "Three", "Two", "Four"]);
    assert!(repo.files().is_empty());
}

#[test]
fn a_move_that_changes_nothing_does_nothing() {
    let (repo, s) = four();
    let head = repo.sha("HEAD");
    assert_eq!(reorder(&repo.rt, repo.path(), &[s[3].clone()], None, &repo.opts).unwrap(), OperationResult::AlreadyUpToDate);
    assert_eq!(repo.sha("HEAD"), head);
}

#[test]
fn a_conflicted_move_continues_as_a_rebase() {
    let repo = Repo::new();
    repo.change("a.txt", "one\n", "Start");
    let two = repo.change("a.txt", "two\n", "Two");
    let three = repo.change("a.txt", "three\n", "Three");
    assert_eq!(reorder(&repo.rt, repo.path(), &[three], Some(&two), &repo.opts).unwrap(), OperationResult::Conflicts);
    assert!(matches!(repo.progress(), Some(InProgress::Rebase { .. })));
    resolve_with_side(&repo.rt, repo.path(), &repo.file("a.txt"), Side::Theirs, &repo.opts).unwrap();
    let mut result = continue_rebase(&repo.rt, repo.path(), &repo.opts).unwrap();
    while result == OperationResult::Conflicts {
        resolve_with_side(&repo.rt, repo.path(), &repo.file("a.txt"), Side::Theirs, &repo.opts).unwrap();
        result = continue_rebase(&repo.rt, repo.path(), &repo.opts).unwrap();
    }
    assert_eq!(repo.subjects(), ["Two", "Three", "Start"]);
    assert!(repo.progress().is_none());
}

#[test]
fn takes_file_names_literally() {
    let repo = Repo::new();
    repo.change("[ab].txt", "x\n", "Start");
    let edit = repo.change("[ab].txt", "y\n", "Edit");
    repo.write("a.txt", b"untouched\n");
    repo.commit_all("Add a");
    assert_eq!(revert(&repo.rt, repo.path(), &edit, &repo.opts).unwrap(), OperationResult::Completed);
    assert_eq!(repo.read("[ab].txt"), b"x\n");
    assert_eq!(repo.read("a.txt"), b"untouched\n");
}

#[test]
fn branches_and_tags_a_commit() {
    let repo = Repo::new();
    let start = repo.change("a.txt", "one\n", "Start");
    repo.change("a.txt", "two\n", "Edit");
    create_branch_at(&repo.rt, repo.path(), "fix/old", &start, &repo.opts).unwrap();
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "fix/old");
    assert_eq!(repo.sha("HEAD"), start);
    assert!(create_branch_at(&repo.rt, repo.path(), "bad..name", &start, &repo.opts).is_err());

    create_tag(&repo.rt, repo.path(), "v1.0", &start, &repo.opts).unwrap();
    assert_eq!(repo.sha("v1.0"), start);
    assert!(check_tag_name(&repo.rt, repo.path(), "v1.0", &repo.opts).is_err(), "already exists");
    assert!(check_tag_name(&repo.rt, repo.path(), "-v2", &repo.opts).is_err());
    assert!(check_tag_name(&repo.rt, repo.path(), "a b", &repo.opts).is_err());
    delete_tag(&repo.rt, repo.path(), "v1.0", &repo.opts).unwrap();
    assert!(repo.git(&["tag"]).trim().is_empty());
}

#[test]
fn squashing_into_a_newer_commit_keeps_the_order_they_were_made_in() {
    let repo = Repo::new();
    repo.change("a.txt", "zero\n", "Start");
    let one = repo.change("a.txt", "one\n", "One");
    repo.change("b.txt", "b\n", "Between");
    let two = repo.change("a.txt", "two\n", "Two");
    repo.change("c.txt", "c\n", "Last");
    // Each commit changes the line the one before it wrote, so another
    // order conflicts.
    assert_eq!(squash(&repo.rt, repo.path(), &[one], &two, "", &repo.opts).unwrap(), OperationResult::Completed);
    assert_eq!(repo.subjects(), ["Last", "One", "Between", "Start"]);
    assert_eq!(repo.git(&["log", "-1", "--skip=1", "--format=%B"]).trim(), "One\n\nTwo");
    assert_eq!(repo.committed("a.txt"), b"two\n");
    assert!(repo.files().is_empty());
}

#[test]
fn a_rewrite_that_fails_without_conflicts_is_aborted() {
    type Run = fn(&Repo, &[String]) -> Result<OperationResult, espalier_git::GitError>;
    let cases: [(&str, Run); 4] = [
        ("squash", |r, s| squash(&r.rt, r.path(), &[s[3].clone()], &s[1], "Both", &r.opts)),
        ("reorder", |r, s| reorder(&r.rt, r.path(), &[s[3].clone()], Some(&s[1]), &r.opts)),
        ("cherry-pick", |r, s| cherry_pick(&r.rt, r.path(), &[s[4].clone()], &r.opts)),
        ("revert", |r, s| revert(&r.rt, r.path(), &s[3], &r.opts)),
    ];
    for (name, run) in cases {
        let (repo, mut shas) = four();
        repo.branch("side");
        shas.push(repo.change("e.txt", "e\n", "Side"));
        repo.checkout("main");
        let head = repo.sha("HEAD");
        // A commit message hook runs for each of them.
        fs::write(repo.path().join(".git/hooks/prepare-commit-msg"), "#!/bin/sh\necho refused >&2\nexit 1\n").unwrap();
        let error = run(&repo, &shas).unwrap_err();
        assert!(error.to_string().contains("refused"), "{name}: {error}");
        assert_eq!(repo.progress(), None, "{name}");
        assert_eq!(repo.sha("HEAD"), head, "{name}");
        assert_eq!(repo.sha("main"), head, "{name}");
        assert!(repo.files().is_empty(), "{name}");
    }
}

#[test]
fn a_squash_whose_changes_cancel_out_is_aborted() {
    let repo = Repo::new();
    repo.change("a.txt", "one\n", "Start");
    let there = repo.change("a.txt", "two\n", "There");
    let back = repo.change("a.txt", "one\n", "And back");
    assert!(squash(&repo.rt, repo.path(), &[back.clone()], &there, "Nothing", &repo.opts).is_err());
    assert_eq!(repo.progress(), None);
    assert_eq!(repo.sha("HEAD"), back);
}

#[test]
fn nothing_starts_over_an_operation_in_progress() {
    let repo = Repo::new();
    let start = repo.change("a.txt", "one\n", "Start");
    repo.branch("side");
    let side = repo.change("a.txt", "side\n", "Side");
    repo.checkout("main");
    let two = repo.change("a.txt", "two\n", "Two");
    assert_eq!(cherry_pick(&repo.rt, repo.path(), &[side], &repo.opts).unwrap(), OperationResult::Conflicts);
    assert!(revert(&repo.rt, repo.path(), &two, &repo.opts).is_err());
    assert!(squash(&repo.rt, repo.path(), &[two], &start, "", &repo.opts).is_err());
    assert_eq!(repo.progress(), Some(InProgress::CherryPick));
}

#[test]
fn a_revert_that_cant_be_committed_leaves_other_changes_alone() {
    let (repo, s) = four();
    fs::write(repo.path().join(".git/hooks/prepare-commit-msg"), "#!/bin/sh\nexit 1\n").unwrap();
    repo.write("a.txt", b"edited\n");
    repo.write("new.txt", b"new\n");
    assert!(revert(&repo.rt, repo.path(), &s[3], &repo.opts).is_err());
    assert_eq!(fs::read(repo.path().join("a.txt")).unwrap(), b"edited\n");
    assert!(repo.exists("new.txt") && repo.exists("d.txt"));
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "");
}

#[test]
fn a_cherry_pick_blocked_before_its_first_commit_can_be_tried_again() {
    let (repo, _) = four();
    repo.branch("side");
    let picked = [repo.change("e.txt", "e\n", "Five"), repo.change("f.txt", "f\n", "Six")];
    repo.checkout("main");
    // In the way of the first.
    repo.write("e.txt", b"mine\n");
    assert!(cherry_pick(&repo.rt, repo.path(), &picked, &repo.opts).is_err());
    assert_eq!(fs::read(repo.path().join("e.txt")).unwrap(), b"mine\n");
    fs::remove_file(repo.path().join("e.txt")).unwrap();
    assert_eq!(cherry_pick(&repo.rt, repo.path(), &picked, &repo.opts).unwrap(), OperationResult::Completed);
}
