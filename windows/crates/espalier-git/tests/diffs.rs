// What a diff shows, read from throwaway repositories with the bundled git:
// images, binary files, submodules, whitespace left out, large diffs, and
// the text behind the lines.

use std::fs;

use espalier_git::{get_changed_files, get_status, DiffContent, DiffSource, ExecOptions, GitRuntime};

struct Repo {
    rt: GitRuntime,
    opts: ExecOptions,
    dir: tempfile::TempDir,
}

impl Repo {
    fn new() -> Self {
        let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let mut opts = ExecOptions::default();
        let dir = tempfile::tempdir().unwrap();
        for (k, v) in [
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_AUTHOR_NAME", "Joe Bloggs"),
            ("GIT_AUTHOR_EMAIL", "joe.bloggs@somewhere.com"),
            ("GIT_COMMITTER_NAME", "Joe Bloggs"),
            ("GIT_COMMITTER_EMAIL", "joe.bloggs@somewhere.com"),
        ] {
            opts.env.insert(k.into(), Some(v.into()));
        }
        let repo = Self { rt, opts, dir };
        repo.git(&["init", "-b", "main"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        self.rt.git(args, self.dir.path(), "test", &self.opts).unwrap().stdout_text()
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        fs::write(self.dir.path().join(name), bytes).unwrap();
    }

    fn commit(&self) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-m", "Change"]);
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    fn in_commit(&self, sha: &str, path: &str) -> DiffSource {
        let set = get_changed_files(&self.rt, self.dir.path(), sha).unwrap();
        DiffSource::Commit { sha: sha.into(), file: set.files.into_iter().find(|f| f.path == path).unwrap() }
    }

    fn working(&self, path: &str) -> DiffSource {
        let status = get_status(&self.rt, self.dir.path(), true).unwrap().unwrap();
        DiffSource::Working(status.files.into_iter().find(|f| f.path == path).unwrap())
    }

    fn load(&self, source: &DiffSource, hides_whitespace: bool) -> espalier_git::FileDiff {
        source.load(&self.rt, self.dir.path(), &self.opts, hides_whitespace).unwrap()
    }
}

#[test]
fn an_image_has_both_versions() {
    let repo = Repo::new();
    repo.write("a.PNG", b"\0old");
    let first = repo.commit();
    repo.write("a.PNG", b"\0newer");
    let second = repo.commit();
    let image = |previous: Option<&[u8]>, current: Option<&[u8]>| DiffContent::Image {
        previous: previous.map(<[u8]>::to_vec),
        current: current.map(<[u8]>::to_vec),
    };
    assert_eq!(repo.load(&repo.in_commit(&first, "a.PNG"), false).content, image(None, Some(b"\0old")));
    assert_eq!(repo.load(&repo.in_commit(&second, "a.PNG"), false).content, image(Some(b"\0old"), Some(b"\0newer")));
    fs::remove_file(repo.dir.path().join("a.PNG")).unwrap();
    assert_eq!(repo.load(&repo.working("a.PNG"), false).content, image(Some(b"\0newer"), None));
}

#[test]
fn other_binary_files_are_only_binary() {
    let repo = Repo::new();
    repo.write("a.dat", b"\0old");
    repo.commit();
    repo.write("a.dat", b"\0new");
    assert_eq!(repo.load(&repo.working("a.dat"), false).content, DiffContent::Binary);
}

#[test]
fn whitespace_changes_are_left_out() {
    let repo = Repo::new();
    repo.write("a.txt", b"one\ntwo\n");
    repo.commit();
    repo.write("a.txt", b"  one\ntwo\n");
    let source = repo.working("a.txt");
    assert!(!repo.load(&source, false).lines.is_empty());
    assert!(repo.load(&source, true).lines.is_empty());
}

#[test]
fn a_long_line_makes_a_diff_large() {
    let repo = Repo::new();
    repo.write("a.txt", "x".repeat(5000).as_bytes());
    let sha = repo.commit();
    assert_eq!(repo.load(&repo.in_commit(&sha, "a.txt"), false).content, DiffContent::Text);
    repo.write("a.txt", "x".repeat(5001).as_bytes());
    assert_eq!(repo.load(&repo.working("a.txt"), false).content, DiffContent::LargeText);
}

#[test]
fn a_renamed_files_old_text_is_the_old_files() {
    let repo = Repo::new();
    repo.write("old name.txt", b"one\ntwo\nthree\nfour\n");
    let first = repo.commit();
    fs::rename(repo.dir.path().join("old name.txt"), repo.dir.path().join("new.txt")).unwrap();
    repo.write("new.txt", b"one\ntwo\nthree\nfive\n");
    let second = repo.commit();
    let texts = |source: &DiffSource, limit| source.texts(&repo.rt, repo.dir.path(), limit);
    assert_eq!(texts(&repo.in_commit(&first, "old name.txt"), 100), (None, Some("one\ntwo\nthree\nfour\n".into())));
    let renamed = repo.in_commit(&second, "new.txt");
    assert_eq!(texts(&renamed, 100), (Some("one\ntwo\nthree\nfour\n".into()), Some("one\ntwo\nthree\nfive\n".into())));
    assert_eq!(texts(&renamed, 10), (None, None));
}

#[test]
fn a_submodules_move_has_its_commits() {
    let inner = Repo::new();
    inner.write("a.txt", b"one\n");
    let old = inner.commit();
    let repo = Repo::new();
    let url = inner.dir.path().to_str().unwrap().replace('\\', "/");
    repo.git(&["-c", "protocol.file.allow=always", "submodule", "add", &url, "sub"]);
    let added = repo.commit();
    let submodule = |source: &DiffSource| match repo.load(source, false).content {
        DiffContent::Submodule(diff) => diff,
        other => panic!("{other:?}"),
    };
    let diff = submodule(&repo.in_commit(&added, "sub"));
    assert_eq!((diff.old_sha, diff.new_sha.as_deref()), (None, Some(old.as_str())));
    assert_eq!(diff.url.as_deref(), Some(url.as_str()));

    fs::write(repo.dir.path().join("sub/a.txt"), "two\n").unwrap();
    let diff = submodule(&repo.working("sub"));
    assert!(diff.modified_changes && !diff.untracked_changes);
    assert_eq!((diff.old_sha, diff.new_sha), (None, None));

    let sub = repo.dir.path().join("sub");
    repo.rt.git(&["commit", "-am", "Two"], &sub, "test", &repo.opts).unwrap();
    let new = repo.rt.git(&["rev-parse", "HEAD"], &sub, "test", &repo.opts).unwrap().stdout_text().trim().to_string();
    let diff = submodule(&repo.working("sub"));
    assert_eq!((diff.old_sha, diff.new_sha), (Some(old), Some(new)));
}
