// Commits into throwaway repositories with the bundled git: whole files,
// chosen lines, and the edge cases where a patch could go wrong.

use std::fs;
use std::path::Path;

use espalier_git::{
    commit_files, create_commit, files_diff_text, oversized_files, split_co_authors, CommitOptions, get_line_counts, get_status, get_working_directory_diff, DiffLineKind, ExecOptions, FileDiff, FileToCommit, GitRuntime, LineSelection,
    WorkingDirectoryFile,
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

#[test]
fn commits_only_the_chosen_whole_files() {
    let repo = Repo::new();
    repo.write("keep.txt", b"one\n");
    repo.write("gone.txt", b"bye\n");
    repo.write("old name.txt", b"moving\n");
    repo.commit_all("First");

    repo.write("keep.txt", b"two\n");
    repo.write("new.txt", b"new\n");
    repo.write("left out.txt", b"not yet\n");
    fs::remove_file(repo.path().join("gone.txt")).unwrap();
    repo.git(&["mv", "old name.txt", "new name.txt"]);

    let chosen = ["keep.txt", "new.txt", "gone.txt", "new name.txt"].map(|n| whole(repo.file(n)));
    let sha = repo.commit("Second\n\nWith a body", &chosen).unwrap();

    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), sha);
    assert_eq!(repo.head_message(), "Second\n\nWith a body");
    assert_eq!(repo.committed("keep.txt"), b"two\n");
    assert_eq!(repo.committed("new.txt"), b"new\n");
    assert_eq!(repo.committed("new name.txt"), b"moving\n");
    let tree = repo.git(&["ls-tree", "--name-only", "HEAD"]);
    assert!(!tree.contains("gone.txt") && !tree.contains("old name.txt") && !tree.contains("left out.txt"), "{tree}");
    // What was left out is still changed, and nothing else is.
    let left: Vec<String> = repo.files().into_iter().map(|f| f.path).collect();
    assert_eq!(left, ["left out.txt"]);
}

#[test]
fn commits_chosen_lines_and_leaves_the_rest_in_the_working_copy() {
    let repo = Repo::new();
    repo.write("f.txt", b"a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n");
    repo.commit_all("First");
    // Two hunks: c→C near the top, i removed and k added near the bottom.
    repo.write("f.txt", b"a\nb\nC\nd\ne\nf\ng\nh\nj\nk\n");

    let chosen = lines_where(&repo, "f.txt", |kind, text| (kind == DiffLineKind::Delete && text == "i") || text == "C" || text == "c");
    repo.commit("Some lines", &[chosen]).unwrap();

    assert_eq!(repo.committed("f.txt"), b"a\nb\nC\nd\ne\nf\ng\nh\nj\n");
    assert_eq!(repo.read("f.txt"), b"a\nb\nC\nd\ne\nf\ng\nh\nj\nk\n");
    // The rest is still to commit.
    let rest = repo.diff(&repo.file("f.txt"));
    let changes: Vec<&str> = rest.lines.iter().filter(|l| l.is_change()).map(|l| l.display_text()).collect();
    assert_eq!(changes, ["k"]);
}

#[test]
fn commits_chosen_lines_of_a_new_file() {
    let repo = Repo::new();
    repo.write("base.txt", b"x\n");
    repo.commit_all("First");
    repo.write("new.txt", b"one\ntwo\nthree\n");

    let chosen = lines_where(&repo, "new.txt", |_, text| text != "two");
    repo.commit("Part of a new file", &[chosen]).unwrap();

    assert_eq!(repo.committed("new.txt"), b"one\nthree\n");
    assert_eq!(repo.read("new.txt"), b"one\ntwo\nthree\n");
}

#[test]
fn makes_the_first_commit_on_an_unborn_branch() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\ntwo\n");
    repo.write("b.txt", b"b\n");

    let chosen = lines_where(&repo, "a.txt", |_, text| text == "one");
    repo.commit("Initial", &[chosen, whole(repo.file("b.txt"))]).unwrap();

    assert_eq!(repo.committed("a.txt"), b"one\n");
    assert_eq!(repo.committed("b.txt"), b"b\n");
    assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]).trim(), "1");
}

