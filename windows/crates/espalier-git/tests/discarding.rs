// Discards changes and undoes and amends commits in throwaway repositories
// with the bundled git: whole files, chosen lines, and the edge cases where
// a file could be lost.

#![allow(dead_code)]

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use espalier_git::{
    commit_files, CommitOptions, create_commit, discard_changes, discard_lines, get_status, get_working_directory_diff, undo_commit, DiffLineKind, ExecOptions, FileDiff, GitError,
    FileToCommit, GitRuntime, LineSelection, Trash, WorkingDirectoryFile,
};

fn amending(repo: &Repo) -> CommitOptions {
    CommitOptions { amend: Some(repo.git(&["rev-parse", "HEAD"]).trim().to_string()), ..Default::default() }
}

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

fn whole(file: WorkingDirectoryFile) -> FileToCommit {
    FileToCommit { file, lines: None }
}

/// Only the changed lines whose text `keep` accepts.
fn lines_where(repo: &Repo, name: &str, keep: impl Fn(DiffLineKind, &str) -> bool) -> FileToCommit {
    let file = repo.file(name);
    let diff = repo.diff(&file);
    let mut selection = LineSelection::none();
    for (index, line) in diff.lines.iter().enumerate() {
        if line.is_change() && keep(line.kind, line.display_text()) {
            selection.set(index, true);
        }
    }
    FileToCommit { file, lines: Some((diff, selection)) }
}


/// A Recycle Bin that keeps what it's given in a folder of its own, or
/// refuses one name.
struct TestTrash {
    dir: tempfile::TempDir,
    taken: RefCell<Vec<PathBuf>>,
    refuse: Option<&'static str>,
}

impl TestTrash {
    fn new() -> Self {
        Self { dir: tempfile::tempdir().unwrap(), taken: RefCell::new(Vec::new()), refuse: None }
    }
}

impl Trash for TestTrash {
    fn move_to_trash(&self, path: &Path) -> Result<(), String> {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if self.refuse == Some(name.as_str()) {
            return Err("refused".into());
        }
        let to = self.dir.path().join(format!("{}-{name}", self.taken.borrow().len()));
        fs::rename(path, &to).map_err(|e| e.to_string())?;
        self.taken.borrow_mut().push(path.to_path_buf());
        Ok(())
    }
}

fn select_where(diff: &FileDiff, keep: impl Fn(DiffLineKind, &str) -> bool) -> LineSelection {
    let mut selection = LineSelection::none();
    for (index, line) in diff.lines.iter().enumerate() {
        if line.is_change() && keep(line.kind, line.display_text()) {
            selection.set(index, true);
        }
    }
    selection
}

#[test]
fn discards_modified_new_deleted_and_renamed_files() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.write("b.txt", b"two\n");
    repo.write("c.txt", b"three\n");
    repo.commit_all("Start");
    repo.write("a.txt", b"one changed\n");
    fs::remove_file(repo.path().join("b.txt")).unwrap();
    repo.write("new.txt", b"brand new\n");
    repo.git(&["mv", "c.txt", "d.txt"]);
    let trash = TestTrash::new();
    let files = repo.files();
    assert_eq!(files.len(), 4);
    discard_changes(&repo.rt, repo.path(), &files, Some(&trash), false, &repo.opts).unwrap();
    assert!(repo.files().is_empty(), "nothing is left changed: {:?}", repo.files());
    assert_eq!(repo.read("a.txt"), b"one\n");
    assert_eq!(repo.read("b.txt"), b"two\n");
    assert_eq!(repo.read("c.txt"), b"three\n");
    assert!(!repo.path().join("new.txt").exists());
    assert!(!repo.path().join("d.txt").exists());
    // What the discard threw away is in the Recycle Bin, not gone.
    assert_eq!(trash.taken.borrow().len(), 3, "a.txt, new.txt and d.txt");
}

#[test]
fn discards_only_the_files_given() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.write("b.txt", b"two\n");
    repo.commit_all("Start");
    repo.write("a.txt", b"one changed\n");
    repo.write("b.txt", b"two changed\n");
    discard_changes(&repo.rt, repo.path(), &[repo.file("a.txt")], None, false, &repo.opts).unwrap();
    assert_eq!(repo.read("a.txt"), b"one\n");
    assert_eq!(repo.read("b.txt"), b"two changed\n");
}

