// Restores, applies and drops stash entries, the app's and others', in
// throwaway repositories with the bundled git.

use std::fs;
use std::path::Path;

use espalier_git::{
    apply_stash, conflicted_restore, create_stash_entry, drop_stash, get_changed_files, get_stashes, pop_stash, settle_restore, ExecOptions, GitRuntime, Settled,
    StashEntry,
};

/// A hermetic environment: no inherited global config, a fixed author.
struct Env {
    rt: GitRuntime,
    opts: ExecOptions,
    _home: tempfile::TempDir,
}

impl Env {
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
        Self { rt, opts, _home: home }
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        self.rt.git(args, cwd, "test", &self.opts).unwrap().stdout_text()
    }
}

struct Repo<'a> {
    env: &'a Env,
    dir: tempfile::TempDir,
}

impl<'a> Repo<'a> {
    /// A repository on `main` with one commit of `a.txt`.
    fn new(env: &'a Env) -> Self {
        let repo = Self { env, dir: tempfile::tempdir().unwrap() };
        repo.git(&["init", "-b", "main"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo.write("a.txt", "one\ntwo\nthree\n");
        repo.commit_all("First");
        repo
    }


    fn path(&self) -> &Path {
        self.dir.path()
    }
    fn git(&self, args: &[&str]) -> String {
        self.env.git(self.path(), args)
    }
    fn write(&self, name: &str, text: &str) {
        fs::write(self.path().join(name), text).unwrap();
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path().join(name)).unwrap()
    }
    fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }
    fn stashes(&self) -> Vec<StashEntry> {
        get_stashes(&self.env.rt, self.path(), &self.env.opts).unwrap()
    }
    fn dirty(&self) -> String {
        self.git(&["status", "--porcelain"])
    }
}

#[test]
fn applying_keeps_the_entry_and_restoring_drops_only_it() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.write("a.txt", "one\nTWO\nthree\n");
    repo.git(&["stash", "push", "-q", "-m", "by hand"]);
    repo.write("b[1].txt", "new\n");
    assert!(create_stash_entry(&env.rt, repo.path(), "main", &env.opts).unwrap());

    let entries = repo.stashes();
    assert_eq!(entries.iter().map(|e| e.title()).collect::<Vec<_>>(), ["main", "by hand"]);
    let by_hand = entries[1].sha.clone();

    assert!(apply_stash(&env.rt, repo.path(), &by_hand, &env.opts).unwrap());
    assert_eq!(repo.read("a.txt"), "one\nTWO\nthree\n");
    assert_eq!(repo.stashes().len(), 2);

    repo.git(&["reset", "-q", "--hard"]);
    assert!(pop_stash(&env.rt, repo.path(), &by_hand, &env.opts).unwrap());
    let left = repo.stashes();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].sha, entries[0].sha, "the newer entry stays");
}

#[test]
fn a_conflicted_restore_keeps_the_entry() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.write("a.txt", "one\nstashed\nthree\n");
    repo.git(&["stash", "push", "-q"]);
    repo.write("a.txt", "one\ncommitted\nthree\n");
    repo.commit_all("Second");

    let sha = repo.stashes()[0].sha.clone();
    assert!(!pop_stash(&env.rt, repo.path(), &sha, &env.opts).unwrap());
    let text = repo.read("a.txt");
    assert!(text.contains("<<<<<<<") && text.contains("stashed") && text.contains("committed"));
    assert_eq!(repo.stashes().len(), 1);
}

