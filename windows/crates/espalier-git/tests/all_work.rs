// All Work's files and diffs, in throwaway repositories with the bundled git.

use std::fs;
use std::path::Path;

use espalier_git::{all_work, get_status, AllWork, AppFileStatusKind, DiffLineKind, DiffSource, ExecOptions, GitRuntime};

struct Repo {
    rt: GitRuntime,
    opts: ExecOptions,
    dir: tempfile::TempDir,
    _home: tempfile::TempDir,
}

impl Repo {
    /// `main` with `a.txt` and `gone.txt`, and `work` checked out from it.
    fn new() -> Self {
        let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let home = tempfile::tempdir().unwrap();
        let mut opts = ExecOptions::default();
        for (k, v) in [
            ("GIT_CONFIG_GLOBAL", home.path().join(".gitconfig").to_str().unwrap()),
            ("GIT_AUTHOR_NAME", "Joe Bloggs"),
            ("GIT_AUTHOR_EMAIL", "joe.bloggs@somewhere.com"),
            ("GIT_COMMITTER_NAME", "Joe Bloggs"),
            ("GIT_COMMITTER_EMAIL", "joe.bloggs@somewhere.com"),
        ] {
            opts.env.insert(k.into(), Some(v.into()));
        }
        let repo = Self { rt, opts, dir: tempfile::tempdir().unwrap(), _home: home };
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo.write("a.txt", "one\ntwo\nthree\n");
        repo.write("gone.txt", "bye\n");
        repo.commit("First");
        repo.git(&["checkout", "-q", "-b", "work"]);
        repo
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn git(&self, args: &[&str]) -> String {
        self.rt.git(args, self.path(), "test", &self.opts).unwrap().stdout_text()
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.path().join(name), text).unwrap();
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    fn all_work(&self, base: &str) -> Option<AllWork> {
        let status = get_status(&self.rt, self.path(), true).unwrap().unwrap();
        all_work(&self.rt, self.path(), (base, base), Some(&status.files), &self.opts).unwrap()
    }

    fn added(&self, work: &AllWork, name: &str) -> Vec<String> {
        let file = work.files.as_ref().unwrap().iter().find(|f| f.file.path == name).unwrap().file.clone();
        let source = DiffSource::Since { base: work.comparison.merge_base.clone(), file };
        let diff = source.load(&self.rt, self.path(), &self.opts, false).unwrap();
        diff.lines.iter().filter(|l| l.kind == DiffLineKind::Add).map(|l| l.text.clone()).collect()
    }
}

#[test]
fn lists_commits_and_uncommitted_changes_as_one() {
    let repo = Repo::new();
    repo.write("a.txt", "one\ntwo\nthree\nfour\n");
    repo.commit("Second");
    // The base moves on; its commits aren't the branch's.
    repo.git(&["checkout", "-q", "main"]);
    repo.write("theirs.txt", "x\n");
    repo.commit("Theirs");
    repo.git(&["checkout", "-q", "work"]);
    repo.write("a.txt", "one\ntwo\nthree\nfour\nfive\n");
    repo.write("[new] é.txt", "hello\n");
    fs::remove_file(repo.path().join("gone.txt")).unwrap();
    let index = fs::read(repo.path().join(".git/index")).unwrap();

    let work = repo.all_work("main").unwrap();
    assert_eq!(work.comparison.commit_count, 1);
    let files: Vec<_> = work.files.as_ref().unwrap().iter().map(|f| (f.file.path.as_str(), f.file.kind)).collect();
    assert_eq!(
        files,
        [("[new] é.txt", AppFileStatusKind::Untracked), ("a.txt", AppFileStatusKind::Modified), ("gone.txt", AppFileStatusKind::Deleted)]
    );
    assert_eq!(repo.added(&work, "a.txt"), ["four", "five"]);
    assert_eq!(repo.added(&work, "[new] é.txt"), ["hello"]);
    assert_eq!(fs::read(repo.path().join(".git/index")).unwrap(), index);
}

#[test]
fn a_files_content_id_follows_its_content_not_its_commit() {
    let repo = Repo::new();
    repo.write("b.txt", "b\n");
    repo.write("c.txt", "c\n");
    repo.commit("Second");
    let ids = || {
        let files = repo.all_work("main").unwrap().files.unwrap();
        files.into_iter().map(|f| f.content_id).collect::<Vec<_>>()
    };
    let before = ids();
    repo.write("c.txt", "changed\n");
    let changed = ids();
    assert_eq!(changed[0], before[0]);
    assert_ne!(changed[1], before[1]);
    repo.commit("Third");
    assert_eq!(ids(), changed);
}

#[test]
fn has_nothing_to_compare_without_a_shared_commit() {
    let repo = Repo::new();
    assert_eq!(repo.all_work("no-such-branch"), None);
    let same = repo.all_work("main").unwrap();
    assert_eq!((same.comparison.commit_count, same.files), (0, None));
    repo.git(&["checkout", "-q", "--orphan", "apart"]);
    repo.commit("Apart");
    assert_eq!(repo.all_work("main"), None);
}
