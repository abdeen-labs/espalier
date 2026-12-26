// Assisted commits in throwaway repositories: the plans are written here,
// as a model would answer, and hooks and the progress reports stand in for
// what else can happen to a repository meanwhile.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use espalier_git::{
    get_status, get_working_directory_diff, AssistedError, AssistedProgress, AssistedRun, AssistedSnapshot, AssistedTransaction, CommitOptions, ExecOptions,
    FileToCommit, GitRuntime, LineSelection, PlannedCommit,
};

struct Repo {
    rt: GitRuntime,
    opts: ExecOptions,
    _home: tempfile::TempDir,
    dir: tempfile::TempDir,
}

const LINES: &str = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\n15\n16\n17\n18\n19\n20\n";

impl Repo {
    fn empty() -> Self {
        let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let home = tempfile::tempdir().unwrap();
        let mut opts = ExecOptions::default();
        let config = home.path().join(".gitconfig");
        for (k, v) in [("HOME", home.path()), ("GIT_CONFIG_GLOBAL", config.as_path())] {
            opts.env.insert(k.into(), Some(v.to_str().unwrap().into()));
        }
        let repo = Self { rt, opts, _home: home, dir: tempfile::tempdir().unwrap() };
        repo.git(&["init", "-b", "main"]);
        for (key, value) in [("core.autocrlf", "false"), ("user.name", "Joe Bloggs"), ("user.email", "joe@somewhere.com")] {
            repo.git(&["config", key, value]);
        }
        repo
    }

    /// With `a.txt`, `b.txt`, and `gone.txt` committed.
    fn new() -> Self {
        let repo = Self::empty();
        for name in ["a.txt", "b.txt", "gone.txt"] {
            repo.write(name, LINES);
        }
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-m", "First"]);
        repo
    }

    /// And with two hunks in `a.txt` changed and `new.txt` added.
    fn changed() -> Self {
        let repo = Self::new();
        repo.write("a.txt", &LINES.replace("2\n3\n", "two\n3\n").replace("19\n", "nineteen\n"));
        repo.write("new.txt", "new\n");
        repo
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }
    fn git(&self, args: &[&str]) -> String {
        self.rt.git(args, self.path(), "test", &self.opts).unwrap().stdout_text().trim_end().to_string()
    }
    fn write(&self, name: &str, text: impl AsRef<[u8]>) {
        fs::write(self.path().join(name), text).unwrap();
    }
    fn hook(&self, name: &str, script: &str) {
        fs::create_dir_all(self.path().join(".git/hooks")).unwrap();
        self.write(&format!(".git/hooks/{name}"), format!("#!/bin/sh\n{script}\n"));
    }
    /// Every change, whole.
    fn all(&self) -> Vec<FileToCommit> {
        get_status(&self.rt, self.path(), true).unwrap().unwrap().files.into_iter().map(|file| FileToCommit { file, lines: None }).collect()
    }
    fn only(&self, names: &[&str]) -> Vec<FileToCommit> {
        self.all().into_iter().filter(|f| names.contains(&f.file.path.as_str())).collect()
    }
    /// The changed lines of one file whose text `keep` has.
    fn lines(&self, name: &str, keep: &[&str]) -> FileToCommit {
        let file = self.only(&[name]).remove(0).file;
        let diff = get_working_directory_diff(&self.rt, self.path(), &file, &self.opts).unwrap();
        let mut selection = LineSelection::none();
        for (n, line) in diff.lines.iter().enumerate().filter(|(_, l)| l.is_change()) {
            selection.set(n, keep.contains(&line.text.as_str()));
        }
        FileToCommit { file, lines: Some((diff, selection)) }
    }
    fn capture(&self, files: &[FileToCommit]) -> Result<AssistedSnapshot, AssistedError> {
        AssistedSnapshot::capture(&self.rt, self.path(), files, &CommitOptions::default(), &self.opts, QUIET)
    }
    fn log(&self) -> String {
        self.git(&["log", "--reverse", "--format=%s"]).replace('\n', ", ")
    }
    fn status(&self) -> String {
        self.git(&["status", "--porcelain"])
    }
    /// What undoing a run must put back.
    fn state(&self) -> (String, String, Vec<u8>) {
        (self.git(&["for-each-ref"]), self.status(), fs::read(self.path().join(".git/index")).unwrap_or_default())
    }
}

static GOING: AtomicBool = AtomicBool::new(false);
const QUIET: AssistedRun = AssistedRun { cancelled: &GOING, progress: &|_| {} };