#[test]
fn keeps_carriage_returns_in_chosen_lines() {
    let repo = Repo::new();
    repo.write("crlf.txt", b"one\r\ntwo\r\nthree\r\n");
    repo.commit_all("First");
    repo.write("crlf.txt", b"ONE\r\ntwo\r\nTHREE\r\n");

    let chosen = lines_where(&repo, "crlf.txt", |_, text| text.eq_ignore_ascii_case("one"));
    repo.commit("CRLF", &[chosen]).unwrap();

    assert_eq!(repo.committed("crlf.txt"), b"ONE\r\ntwo\r\nthree\r\n");
}

#[test]
fn commits_chosen_lines_when_git_converts_line_endings() {
    let repo = Repo::new();
    repo.git(&["config", "core.autocrlf", "true"]);
    repo.write("f.txt", b"one\r\ntwo\r\nthree\r\n");
    repo.commit_all("First");
    repo.write("f.txt", b"ONE\r\ntwo\r\nTHREE\r\n");

    let chosen = lines_where(&repo, "f.txt", |_, text| text.eq_ignore_ascii_case("three"));
    repo.commit("autocrlf", &[chosen]).unwrap();

    // The repository holds LF, as autocrlf stores it.
    assert_eq!(repo.committed("f.txt"), b"one\ntwo\nTHREE\n");
    assert_eq!(repo.read("f.txt"), b"ONE\r\ntwo\r\nTHREE\r\n");
}

#[test]
fn handles_a_last_line_without_a_newline() {
    let repo = Repo::new();
    repo.write("f.txt", b"a\nb");
    repo.commit_all("First");
    repo.write("f.txt", b"a\nb\nc");

    // Only "c": "b" gains its newline in the commit.
    let chosen = lines_where(&repo, "f.txt", |kind, text| kind == DiffLineKind::Add && text == "c" || kind == DiffLineKind::Delete && text == "b" || kind == DiffLineKind::Add && text == "b");
    repo.commit("Add c", &[chosen]).unwrap();
    assert_eq!(repo.committed("f.txt"), b"a\nb\nc");

    // Leaving the deletion of "b" and its re-addition out but taking "c"
    // still commits a file that reads "a b c".
    repo.write("f.txt", b"a\nb\nc\nd");
    let chosen = lines_where(&repo, "f.txt", |kind, text| kind == DiffLineKind::Add && text == "d");
    repo.commit("Add d", &[chosen]).unwrap();
    assert_eq!(repo.committed("f.txt"), b"a\nb\nc\nd");
}

#[test]
fn takes_file_names_literally() {
    // Windows forbids `*` and `?` in names; `[ab]` is a pattern that would
    // also match "a.txt" and "b.txt".
    let names = ["[ab].txt", "a.txt", "b.txt", "[c].md", "c.md", "café é.txt"];
    let repo = Repo::new();
    for name in names {
        repo.write(name, b"one\n");
    }
    repo.commit_all("First");
    for name in names {
        repo.write(name, b"two\n");
    }

    let pattern = lines_where(&repo, "[c].md", |_, _| true);
    repo.commit("Literal names", &[pattern, whole(repo.file("[ab].txt")), whole(repo.file("café é.txt"))]).unwrap();

    assert_eq!(repo.committed("[ab].txt"), b"two\n");
    assert_eq!(repo.committed("[c].md"), b"two\n");
    assert_eq!(repo.committed("café é.txt"), b"two\n");
    // The names those would match as patterns stay out.
    for name in ["a.txt", "b.txt", "c.md"] {
        assert_eq!(repo.committed(name), b"one\n", "{name}");
    }
}

#[test]
fn commits_chosen_lines_of_a_renamed_file() {
    let repo = Repo::new();
    repo.write("old.txt", b"one\ntwo\nthree\nfour\nfive\n");
    repo.commit_all("First");
    repo.git(&["mv", "old.txt", "new.txt"]);
    repo.write("new.txt", b"one\nTWO\nthree\nfour\nFIVE\n");

    let file = repo.file("new.txt");
    assert_eq!(file.old_path.as_deref(), Some("old.txt"));
    let chosen = lines_where(&repo, "new.txt", |_, text| text.eq_ignore_ascii_case("two"));
    repo.commit("Rename with a change", &[chosen]).unwrap();

    assert_eq!(repo.committed("new.txt"), b"one\nTWO\nthree\nfour\nfive\n");
    assert!(!repo.git(&["ls-tree", "--name-only", "HEAD"]).contains("old.txt"));
}

