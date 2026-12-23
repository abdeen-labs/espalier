// Undoing squashes, cherry-picks and reverts, cherry-picking onto other
// branches, and what a detached HEAD leaves behind, in throwaway repositories.

#![allow(dead_code)]

use std::fs;
use std::path::Path;

use espalier_git::{
    abort_sequencer, cherry_pick_onto, commits_left_behind, continue_sequencer, continue_undoable, get_status, git_dir, go_back, in_progress, resolve_with_side,
    revert, run_undoable, squash, undo_operation, CheckoutTarget, CherryPickTarget, ExecOptions, GitError, GitRuntime, OperationResult, Side, UndoOffer, Undoable,
    UndoableKind, WorkingDirectoryFile,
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
    fn progress(&self) -> Option<espalier_git::InProgress> {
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

impl Repo {
    fn status(&self) -> espalier_git::StatusResult {
        get_status(&self.rt, self.path(), true).unwrap().unwrap()
    }
    fn pick(&self, shas: &[String], target: CherryPickTarget) -> Result<Undoable, GitError> {
        cherry_pick_onto(&self.rt, self.path(), shas, &target, &self.opts)
    }
    fn undo(&self, done: &Undoable) -> Result<(), GitError> {
        undo_operation(&self.rt, self.path(), done.undo.as_ref().unwrap(), None, &self.opts)
    }
    fn on(&self) -> String {
        self.git(&["rev-parse", "--abbrev-ref", "HEAD"]).trim().to_string()
    }
}

fn local(name: &str) -> CherryPickTarget {
    CherryPickTarget::Branch(CheckoutTarget::Local(name.into()))
}

fn message(result: Result<impl std::fmt::Debug, GitError>) -> String {
    match result {
        Err(GitError::Parse(message)) => message,
        other => panic!("{other:?}"),
    }
}

/// `main` with a root commit, and `work` with one more, checked out.
fn two_branches() -> (Repo, String) {
    let r = Repo::new();
    r.change("base.txt", "base", "Base");
    r.branch("work");
    let sha = r.change("work.txt", "work", "Work");
    (r, sha)
}

#[test]
fn undoing_a_squash_brings_back_the_commits() {
    let r = Repo::new();
    r.change("a", "1", "One");
    let two = r.change("b", "2", "Two");
    let three = r.change("c", "3", "Three");
    let (result, done) = run_undoable(&r.rt, r.path(), UndoableKind::Squash, 2, &r.opts, || squash(&r.rt, r.path(), &[three.clone()], &two, "Both", &r.opts)).unwrap();
    let done = done.unwrap();
    assert_eq!((result, r.count()), (OperationResult::Completed, 2));
    assert_eq!(done.undo.as_ref().unwrap().offer(&r.status()), UndoOffer::Offered);
    r.undo(&done).unwrap();
    assert_eq!(r.sha("HEAD"), three);
    // It's done once.
    assert!(message(r.undo(&done)).contains("main has changed"));
}

#[test]
fn an_undo_never_takes_changes_or_newer_commits_away() {
    let r = Repo::new();
    let first = r.change("a", "1", "One");
    let (_, done) = run_undoable(&r.rt, r.path(), UndoableKind::Revert, 1, &r.opts, || {
        r.write("a", b"2");
        r.commit_all("Two");
        revert(&r.rt, r.path(), &r.sha("HEAD"), &r.opts)
    })
    .unwrap();
    let done = done.unwrap();
    let undo = done.undo.clone().unwrap();
    // An untracked file is a change too: the reset could overwrite it.
    r.write("new", b"mine");
    assert_eq!(undo.offer(&r.status()), UndoOffer::Held);
    assert!(message(r.undo(&done)).contains("uncommitted changes"));
    assert_eq!(r.read("new"), b"mine");
    let newer = r.change("new", "mine", "Newer");
    assert_eq!(undo.offer(&r.status()), UndoOffer::Expired);
    assert!(message(r.undo(&done)).contains("has changed"));
    assert_eq!(r.sha("HEAD"), newer);
    // On another branch at the same commit, it isn't offered either.
    r.git(&["reset", "-q", "--hard", &undo.result_tip]);
    r.branch("other");
    assert_eq!(undo.offer(&r.status()), UndoOffer::Expired);
    r.checkout("main");
    r.undo(&done).unwrap();
    assert_eq!(r.sha("HEAD"), first);
}

#[test]
fn undoing_a_cherry_pick_removes_the_copies_and_goes_back() {
    let (r, sha) = two_branches();
    let main = r.sha("main");
    let done = r.pick(&[sha.clone()], local("main")).unwrap();
    assert_eq!((r.on().as_str(), r.subjects()), ("main", vec!["Work".to_string(), "Base".into()]));
    r.undo(&done).unwrap();
    assert_eq!((r.on().as_str(), r.sha("main"), r.sha("work")), ("work", main, sha));
}

#[test]
fn a_cherry_pick_to_a_new_branch_starts_where_its_told_and_undoes_by_deleting_it() {
    let (r, sha) = two_branches();
    let done = r.pick(&[sha.clone()], CherryPickTarget::NewBranch { name: "copy".into(), start: Some("refs/heads/main".into()) }).unwrap();
    assert_eq!((r.on().as_str(), r.count()), ("copy", 2));
    assert_eq!(done.undo.as_ref().unwrap().undone_message(), None);
    r.undo(&done).unwrap();
    assert_eq!(r.on(), "work");
    assert_eq!(r.git(&["branch", "--list", "copy"]), "");
    // A name that's taken is refused before anything happens.
    assert!(r.pick(&[sha.clone()], CherryPickTarget::NewBranch { name: "main".into(), start: None }).is_err());
    assert_eq!((r.on().as_str(), r.sha("HEAD")), ("work", sha));
}

#[test]
fn a_cherry_pick_begun_detached_needs_a_branch_to_leave_its_new_one_for() {
    let (r, sha) = two_branches();
    r.git(&["checkout", "-q", "--detach", "main"]);
    let done = r.pick(&[sha], CherryPickTarget::NewBranch { name: "copy".into(), start: None }).unwrap();
    assert!(r.undo(&done).is_err());
    assert_eq!(r.on(), "copy");
    undo_operation(&r.rt, r.path(), done.undo.as_ref().unwrap(), Some(&CheckoutTarget::Local("main".into())), &r.opts).unwrap();
    assert_eq!((r.on().as_str(), r.git(&["branch", "--list", "copy"])), ("main", String::new()));
}

#[test]
fn a_cherry_pick_refuses_changes_and_operations_and_goes_back_when_git_wont() {
    let (r, sha) = two_branches();
    r.write("untracked", b"x");
    assert!(message(r.pick(&[sha.clone()], local("main"))).contains("uncommitted changes"));
    fs::remove_file(r.path().join("untracked")).unwrap();
    assert!(r.pick(&["0".repeat(40)], local("main")).is_err());
    assert_eq!((r.on().as_str(), r.files().len(), r.progress()), ("work", 0, None));
    r.checkout("main");
    r.change("work.txt", "other", "Clash");
    r.checkout("work");
    let done = r.pick(&[sha.clone()], local("main")).unwrap();
    assert_eq!((done.result, &done.undo), (OperationResult::Conflicts, &None));
    assert!(message(r.pick(&[sha], local("main"))).contains("cherry-pick first"));
}

#[test]
fn conflicts_keep_the_way_back() {
    let (r, sha) = two_branches();
    r.checkout("main");
    let clash = r.change("work.txt", "other", "Clash");
    r.checkout("work");
    // Aborted, it goes back to where it began.
    let done = r.pick(&[sha.clone()], local("main")).unwrap();
    abort_sequencer(&r.rt, r.path(), &r.opts).unwrap();
    go_back(&r.rt, r.path(), &done.operation, &r.opts);
    assert_eq!((r.on().as_str(), r.sha("main")), ("work", clash.clone()));
    // Continued, it can be undone.
    let done = r.pick(&[sha.clone()], local("main")).unwrap();
    resolve_with_side(&r.rt, r.path(), &r.file("work.txt"), Side::Theirs, &r.opts).unwrap();
    let done = continue_undoable(&r.rt, r.path(), done.operation, &r.opts, || continue_sequencer(&r.rt, r.path(), &r.opts)).unwrap();
    assert_eq!(done.result, OperationResult::Completed);
    r.undo(&done).unwrap();
    assert_eq!((r.on().as_str(), r.sha("main"), r.sha("work")), ("work", clash, sha));
}

#[test]
fn leaving_a_detached_head_counts_only_the_commits_nothing_else_has() {
    let r = Repo::new();
    r.change("a", "1", "One");
    r.git(&["checkout", "-q", "--detach"]);
    let left = |target: &str| commits_left_behind(&r.rt, r.path(), &r.sha("HEAD"), target, &r.opts);
    assert_eq!(left("refs/heads/main"), 0);
    let two = r.change("b", "2", "Two");
    r.change("c", "3", "Three");
    assert_eq!((left("refs/heads/main"), left(&two)), (2, 1));
    r.git(&["tag", "kept"]);
    assert_eq!(left("refs/heads/main"), 0);
}