/// A commit of the units `pick` takes, by path and diff.
fn commit(snapshot: &AssistedSnapshot, title: &str, pick: impl Fn(&str, &str) -> bool) -> PlannedCommit {
    let units = snapshot.units.iter().filter(|u| pick(&u.path, u.diff.as_deref().unwrap_or_default())).map(|u| u.id.clone()).collect();
    PlannedCommit { title: title.into(), description: None, units }
}

/// A commit for each unit, titled 1, 2, and so on.
fn one_each(snapshot: &AssistedSnapshot) -> Vec<PlannedCommit> {
    let units = snapshot.units.iter().enumerate();
    units.map(|(n, u)| PlannedCommit { title: (n + 1).to_string(), description: None, units: vec![u.id.clone()] }).collect()
}

fn execute(snapshot: AssistedSnapshot, plan: Vec<PlannedCommit>, run: AssistedRun) -> Result<AssistedTransaction, AssistedError> {
    let plan = snapshot.validate(plan, run)?;
    snapshot.execute(plan, run)
}

fn message(error: AssistedError) -> String {
    match error {
        AssistedError::Failed(message) => message,
        other => panic!("{other:?}"),
    }
}

#[test]
fn each_hunk_goes_in_its_commit_in_any_order() {
    let repo = Repo::changed();
    // Staged, but not selected: an ordinary commit unstages it too.
    repo.write("b.txt", "other\n");
    repo.git(&["add", "b.txt"]);
    let snapshot = repo.capture(&repo.only(&["a.txt", "new.txt"])).unwrap();
    assert_eq!(snapshot.units.len(), 3);
    let plan = vec![
        commit(&snapshot, "Last hunk", |_, d| d.contains("nineteen")),
        PlannedCommit { description: Some("Why.\n".into()), ..commit(&snapshot, "File", |p, _| p == "new.txt") },
        commit(&snapshot, "First hunk", |_, d| d.contains("two")),
    ];
    let commits = execute(snapshot, plan, QUIET).unwrap().accept(QUIET).unwrap();
    assert_eq!(repo.log(), "First, Last hunk, File, First hunk");
    assert_eq!(commits.last(), Some(&repo.git(&["rev-parse", "HEAD"])));
    assert_eq!(repo.git(&["show", "HEAD~2:a.txt"]), LINES.replace("19\n", "nineteen\n").trim_end());
    assert_eq!(repo.git(&["log", "-1", "--format=%B", "HEAD~1"]), "File\n\nWhy.");
    assert_eq!(repo.status(), " M b.txt");
    assert_eq!(repo.git(&["diff", "--cached"]), "");
    assert_eq!(repo.git(&["reflog", "-1", "--format=%gs"]), "commit: First hunk");
    repo.git(&["fsck", "--strict"]);
}

#[test]
fn unselected_lines_stay_in_the_working_copy() {
    let repo = Repo::changed();
    let snapshot = repo.capture(&[repo.lines("a.txt", &["19", "nineteen", "two"])]).unwrap();
    let plan = snapshot.single_commit("Some".into(), None);
    execute(snapshot, plan, QUIET).unwrap().accept(QUIET).unwrap();
    assert_eq!(repo.git(&["show", "HEAD:a.txt"]), LINES.replace("2\n3\n", "2\ntwo\n3\n").replace("19\n", "nineteen\n").trim_end());
    assert_eq!(repo.git(&["diff", "-U0", "--", "a.txt"]).lines().filter(|l| *l == "-2").count(), 1);
}

#[test]
fn a_new_files_lines_can_be_chosen_with_converted_line_endings() {
    let repo = Repo::new();
    repo.git(&["config", "core.autocrlf", "true"]);
    repo.write("crlf.txt", "one\r\ntwo\r\n");
    let file = repo.lines("crlf.txt", &["one", "one\r"]);
    let snapshot = repo.capture(&[file]).unwrap();
    let plan = snapshot.single_commit("One".into(), None);
    execute(snapshot, plan, QUIET).unwrap();
    assert_eq!(repo.rt.git(&["cat-file", "blob", "HEAD:crlf.txt"], repo.path(), "test", &repo.opts).unwrap().stdout, b"one\n");
}