#[test]
fn refuses_lines_chosen_before_the_file_changed() {
    let repo = Repo::new();
    repo.write("f.txt", b"one\ntwo\n");
    repo.commit_all("First");
    repo.write("f.txt", b"one\nTWO\n");
    let chosen = lines_where(&repo, "f.txt", |_, _| true);
    let before = repo.git(&["rev-parse", "HEAD"]);

    // The file changes after its lines were chosen.
    repo.write("f.txt", b"ONE\nTWO\n");
    assert!(repo.commit("Stale", &[chosen]).is_err());

    assert_eq!(repo.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "");
}

#[test]
fn clears_what_was_staged_before() {
    let repo = Repo::new();
    repo.write("a.txt", b"a\n");
    repo.write("b.txt", b"b\n");
    repo.commit_all("First");
    repo.write("a.txt", b"A\n");
    repo.write("b.txt", b"B\n");
    // Staged elsewhere, but not chosen here.
    repo.git(&["add", "b.txt"]);

    repo.commit("Only a", &[whole(repo.file("a.txt"))]).unwrap();

    assert_eq!(repo.committed("a.txt"), b"A\n");
    assert_eq!(repo.committed("b.txt"), b"b\n");
    assert_eq!(repo.read("b.txt"), b"B\n");
}

#[test]
fn counts_each_files_lines() {
    let repo = Repo::new();
    repo.write("new before first.txt", b"a\nb\n");
    let counts = get_line_counts(&repo.rt, repo.path(), &repo.files(), false, &repo.opts).unwrap();
    assert_eq!(counts.get("new before first.txt"), Some(&(2, 0)));

    repo.write("f.txt", b"a\nb\nc\n");
    repo.write("bin.dat", b"\0\x01");
    repo.write("old.txt", b"same\nsame\nsame\n");
    repo.commit_all("First");
    repo.write("f.txt", b"a\nB\nc\nd");
    repo.write("bin.dat", b"\0\x02");
    repo.write("untracked.txt", b"x\ny");
    repo.git(&["mv", "old.txt", "renamed.txt"]);
    let counts = get_line_counts(&repo.rt, repo.path(), &repo.files(), true, &repo.opts).unwrap();
    assert_eq!(counts.get("f.txt"), Some(&(2, 1)));
    assert_eq!(counts.get("untracked.txt"), Some(&(2, 0)));
    assert_eq!(counts.get("renamed.txt"), Some(&(0, 0)));
    assert_eq!(counts.get("bin.dat"), None);
}

#[test]
fn the_text_of_a_commit_to_be_leaves_the_index_alone() {
    let repo = Repo::new();
    let text = |files: &[FileToCommit], amending: Option<&str>| files_diff_text(&repo.rt, repo.path(), files, amending, &repo.opts).unwrap();
    // Before the first commit, with no index at all.
    repo.write("a.txt", b"one\ntwo\n");
    let first = text(&[lines_where(&repo, "a.txt", |_, l| l == "one")], None);
    assert!(first.contains("+one") && !first.contains("+two"), "{first}");
    repo.commit_all("First");
    let root = repo.git(&["rev-parse", "HEAD"]).trim().to_string();
    assert!(text(&[], Some(&root)).contains("+two"), "amending the first commit compares with nothing");

    repo.write("a.txt", b"one\nthree\n");
    repo.write("b [1].txt", b"bee\n");
    repo.write("Cargo.lock", b"locked\n");
    repo.write("staged.txt", b"by hand\n");
    repo.git(&["add", "staged.txt"]);
    let index = || fs::read(repo.path().join(".git/index")).unwrap();
    let before = index();
    let diff = text(&["a.txt", "b [1].txt", "Cargo.lock"].map(|n| whole(repo.file(n))), None);
    assert!(diff.contains("+three") && diff.contains("+bee"), "{diff}");
    assert!(!diff.contains("locked") && !diff.contains("by hand"), "{diff}");
    // Alone, a lock file is what there is to say.
    assert!(text(&[whole(repo.file("Cargo.lock"))], None).contains("+locked"));
    assert_eq!(text(&[], None), "");
    assert_eq!(index(), before);

    // Amending adds the commit's own changes.
    repo.commit("Second", &[whole(repo.file("b [1].txt"))]).unwrap();
    let head = repo.git(&["rev-parse", "HEAD"]).trim().to_string();
    let amended = text(&[whole(repo.file("a.txt"))], Some(&head));
    assert!(amended.contains("+bee") && amended.contains("+three") && !amended.contains("+one"), "{amended}");
}