#[test]
fn discards_staged_changes_too() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    repo.write("a.txt", b"staged\n");
    repo.git(&["add", "a.txt"]);
    repo.write("a.txt", b"staged and more\n");
    discard_changes(&repo.rt, repo.path(), &[repo.file("a.txt")], None, false, &repo.opts).unwrap();
    assert_eq!(repo.read("a.txt"), b"one\n");
    assert!(repo.files().is_empty());
}

#[test]
fn discards_on_an_unborn_branch() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.git(&["add", "a.txt"]);
    repo.write("b.txt", b"two\n");
    discard_changes(&repo.rt, repo.path(), &repo.files(), None, false, &repo.opts).unwrap();
    assert!(repo.files().is_empty());
    assert!(!repo.path().join("a.txt").exists());
}

#[test]
fn refuses_to_delete_what_stands_where_a_file_comes_back() {
    let repo = Repo::new();
    fs::create_dir(repo.path().join("dir")).unwrap();
    repo.write("dir/f.txt", b"tracked\n");
    repo.commit_all("Start");
    // The folder became a file holding other work.
    fs::remove_dir_all(repo.path().join("dir")).unwrap();
    repo.write("dir", b"someone's notes\n");
    let deleted = repo.file("dir/f.txt");
    let result = discard_changes(&repo.rt, repo.path(), &[deleted], None, false, &repo.opts);
    assert!(result.is_err(), "without a Recycle Bin it stops");
    assert_eq!(repo.read("dir"), b"someone's notes\n", "and the file is untouched");

    // With one, the file goes there and the folder comes back.
    let trash = TestTrash::new();
    discard_changes(&repo.rt, repo.path(), &[repo.file("dir/f.txt")], Some(&trash), false, &repo.opts).unwrap();
    assert_eq!(repo.read("dir/f.txt"), b"tracked\n");
    assert_eq!(trash.taken.borrow().len(), 1);
}

#[test]
fn a_refused_file_stops_the_discard_and_restores_the_rest() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.write("b.txt", b"two\n");
    repo.commit_all("Start");
    repo.write("a.txt", b"one changed\n");
    repo.write("b.txt", b"two changed\n");
    let trash = TestTrash { refuse: Some("b.txt"), ..TestTrash::new() };
    let files = vec![repo.file("a.txt"), repo.file("b.txt")];
    assert!(discard_changes(&repo.rt, repo.path(), &files, Some(&trash), false, &repo.opts).is_err());
    assert_eq!(repo.read("a.txt"), b"one\n", "the file done first is restored, not left missing");
    assert_eq!(repo.read("b.txt"), b"two changed\n", "the refused one keeps its changes");
}

#[test]
fn takes_file_names_literally() {
    let repo = Repo::new();
    repo.write("[ab].txt", b"one\n");
    repo.write("a.txt", b"other\n");
    repo.commit_all("Start");
    repo.write("[ab].txt", b"one changed\n");
    repo.write("a.txt", b"other changed\n");
    repo.git(&["add", "-A"]);
    discard_changes(&repo.rt, repo.path(), &[repo.file("[ab].txt")], None, false, &repo.opts).unwrap();
    assert_eq!(repo.read("[ab].txt"), b"one\n");
    assert_eq!(repo.read("a.txt"), b"other changed\n", "a.txt isn't matched by [ab].txt");
}

#[test]
fn discards_chosen_lines_and_keeps_the_rest() {
    let repo = Repo::new();
    repo.write("a.txt", b"1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n");
    repo.commit_all("Start");
    repo.write("a.txt", b"1\ntwo\n3\n4\n5\n6\n7\n8\nnine\n10\n11\n");
    let file = repo.file("a.txt");
    let diff = repo.diff(&file);
    // Throw away "two" (putting back "2") and the added "11".
    let selection = select_where(&diff, |_, text| matches!(text, "2" | "two" | "11"));
    discard_lines(&repo.rt, repo.path(), &file, &diff, &selection, &repo.opts).unwrap();
    assert_eq!(repo.read("a.txt"), b"1\n2\n3\n4\n5\n6\n7\n8\nnine\n10\n");
}

#[test]
fn discards_one_side_of_a_replaced_line() {
    let repo = Repo::new();
    repo.write("a.txt", b"keep\nold\n");
    repo.commit_all("Start");
    repo.write("a.txt", b"keep\nnew\n");
    let file = repo.file("a.txt");
    let diff = repo.diff(&file);
    // Only the deletion: "old" comes back beside "new".
    let selection = select_where(&diff, |kind, _| kind == DiffLineKind::Delete);
    discard_lines(&repo.rt, repo.path(), &file, &diff, &selection, &repo.opts).unwrap();
    assert_eq!(repo.read("a.txt"), b"keep\nold\nnew\n");
}