#[test]
fn renames_binary_files_and_large_diffs_stay_whole() {
    let repo = Repo::new();
    repo.git(&["mv", "gone.txt", "kept.txt"]);
    repo.write("kept.txt", LINES.replace("20\n", "twenty\n"));
    repo.write("image.bin", b"\0\x01\x02");
    repo.write("long.txt", "x".repeat(3000) + "\n");
    repo.write("[a].txt", "pattern\n");
    let snapshot = repo.capture(&repo.all()).unwrap();
    let about: Vec<_> = snapshot.units.iter().map(|u| (u.path.as_str(), u.is_atomic, u.change, u.diff.is_some())).collect();
    for expected in [("kept.txt", true, "renamed", true), ("image.bin", true, "added", false), ("long.txt", true, "added", false), ("[a].txt", false, "added", true)] {
        assert!(about.contains(&expected), "{expected:?} in {about:?}");
    }
    let plan = one_each(&snapshot);
    execute(snapshot, plan, QUIET).unwrap();
    assert_eq!(repo.status(), "");
    assert_eq!(repo.git(&["ls-files"]), "[a].txt\na.txt\nb.txt\nimage.bin\nkept.txt\nlong.txt");
}

#[test]
fn a_file_in_a_deleted_files_place_comes_after_the_deletion() {
    let repo = Repo::new();
    fs::remove_file(repo.path().join("gone.txt")).unwrap();
    fs::create_dir(repo.path().join("gone.txt")).unwrap();
    repo.write("gone.txt/child.txt", "child\n");
    let snapshot = repo.capture(&repo.all()).unwrap();
    let deletes = |s: &AssistedSnapshot| commit(s, "Delete", |p, _| p == "gone.txt");
    let adds = |s: &AssistedSnapshot| commit(s, "Add", |p, _| p != "gone.txt");
    assert!(matches!(snapshot.validate(vec![adds(&snapshot), deletes(&snapshot)], QUIET), Err(AssistedError::UnsafePlan(_))));
    let plan = vec![deletes(&snapshot), adds(&snapshot)];
    execute(snapshot, plan, QUIET).unwrap();
    assert_eq!((repo.log(), repo.status()), ("First, Delete, Add".into(), String::new()));
}

#[test]
fn a_plan_owns_every_change_once() {
    let repo = Repo::changed();
    let snapshot = repo.capture(&repo.all()).unwrap();
    let good = one_each(&snapshot);
    let changed = |edit: &dyn Fn(&mut Vec<PlannedCommit>)| {
        let mut plan = good.clone();
        edit(&mut plan);
        plan
    };
    for bad in [
        changed(&|p| p.clear()),
        changed(&|p| drop(p.pop())),
        changed(&|p| p[0].units = [p[0].units.clone(), p[1].units.clone()].concat()),
        changed(&|p| p[0].units = vec!["unknown".into()]),
        changed(&|p| p[0].units.clear()),
        changed(&|p| p[0].title = "Two\nlines".into()),
        changed(&|p| p[0].title = " ".into()),
        changed(&|p| p[0].description = Some("\0".into())),
    ] {
        assert!(matches!(snapshot.validate(bad.clone(), QUIET), Err(AssistedError::Failed(_))), "{bad:?}");
    }
    assert!(snapshot.validate(good, QUIET).is_ok());
}

#[test]
fn what_cant_be_frozen_is_refused() {
    let repo = Repo::changed();
    let refused = |files: &[FileToCommit]| message(repo.capture(files).err().expect("refused"));
    assert_eq!(refused(&[]), "Select the changes to commit.");

    // Its lines changed since they were chosen.
    let stale = repo.lines("a.txt", &["two"]);
    repo.write("a.txt", LINES.replace("2\n3\n", "deux\n3\n"));
    assert!(refused(&[stale]).contains("don't match"));

    // Joining the last line, which has no newline, to another.
    repo.write("c.txt", "one\ntwo");
    repo.git(&["add", "c.txt"]);
    repo.git(&["commit", "-m", "No newline"]);
    repo.write("c.txt", "one\ntwo\nthree\n");
    assert!(refused(&[repo.lines("c.txt", &["three"])]).contains("last line"));

    repo.write(".git/MERGE_HEAD", repo.git(&["rev-parse", "HEAD"]) + "\n");
    assert!(refused(&repo.only(&["new.txt"])).contains("in the middle of"));
}

#[test]
fn something_that_changes_meanwhile_stops_the_run() {
    type Change = fn(&Repo);
    let changes: [(Change, &str); 3] = [
        (|r| r.write("a.txt", "other\n"), "“a.txt” changed"),
        (|r| drop(r.git(&["commit", "--allow-empty", "-m", "Elsewhere"])), "The branch or the repository changed"),
        (|r| drop(r.git(&["add", "new.txt"])), "index changed"),
    ];
    for (change, expected) in changes {
        let repo = Repo::changed();
        let snapshot = repo.capture(&repo.all()).unwrap();
        let plan = snapshot.validate(one_each(&snapshot), QUIET).unwrap();
        change(&repo);
        let before = repo.state();
        assert!(message(snapshot.execute(plan, QUIET).unwrap_err()).contains(expected));
        assert_eq!(repo.state(), before);
        assert!(!repo.path().join(".git/index.lock").exists());
    }
}