/// Puts a hook in the repository that fails.
fn refuse(repo: &Repo, hook: &str) {
    let hooks = repo.path().join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    fs::write(hooks.join(hook), "#!/bin/sh\necho refused >&2\nexit 1\n").unwrap();
}

#[test]
fn bypassing_hooks_leaves_out_the_ones_that_check() {
    let repo = Repo::new();
    fs::write(repo.path().join("a.txt"), "a\n").unwrap();
    refuse(&repo, "pre-commit");
    refuse(&repo, "commit-msg");
    let files = [FileToCommit { file: repo.file("a.txt"), lines: None }];
    let commit = |how: &CommitOptions| commit_files(&repo.rt, repo.path(), "Add a", &files, how, &repo.opts);
    let error = commit(&CommitOptions::default()).unwrap_err().to_string();
    assert!(error.contains("refused"), "{error}");
    commit(&CommitOptions { skip_hooks: true, ..Default::default() }).unwrap();
    assert_eq!(repo.git(&["show", "--name-only", "--format=%s"]).split_whitespace().collect::<Vec<_>>(), ["Add", "a", "a.txt"]);
}

#[test]
fn a_file_with_conflicts_is_committed_as_it_is() {
    let repo = Repo::new();
    for (name, text) in [("a.txt", "one\n"), ("b.txt", "one\n")] {
        repo.write(name, text.as_bytes());
    }
    repo.commit_all("start");
    repo.write("a.txt", b"stashed\n");
    repo.git(&["stash"]);
    repo.write("a.txt", b"committed\n");
    repo.commit_all("mine");
    assert!(repo.rt.git(&["stash", "pop"], repo.path(), "test", &repo.opts).is_err());
    let file = get_status(&repo.rt, repo.path(), true).unwrap().unwrap().files.into_iter().find(|f| f.path == "a.txt").unwrap();
    commit_files(&repo.rt, repo.path(), "as it is", &[whole(file)], &CommitOptions::default(), &repo.opts).unwrap();
    assert!(repo.git(&["show", "HEAD:a.txt"]).contains("<<<<<<<"));
    assert_eq!(repo.git(&["ls-files", "--unmerged"]), "");
}

#[test]
fn an_empty_commit_is_made_only_when_allowed() {
    let repo = Repo::new();
    let commit = |how: &CommitOptions| commit_files(&repo.rt, repo.path(), "Start", &[], how, &repo.opts);
    assert!(commit(&CommitOptions::default()).is_err());
    let allowed = CommitOptions { allow_empty: true, ..Default::default() };
    // The first commit, then one after it.
    commit(&allowed).unwrap();
    commit(&allowed).unwrap();
    assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]).trim(), "2");
    // What's staged and wasn't chosen stays out of it.
    fs::write(repo.path().join("a.txt"), "a\n").unwrap();
    repo.git(&["add", "a.txt"]);
    commit(&allowed).unwrap();
    assert_eq!(repo.git(&["show", "--name-only", "--format="]).trim(), "");
    assert!(repo.path().join("a.txt").exists());
}

#[test]
fn trailers_join_the_ones_a_message_has_and_come_out_again() {
    let repo = Repo::new();
    let how = CommitOptions {
        sign_off: true,
        allow_empty: true,
        trailers: vec![("Co-Authored-By".into(), "Mona = Lisa <mona@example.com>".into()), ("Co-Authored-By".into(), "Zoë <zoe@example.com>".into())],
        ..Default::default()
    };
    commit_files(&repo.rt, repo.path(), "Subject\n\nBody: with a colon.\n---\nMore.\n\nFixes: #12", &[], &how, &repo.opts).unwrap();
    let message = repo.git(&["log", "-1", "--format=%B"]);
    assert_eq!(
        message.trim_end(),
        "Subject\n\nBody: with a colon.\n---\nMore.\n\nFixes: #12\nCo-Authored-By: Mona = Lisa <mona@example.com>\nCo-Authored-By: Zoë <zoe@example.com>\nSigned-off-by: Joe Bloggs <joe.bloggs@somewhere.com>"
    );
    let (rest, authors) = split_co_authors(&message);
    assert_eq!(rest, "Subject\n\nBody: with a colon.\n---\nMore.\n\nFixes: #12\nSigned-off-by: Joe Bloggs <joe.bloggs@somewhere.com>");
    assert_eq!(authors, [("Mona = Lisa".into(), "mona@example.com".into()), ("Zoë".to_string(), "zoe@example.com".to_string())]);
}