#[test]
fn keeps_carriage_returns_when_discarding_lines() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\r\ntwo\r\n");
    repo.commit_all("Start");
    repo.write("a.txt", b"one\r\nadded\r\ntwo\r\nalso\r\n");
    let file = repo.file("a.txt");
    let diff = repo.diff(&file);
    let selection = select_where(&diff, |_, text| text == "added");
    discard_lines(&repo.rt, repo.path(), &file, &diff, &selection, &repo.opts).unwrap();
    assert_eq!(repo.read("a.txt"), b"one\r\ntwo\r\nalso\r\n");
}

#[test]
fn refuses_lines_chosen_before_the_file_changed() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    repo.write("a.txt", b"one\ntwo\n");
    let file = repo.file("a.txt");
    let diff = repo.diff(&file);
    let selection = select_where(&diff, |_, _| true);
    repo.write("a.txt", b"one\ntwo\nthree\n");
    assert!(discard_lines(&repo.rt, repo.path(), &file, &diff, &selection, &repo.opts).is_err());
    assert_eq!(repo.read("a.txt"), b"one\ntwo\nthree\n");
}

#[test]
fn undoes_a_commit_keeping_its_changes() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    repo.write("a.txt", b"one\ntwo\n");
    repo.write("b.txt", b"new\n");
    repo.commit_all("Add two");
    let head = repo.git(&["rev-parse", "HEAD"]).trim().to_string();
    undo_commit(&repo.rt, repo.path(), &head, &repo.opts).unwrap();
    assert_eq!(repo.head_message(), "Start");
    assert_eq!(repo.read("a.txt"), b"one\ntwo\n");
    assert_eq!(repo.files().len(), 2, "both changes wait in Changes");
}

#[test]
fn undoes_the_first_commit() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.write("gone.txt", b"was here\n");
    repo.commit_all("Start");
    fs::remove_file(repo.path().join("gone.txt")).unwrap();
    let head = repo.git(&["rev-parse", "HEAD"]).trim().to_string();
    undo_commit(&repo.rt, repo.path(), &head, &repo.opts).unwrap();
    let status = get_status(&repo.rt, repo.path(), true).unwrap().unwrap();
    assert!(status.current_tip.is_none(), "the branch is unborn again");
    assert_eq!(status.current_branch.as_deref(), Some("main"));
    assert_eq!(repo.read("gone.txt"), b"was here\n", "a file deleted since comes back");
    assert_eq!(status.files.len(), 2);
    assert!(status.files.iter().all(|f| f.status.kind() == espalier_git::AppFileStatusKind::Untracked));
}

#[test]
fn refuses_to_undo_a_commit_that_isnt_heads() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    let first = repo.git(&["rev-parse", "HEAD"]).trim().to_string();
    repo.write("a.txt", b"two\n");
    repo.commit_all("Next");
    assert!(undo_commit(&repo.rt, repo.path(), &first, &repo.opts).is_err());
    assert_eq!(repo.head_message(), "Next");
}

#[test]
fn amends_with_more_files_and_a_new_message() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    repo.write("b.txt", b"two\n");
    repo.commit_all("Add b");
    repo.write("c.txt", b"three\n");
    repo.write("d.txt", b"left out\n");
    commit_files(&repo.rt, repo.path(), "Add b and c", &[FileToCommit { file: repo.file("c.txt"), lines: None }], &amending(&repo), &repo.opts).unwrap();
    assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]).trim(), "2", "the commit was replaced, not added to");
    assert_eq!(repo.head_message(), "Add b and c");
    let names = repo.git(&["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(names.lines().collect::<Vec<_>>(), ["b.txt", "c.txt"]);
    assert_eq!(repo.files().len(), 1, "d.txt waits");

    // An amend with no files rewords.
    commit_files(&repo.rt, repo.path(), "Reworded", &[], &amending(&repo), &repo.opts).unwrap();
    assert_eq!(repo.head_message(), "Reworded");
    assert_eq!(repo.git(&["show", "--name-only", "--format=", "HEAD"]).lines().count(), 2);
}

#[test]
fn a_refused_file_waits_for_an_answer_with_what_its_place_is_needed_for() {
    let repo = Repo::new();
    fs::create_dir(repo.path().join("dir")).unwrap();
    repo.write("dir/f.txt", b"tracked\n");
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    // A new file stands where the deleted file's folder was.
    fs::remove_dir_all(repo.path().join("dir")).unwrap();
    repo.write("dir", b"new notes\n");
    repo.write("a.txt", b"changed\n");
    let files = vec![repo.file("dir/f.txt"), repo.file("a.txt"), repo.file("dir")];
    let trash = TestTrash { refuse: Some("dir"), ..TestTrash::new() };
    let error = discard_changes(&repo.rt, repo.path(), &files, Some(&trash), false, &repo.opts).unwrap_err();
    let GitError::NotRecycled { files: waiting, .. } = error else { panic!("{error}") };
    assert_eq!(waiting.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["dir/f.txt", "dir"]);
    assert_eq!(repo.read("dir"), b"new notes\n", "nothing is lost before the answer");
    assert_eq!(repo.read("a.txt"), b"one\n");

    // Discarding the rest for good.
    discard_changes(&repo.rt, repo.path(), &waiting, None, false, &repo.opts).unwrap();
    assert_eq!(repo.read("dir/f.txt"), b"tracked\n");
}

#[test]
fn refused_files_are_deleted_when_that_was_chosen_for_good() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    repo.write("a.txt", b"changed\n");
    repo.write("new.txt", b"new\n");
    for refused in ["a.txt", "new.txt"] {
        let trash = TestTrash { refuse: Some(refused), ..TestTrash::new() };
        discard_changes(&repo.rt, repo.path(), &[repo.file(refused)], Some(&trash), true, &repo.opts).unwrap();
    }
    assert_eq!(repo.read("a.txt"), b"one\n");
    assert!(!repo.path().join("new.txt").exists());
}