#[test]
fn a_refreshed_index_doesnt_stop_it() {
    for (from, to) in [("2", "4"), ("4", "2")] {
        let repo = Repo::changed();
        repo.git(&["update-index", "--index-version", from]);
        let snapshot = repo.capture(&repo.all()).unwrap();
        repo.git(&["update-index", "--index-version", to]);
        let plan = one_each(&snapshot);
        let run = execute(snapshot, plan, QUIET).unwrap();
        // The commits' index is refreshed too, then undone.
        repo.git(&["update-index", "--index-version", from]);
        run.roll_back(QUIET).unwrap();
        assert_eq!((repo.log(), repo.git(&["diff", "--cached"])), ("First".into(), String::new()));
    }
}

#[test]
fn cancelling_leaves_everything_as_it_was() {
    for stop_at in 0..3 {
        let repo = Repo::changed();
        repo.write("b.txt", "staged\n");
        repo.git(&["add", "b.txt"]);
        let before = repo.state();
        let snapshot = repo.capture(&repo.all()).unwrap();
        let cancelled = AtomicBool::new(false);
        let progress = |p| {
            if matches!(p, AssistedProgress::Committing { index, .. } if index == stop_at) {
                cancelled.store(true, Ordering::Relaxed);
            }
        };
        let plan = one_each(&snapshot);
        let result = execute(snapshot, plan, AssistedRun { cancelled: &cancelled, progress: &progress });
        assert!(matches!(result, Err(AssistedError::Cancelled)));
        assert_eq!(repo.state(), before, "stopped at {stop_at}");
    }
}

#[test]
fn a_hook_that_fails_later_undoes_the_commits_before() {
    let repo = Repo::changed();
    repo.hook("commit-msg", "if grep -q '^2' \"$1\"; then echo 'No twos' >&2; exit 1; fi");
    let before = repo.state();
    let snapshot = repo.capture(&repo.all()).unwrap();
    let plan = one_each(&snapshot);
    assert!(message(execute(snapshot, plan, QUIET).unwrap_err()).contains("No twos"));
    assert_eq!(repo.state(), before);
    // Without hooks it goes through.
    let how = CommitOptions { skip_hooks: true, ..CommitOptions::default() };
    let snapshot = AssistedSnapshot::capture(&repo.rt, repo.path(), &repo.all(), &how, &repo.opts, QUIET).unwrap();
    let plan = one_each(&snapshot);
    execute(snapshot, plan, QUIET).unwrap();
    assert_eq!(repo.log(), "First, 1, 2, 3");
}

#[test]
fn a_hook_may_edit_the_message_but_not_the_changes() {
    let repo = Repo::changed();
    repo.hook("commit-msg", "echo 'Ticket: 7' >> \"$1\"");
    let snapshot = repo.capture(&repo.only(&["new.txt"])).unwrap();
    let plan = one_each(&snapshot);
    execute(snapshot, plan, QUIET).unwrap();
    assert!(repo.git(&["log", "-1", "--format=%B"]).contains("Ticket: 7"));

    let before = repo.git(&["for-each-ref"]);
    for (script, expected) in [("echo x > extra.txt; git add extra.txt", "other than the one planned"), ("echo x >> a.txt", "“a.txt” changed")] {
        repo.hook("pre-commit", script);
        let snapshot = repo.capture(&repo.only(&["a.txt"])).unwrap();
        let plan = one_each(&snapshot);
        let said = message(execute(snapshot, plan, QUIET).unwrap_err());
        assert!(said.contains(expected), "{said}");
        assert_eq!(repo.git(&["for-each-ref"]), before);
    }
}

#[test]
fn a_branch_moved_during_the_run_is_left_and_undoing_can_be_retried() {
    let repo = Repo::changed();
    let before = repo.state();
    let snapshot = repo.capture(&repo.all()).unwrap();
    let progress = |p| {
        if matches!(p, AssistedProgress::Committing { index: 1, .. }) {
            let other = repo.git(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "Elsewhere"]);
            repo.git(&["update-ref", "refs/heads/main", &other]);
        }
    };
    let plan = one_each(&snapshot);
    let result = execute(snapshot, plan, AssistedRun { cancelled: &GOING, progress: &progress });
    let Err(AssistedError::RecoveryNeeded(_, retry)) = result else { panic!("{result:?}") };
    assert_eq!(repo.log(), "First, 1, Elsewhere");
    let Err(AssistedError::RecoveryNeeded(_, retry)) = retry.roll_back(QUIET) else { panic!("still moved") };
    repo.git(&["update-ref", "refs/heads/main", "HEAD~1"]);
    retry.roll_back(QUIET).unwrap();
    assert_eq!(repo.state(), before);
}

