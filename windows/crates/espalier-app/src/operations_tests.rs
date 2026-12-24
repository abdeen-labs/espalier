// Operations in the window, headless: what happens when the user goes on
// to another repository while one runs, and that they take turns.

use std::path::{Path, PathBuf};

use espalier_git::{ExecOptions, GitRuntime};
use gpui::{Entity, TestAppContext, WindowHandle};

use crate::operations::Locks;
use crate::store::same_path;
use crate::views::MainWindow;

pub(crate) struct Fixture {
    pub home: tempfile::TempDir,
    pub runtime: GitRuntime,
}

impl Fixture {
    pub fn new() -> Self {
        Self { home: tempfile::tempdir().unwrap(), runtime: GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first") }
    }

    pub fn git(&self, path: &Path, args: &[&str]) -> String {
        self.runtime.git(args, path, "test", &ExecOptions::default()).unwrap().stdout_text().trim().to_string()
    }

    /// A repository on `main` with one commit, pushed to a server of its
    /// own, and one file changed since.
    pub fn repository(&self, name: &str) -> PathBuf {
        let (path, server) = (self.home.path().join(name), self.server(name));
        std::fs::create_dir(&path).unwrap();
        self.git(&path, &["init", "-b", "main"]);
        for (key, value) in [("user.name", "Joe Bloggs"), ("user.email", "joe@example.com"), ("commit.gpgsign", "false"), ("core.autocrlf", "false")] {
            self.git(&path, &["config", key, value]);
        }
        std::fs::write(path.join("notes.txt"), "one\n").unwrap();
        self.git(&path, &["add", "."]);
        self.git(&path, &["commit", "-m", "First"]);
        self.git(&path, &["init", "--bare", "-b", "main", server.to_str().unwrap()]);
        self.git(&path, &["remote", "add", "origin", server.to_str().unwrap()]);
        self.git(&path, &["push", "-u", "origin", "main"]);
        std::fs::write(path.join("notes.txt"), "one\ntwo\n").unwrap();
        path
    }

    pub fn server(&self, name: &str) -> PathBuf {
        self.home.path().join(format!("{name}.git"))
    }

    pub fn head(&self, path: &Path) -> String {
        self.git(path, &["rev-parse", "main"])
    }

    /// The window with `path` open and read.
    pub fn open(&self, path: &Path, cx: &mut TestAppContext) -> (WindowHandle<MainWindow>, Entity<MainWindow>) {
        cx.executor().allow_parking();
        let (runtime, path) = (self.runtime.clone(), path.to_path_buf());
        let window = cx.add_window(|window, cx| {
            let mut main = MainWindow::new(Some(runtime), None, window, cx);
            main.welcome = None;
            main.show_repository(path, cx);
            main
        });
        let main = window.root(cx).unwrap();
        cx.run_until_parked();
        (window, main)
    }
}

pub(crate) fn type_summary(main: &Entity<MainWindow>, text: &str, cx: &mut TestAppContext) {
    main.update(cx, |main, cx| main.repo.changes.summary.update(cx, |f, cx| f.set_text(text, cx)));
}

pub(crate) fn summary(main: &Entity<MainWindow>, cx: &mut TestAppContext) -> String {
    main.read_with(cx, |main, cx| main.repo.changes.summary.read(cx).text().to_string())
}

#[gpui::test]
fn a_commit_is_pushed_from_its_own_repository_after_switching(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let (first, second) = (fixture.repository("first"), fixture.repository("second"));
    // The second has a commit of its own that nobody asked to push.
    fixture.git(&second, &["commit", "-am", "Not yet"]);
    let (_, main) = fixture.open(&first, cx);
    main.update(cx, |main, _| {
        for path in [&first, &second] {
            main.store.repositories.push(crate::store::RepositoryRecord { path: path.clone(), pushes_after_committing: true, ..Default::default() });
        }
    });
    type_summary(&main, "Second line", cx);
    main.update(cx, |main, cx| {
        main.commit_now(cx);
        assert!(main.repo.busy.is_some());
        main.show_repository(second.clone(), cx);
    });
    cx.run_until_parked();

    assert_eq!(fixture.git(&first, &["log", "-1", "--format=%s"]), "Second line");
    assert_eq!(fixture.head(&fixture.server("first")), fixture.head(&first));
    assert_ne!(fixture.head(&fixture.server("second")), fixture.head(&second));
    main.read_with(cx, |main, _| {
        assert!(same_path(&main.repo.path, &second));
        assert!(main.repo.busy.is_none() && !main.parked_busy());
        assert_eq!(main.repo.snapshot.as_ref().unwrap().status.current_tip, Some(fixture.head(&second)));
    });
}

#[gpui::test]
fn a_failed_commit_keeps_its_message_and_leaves_the_open_repository_alone(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let (first, second) = (fixture.repository("first"), fixture.repository("second"));
    std::fs::write(first.join(".git/hooks/pre-commit"), "#!/bin/sh\necho no >&2\nexit 1\n").unwrap();
    let before = fixture.head(&first);
    let (_, main) = fixture.open(&first, cx);
    type_summary(&main, "Refused", cx);
    main.update(cx, |main, cx| {
        main.commit_now(cx);
        main.show_repository(second.clone(), cx);
    });
    cx.run_until_parked();

    assert_eq!(fixture.head(&first), before);
    assert_eq!(summary(&main, cx), "");
    main.read_with(cx, |main, _| assert!(main.repo.notice.as_ref().is_none_or(|n| !n.is_error())));
    main.update(cx, |main, cx| main.show_repository(first.clone(), cx));
    cx.run_until_parked();
    assert_eq!(summary(&main, cx), "Refused");
    main.read_with(cx, |main, _| assert!(main.repo.notice.as_ref().is_some_and(|n| n.is_error())));
}

#[gpui::test]
fn a_typed_message_and_chosen_files_survive_switching(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let (first, second) = (fixture.repository("first"), fixture.repository("second"));
    let (_, main) = fixture.open(&first, cx);
    type_summary(&main, "Half a thought", cx);
    main.update(cx, |main, cx| {
        main.include_files(&["notes.txt".into()], false, cx);
        main.show_repository(second.clone(), cx);
    });
    cx.run_until_parked();
    assert_eq!(summary(&main, cx), "");
    main.read_with(cx, |main, cx| {
        assert_eq!(main.files_to_commit().len(), 1);
        assert_eq!(main.parked_drafts(cx).len(), 1);
    });
    main.update(cx, |main, cx| main.show_repository(first.clone(), cx));
    cx.run_until_parked();
    assert_eq!(summary(&main, cx), "Half a thought");
    main.read_with(cx, |main, _| assert!(main.files_to_commit().is_empty()));
}

#[gpui::test]
fn a_commit_waits_for_what_runs_in_a_worktree_and_blocks_other_operations(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let first = fixture.repository("first");
    let worktree = fixture.home.path().join("tree");
    fixture.git(&first, &["worktree", "add", "-b", "tides", worktree.to_str().unwrap()]);
    let before = fixture.head(&first);
    let (_, main) = fixture.open(&first, cx);
    let locks = main.read_with(cx, |main, _| main.locks.clone());
    let held = locks.try_take(&worktree).unwrap();

    type_summary(&main, "Waits", cx);
    main.update(cx, |main, cx| main.commit_now(cx));
    cx.run_until_parked();
    assert_eq!(fixture.head(&first), before);
    let ran = std::rc::Rc::new(std::cell::Cell::new(false));
    main.update(cx, |main, cx| {
        let ran = ran.clone();
        main.run("Other".into(), cx, |_, _, _| Ok(()), move |_, _| ran.set(true));
    });
    drop(held);
    cx.run_until_parked();
    assert_ne!(fixture.head(&first), before);
    assert!(!ran.get(), "nothing starts while a commit is made");
}

#[test]
fn locks_are_per_repository() {
    let fixture = Fixture::new();
    let (first, second) = (fixture.repository("first"), fixture.repository("second"));
    let locks = Locks::default();
    let held = locks.try_take(&first);
    assert!(held.is_some());
    assert!(locks.try_take(&first.join(".")).is_none());
    assert!(locks.try_take(&second).is_some());
    drop(held);
    assert!(locks.try_take(&first).is_some());
}