#[cfg(windows)]
#[test]
#[ignore = "puts a file in this computer's Recycle Bin, and needs its administrative shares"]
fn the_recycle_bin_takes_a_file_and_refuses_a_network_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("espalier-recycle-test.txt");
    fs::write(&file, "test").unwrap();
    espalier_git::RecycleBin.move_to_trash(&file).unwrap();
    assert!(!file.exists());

    // A network drive has no Recycle Bin.
    fs::write(&file, "test").unwrap();
    let path = file.to_str().unwrap();
    let shared = PathBuf::from(format!(r"\\localhost\{}${}", &path[..1], &path[2..]));
    assert!(shared.exists(), "the share can't be reached");
    let error = espalier_git::RecycleBin.move_to_trash(&shared).unwrap_err();
    println!("refused: {error}");
    assert!(file.exists(), "a refused file isn't deleted");
}

#[test]
fn an_amend_replaces_only_the_commit_it_was_begun_on() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    let how = amending(&repo);
    // Committed meanwhile, in a terminal.
    repo.write("a.txt", b"two\n");
    repo.commit_all("Theirs");
    repo.write("b.txt", b"b\n");
    repo.git(&["add", "b.txt"]);
    assert!(commit_files(&repo.rt, repo.path(), "Mine", &[], &how, &repo.opts).is_err());
    assert_eq!(repo.head_message(), "Theirs");
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]).trim(), "b.txt", "what's staged stays");
}

#[test]
fn a_commit_isnt_undone_while_a_cherry_pick_waits() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\n");
    repo.commit_all("Start");
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.write("a.txt", b"side\n");
    repo.commit_all("Side");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("a.txt", b"main\n");
    repo.commit_all("Main");
    let head = repo.git(&["rev-parse", "HEAD"]).trim().to_string();
    let side = repo.git(&["rev-parse", "side"]).trim().to_string();
    assert_eq!(espalier_git::cherry_pick(&repo.rt, repo.path(), &[side], &repo.opts).unwrap(), espalier_git::OperationResult::Conflicts);
    assert!(undo_commit(&repo.rt, repo.path(), &head, &repo.opts).is_err());
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), head);
    assert!(repo.path().join(".git/CHERRY_PICK_HEAD").exists());
}

#[test]
fn discards_chosen_lines_when_git_will_convert_line_endings() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\ntwo\nthree\n");
    repo.commit_all("Start");
    repo.git(&["config", "core.autocrlf", "true"]);
    repo.write("a.txt", b"ONE\ntwo\nTHREE\n");
    let file = repo.file("a.txt");
    let diff = espalier_git::DiffSource::Working(file.clone()).load(&repo.rt, repo.path(), &repo.opts, false).unwrap();
    assert!(diff.line_endings.is_some());
    let selection = select_where(&diff, |_, text| text.eq_ignore_ascii_case("one"));
    discard_lines(&repo.rt, repo.path(), &file, &diff, &selection, &repo.opts).unwrap();
    assert_eq!(String::from_utf8(repo.read("a.txt")).unwrap().replace("\r\n", "\n"), "one\ntwo\nTHREE\n");
}