#[test]
fn commits_that_arent_accepted_are_undone() {
    let repo = Repo::changed();
    let snapshot = repo.capture(&repo.all()).unwrap();
    let plan = one_each(&snapshot);
    let run = execute(snapshot, plan, QUIET).unwrap();
    repo.write("a.txt", "edited\n");
    assert!(message(run.accept(QUIET).unwrap_err()).contains("“a.txt” changed"));
    assert_eq!((repo.log(), repo.git(&["diff", "--cached"])), ("First".into(), String::new()));

    // An index with something else staged since isn't the run's.
    let snapshot = repo.capture(&repo.only(&["a.txt"])).unwrap();
    let plan = one_each(&snapshot);
    let run = execute(snapshot, plan, QUIET).unwrap();
    repo.git(&["add", "new.txt"]);
    assert!(matches!(run.roll_back(QUIET), Err(AssistedError::RecoveryNeeded(..))));
    assert_eq!(repo.git(&["diff", "--cached", "--name-only", "--", "new.txt"]), "new.txt");
}

#[test]
fn commits_on_an_unborn_branch_a_detached_head_and_in_a_worktree() {
    let repo = Repo::empty();
    repo.write("a.txt", "a\n");
    repo.write("b.txt", "b\n");
    let snapshot = repo.capture(&repo.all()).unwrap();
    let plan = one_each(&snapshot);
    let run = execute(snapshot, plan, QUIET).unwrap();
    assert_eq!(repo.log(), "1, 2");
    run.roll_back(QUIET).unwrap();
    assert_eq!((repo.git(&["for-each-ref"]), repo.status()), (String::new(), "?? a.txt\n?? b.txt".into()));

    let mut repo = Repo::changed();
    repo.git(&["checkout", "--detach"]);
    let snapshot = repo.capture(&repo.all()).unwrap();
    let plan = one_each(&snapshot);
    execute(snapshot, plan, QUIET).unwrap().accept(QUIET).unwrap();
    assert_eq!((repo.log(), repo.git(&["log", "-1", "--format=%s", "main"])), ("First, 1, 2, 3".into(), "First".into()));

    let side = tempfile::tempdir().unwrap();
    repo.git(&["worktree", "add", "-b", "side", side.path().join("w").to_str().unwrap(), "main"]);
    let main = std::mem::replace(&mut repo.dir, side);
    let work = repo.path().join("w");
    fs::write(work.join("w.txt"), "w\n").unwrap();
    let files = get_status(&repo.rt, &work, true).unwrap().unwrap().files.into_iter().map(|file| FileToCommit { file, lines: None }).collect::<Vec<_>>();
    let snapshot = AssistedSnapshot::capture(&repo.rt, &work, &files, &CommitOptions::default(), &repo.opts, QUIET).unwrap();
    let plan = one_each(&snapshot);
    execute(snapshot, plan, QUIET).unwrap().accept(QUIET).unwrap();
    repo.dir = main;
    assert_eq!(repo.git(&["log", "--reverse", "--format=%s", "side"]), "First\n1");
}

#[test]
fn options_apply_to_every_commit_and_an_empty_one_needs_no_changes() {
    let repo = Repo::changed();
    let how = CommitOptions { sign_off: true, trailers: vec![("Co-Authored-By".into(), "Ada <ada@example.com>".into())], ..CommitOptions::default() };
    let snapshot = AssistedSnapshot::capture(&repo.rt, repo.path(), &repo.all(), &how, &repo.opts, QUIET).unwrap();
    let plan = one_each(&snapshot);
    execute(snapshot, plan, QUIET).unwrap();
    for commit in ["HEAD", "HEAD~1", "HEAD~2"] {
        let message = repo.git(&["log", "-1", "--format=%B", commit]);
        assert!(message.contains("Co-Authored-By: Ada <ada@example.com>\nSigned-off-by: Joe Bloggs <joe@somewhere.com>"), "{message}");
    }
    let how = CommitOptions { allow_empty: true, ..CommitOptions::default() };
    let snapshot = AssistedSnapshot::capture(&repo.rt, repo.path(), &[], &how, &repo.opts, QUIET).unwrap();
    let plan = snapshot.single_commit("Empty commit".into(), None);
    execute(snapshot, plan, QUIET).unwrap();
    assert_eq!(repo.git(&["diff", "HEAD~1", "HEAD"]), "");
}