/// Resolved with the stash's changes kept, committed or not, a restored
/// entry goes; resolved without them, or only applied, it stays. The file's
/// name reads as a pattern, which would match another.
#[test]
fn a_conflicted_restore_is_settled_once_resolved() {
    for (drops, resolution, commits, expected) in [
        (true, "one\nstashed\nthree\n", false, Settled::Dropped),
        (true, "one\nstashed\nthree\n", true, Settled::Dropped),
        (true, "one\ncommitted\nthree\n", false, Settled::Kept),
        (false, "one\nstashed\nthree\n", false, Settled::Kept),
    ] {
        let env = Env::new();
        let repo = Repo::new(&env);
        repo.write("[a].txt", "one\ntwo\nthree\n");
        repo.commit_all("Second");
        repo.write("[a].txt", "one\nstashed\nthree\n");
        repo.git(&["stash", "push", "-q"]);
        repo.write("[a].txt", "one\ncommitted\nthree\n");
        repo.commit_all("Third");
        let sha = repo.stashes()[0].sha.clone();
        assert!(!pop_stash(&env.rt, repo.path(), &sha, &env.opts).unwrap());

        let restore = conflicted_restore(&env.rt, repo.path(), &sha, drops, &env.opts).unwrap().unwrap();
        assert_eq!(restore.paths, ["[a].txt"]);
        assert_eq!(settle_restore(&env.rt, repo.path(), &restore, &env.opts).unwrap(), Settled::StillConflicted);
        assert_eq!(repo.stashes().len(), 1);

        repo.write("[a].txt", resolution);
        repo.git(&["add", "-A"]);
        if commits {
            repo.git(&["commit", "-q", "-m", "Resolve"]);
        }
        // Another change is stashed meanwhile, which moves the entry.
        repo.write("a.txt", "other\n");
        repo.git(&["stash", "push", "-q", "--", "a.txt"]);
        assert_eq!(settle_restore(&env.rt, repo.path(), &restore, &env.opts).unwrap(), expected);
        assert_eq!(repo.stashes().iter().any(|e| e.sha == sha), expected == Settled::Kept);
        assert_eq!(repo.stashes().len(), if expected == Settled::Kept { 2 } else { 1 });
    }
}

/// An entry with untracked files restores nothing when one is in the way,
/// however the entry holds it: as git's third parent, or staged first by
/// the app.
#[test]
fn a_file_in_the_way_restores_nothing() {
    for by_app in [false, true] {
        let env = Env::new();
        let repo = Repo::new(&env);
        repo.write("a.txt", "one\nTWO\nthree\n");
        repo.write("new.txt", "stashed\n");
        if by_app {
            create_stash_entry(&env.rt, repo.path(), "main", &env.opts).unwrap();
        } else {
            repo.git(&["stash", "push", "-q", "--include-untracked"]);
        }
        repo.write("new.txt", "mine\n");

        let sha = repo.stashes()[0].sha.clone();
        let error = pop_stash(&env.rt, repo.path(), &sha, &env.opts).unwrap_err().to_string();
        assert!(error.contains("new.txt"), "{error}");
        assert_eq!(repo.read("a.txt"), "one\ntwo\nthree\n", "by_app: {by_app}");
        assert_eq!(repo.read("new.txt"), "mine\n");
        assert_eq!(repo.stashes().len(), 1);
    }
}

#[test]
fn local_changes_in_the_way_are_left_alone() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.write("a.txt", "one\nstashed\nthree\n");
    repo.git(&["stash", "push", "-q"]);
    repo.write("a.txt", "one\nmine\nthree\n");

    let sha = repo.stashes()[0].sha.clone();
    assert!(pop_stash(&env.rt, repo.path(), &sha, &env.opts).is_err());
    assert_eq!(repo.read("a.txt"), "one\nmine\nthree\n");
    assert_eq!(repo.stashes().len(), 1);
}

#[test]
fn dropping_removes_that_entry_and_changes_no_files() {
    let env = Env::new();
    let repo = Repo::new(&env);
    for text in ["first\n", "second\n"] {
        repo.write("a.txt", text);
        repo.git(&["stash", "push", "-q", "-m", text.trim()]);
    }
    let older = repo.stashes()[1].sha.clone();
    drop_stash(&env.rt, repo.path(), &older, &env.opts).unwrap();
    assert_eq!(repo.stashes().iter().map(|e| e.title()).collect::<Vec<_>>(), ["second"]);
    assert_eq!(repo.dirty(), "");
    // It's gone: dropping it again mustn't take another entry.
    assert!(drop_stash(&env.rt, repo.path(), &older, &env.opts).is_err());
    assert_eq!(repo.stashes().len(), 1);
}

#[test]
fn an_entrys_files_are_what_it_changed() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.write("a.txt", "one\nTWO\nthree\n");
    repo.write("new.txt", "x\n");
    create_stash_entry(&env.rt, repo.path(), "main", &env.opts).unwrap();
    let files = get_changed_files(&env.rt, repo.path(), &repo.stashes()[0].sha).unwrap().files;
    assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a.txt", "new.txt"]);
}