#[test]
fn co_authors_are_read_only_from_the_trailers() {
    // In the subject, in the body, and malformed, they stay.
    for message in ["Co-authored-by: A <a@x.com>", "S\n\nCo-authored-by: A <a@x.com>\n\nBody", "S\n\nCo-authored-by: nobody"] {
        assert_eq!(split_co_authors(message), (message.to_string(), vec![]));
    }
    assert_eq!(split_co_authors("S\r\n\r\nco-authored-by: A <a@x.com>\r\n"), ("S".into(), vec![("A".into(), "a@x.com".into())]));
}

#[test]
fn large_files_are_named_unless_lfs_has_them() {
    let repo = Repo::new();
    for name in ["big [1].bin", "big.psd", "small.txt"] {
        fs::write(repo.path().join(name), vec![0; if name.starts_with("big") { 11 } else { 10 }]).unwrap();
    }
    fs::write(repo.path().join(".gitattributes"), "*.psd filter=lfs\n").unwrap();
    let paths: Vec<String> = ["big [1].bin", "big.psd", "small.txt", "deleted.txt"].map(String::from).to_vec();
    assert_eq!(oversized_files(&repo.rt, repo.path(), &paths, 10, &repo.opts), ["big [1].bin"]);
}

/// The lines `keep` accepts of the diff as the window shows it, notes and
/// all.
fn shown_lines_where(repo: &Repo, name: &str, keep: impl Fn(&str) -> bool) -> FileToCommit {
    let file = repo.file(name);
    let diff = espalier_git::DiffSource::Working(file.clone()).load(&repo.rt, repo.path(), &repo.opts, false).unwrap();
    let mut selection = LineSelection::none();
    for (index, line) in diff.lines.iter().enumerate() {
        if line.is_change() && keep(line.display_text()) {
            selection.set(index, true);
        }
    }
    FileToCommit { file, lines: Some((diff, selection)) }
}

#[test]
fn commits_chosen_lines_of_a_diff_with_notes_on_it() {
    // Git will convert the line endings, and says so.
    for is_new in [false, true] {
        let repo = Repo::new();
        repo.write("start.txt", b"x\n");
        if !is_new {
            repo.write("f.txt", b"one\ntwo\nthree\n");
        }
        repo.commit_all("First");
        repo.git(&["config", "core.autocrlf", "true"]);
        repo.write("f.txt", b"ONE\ntwo\nTHREE\n");
        let chosen = shown_lines_where(&repo, "f.txt", |text| text.eq_ignore_ascii_case("three"));
        assert!(chosen.lines.as_ref().unwrap().0.line_endings.is_some());
        repo.commit("Three", &[chosen]).unwrap();
        assert_eq!(repo.committed("f.txt"), if is_new { &b"THREE\n"[..] } else { b"one\ntwo\nTHREE\n" });
        assert_eq!(repo.read("f.txt"), b"ONE\ntwo\nTHREE\n");
    }

    // Too large to show without asking.
    let repo = Repo::new();
    let text = |first: &str| format!("{first}\nkeep\n{}\n", first.repeat(6_000));
    repo.write("f.txt", text("a").as_bytes());
    repo.commit_all("First");
    repo.write("f.txt", text("b").as_bytes());
    let chosen = shown_lines_where(&repo, "f.txt", |text| text == "a" || text == "b");
    assert_eq!(chosen.lines.as_ref().unwrap().0.content, espalier_git::DiffContent::LargeText);
    repo.commit("Large", &[chosen]).unwrap();
    assert_eq!(repo.git(&["diff", "--numstat", "HEAD~", "HEAD"]).trim(), "1\t1\tf.txt");
}
