// Adds, deletes and renames worktrees, and force pushes, in throwaway
// repositories with the bundled git.

use std::fs;
use std::path::{Path, PathBuf};

use espalier_git::{
    add_worktree, fetch, force_push, is_ancestor, list_worktrees, remove_worktree, rename_worktree, worktree_holding, ExecOptions, GitError,
    GitRuntime, Worktree, WorktreeBranch,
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


    /// A clone of `remote`.
    fn clone_of(env: &'a Env, remote: &Path) -> Self {
        let dir = tempfile::tempdir().unwrap();
        // Without the bundled git's autocrlf, so files check out as committed.
        env.git(dir.path(), &["clone", "-q", "-c", "core.autocrlf=false", remote.to_str().unwrap(), "."]);
        Self { env, dir }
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
    fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }
    fn head(&self, reference: &str) -> String {
        self.git(&["rev-parse", reference]).trim().to_string()
    }
}

/// A bare repository holding `source`'s `main`.
fn remote_from(source: &Repo) -> tempfile::TempDir {
    let bare = tempfile::tempdir().unwrap();
    source.env.git(bare.path(), &["init", "-q", "--bare", "-b", "main"]);
    source.git(&["push", "-q", bare.path().to_str().unwrap(), "main"]);
    bare
}

impl Repo<'_> {
    fn add(&self, folder: &Path, branch: WorktreeBranch) -> Result<Worktree, GitError> {
        add_worktree(&self.env.rt, self.path(), folder, &branch, &self.env.opts)
    }
    fn remove(&self, folder: &Path, force: bool, is_missing: bool) -> Result<PathBuf, GitError> {
        remove_worktree(&self.env.rt, self.path(), folder, force, is_missing, &self.env.opts)
    }
    fn rename(&self, folder: &Path, name: &str) -> Result<PathBuf, GitError> {
        rename_worktree(&self.env.rt, self.path(), folder, name, &self.env.opts)
    }
    fn worktrees(&self) -> Vec<Worktree> {
        list_worktrees(&self.env.rt, self.path(), &self.env.opts).unwrap()
    }
}

fn new(name: &str) -> WorktreeBranch {
    WorktreeBranch::New(name.into())
}

#[test]
fn adds_worktrees_on_new_existing_and_remote_branches() {
    let env = Env::new();
    let source = Repo::new(&env);
    source.git(&["branch", "topic"]);
    let bare = remote_from(&source);
    source.git(&["push", "-q", bare.path().to_str().unwrap(), "topic"]);
    let repo = Repo::clone_of(&env, bare.path());
    repo.git(&["branch", "old"]);
    let out = tempfile::tempdir().unwrap();

    let added = repo.add(&out.path().join("a new [1]"), new("fresh")).unwrap();
    assert_eq!(added.branch_name(), Some("fresh"));
    assert!(added.path.join("a.txt").exists() && !added.is_main);
    assert_eq!(repo.add(&out.path().join("b"), WorktreeBranch::Existing("old".into())).unwrap().branch_name(), Some("old"));
    let topic = WorktreeBranch::Remote { remote_name: "origin/topic".into(), name: "topic".into() };
    let topic = repo.add(&out.path().join("c"), topic).unwrap();
    assert_eq!(env.git(&topic.path, &["rev-parse", "--abbrev-ref", "@{upstream}"]).trim(), "origin/topic");

    // A branch another worktree has is found there, not here.
    let all = repo.worktrees();
    assert_eq!(all.len(), 4);
    assert_eq!(worktree_holding(&all, "old", repo.path()).unwrap().name(), "b");
    assert!(worktree_holding(&all, "main", repo.path()).is_none());
}

#[test]
fn a_refused_add_leaves_nothing_behind() {
    let env = Env::new();
    let repo = Repo::new(&env);
    let out = tempfile::tempdir().unwrap();
    fs::create_dir(out.path().join("full")).unwrap();
    fs::write(out.path().join("full/keep.txt"), "mine").unwrap();
    assert!(repo.add(&out.path().join("full"), new("one")).is_err());
    assert_eq!(fs::read_to_string(out.path().join("full/keep.txt")).unwrap(), "mine");
    assert!(repo.add(Path::new("relative"), new("two")).is_err());
    // The branch checked out here can't be checked out again.
    assert!(repo.add(&out.path().join("again"), WorktreeBranch::Existing("main".into())).is_err());
    assert_eq!(repo.worktrees().len(), 1);
}

#[test]
fn deletes_a_worktree_with_changes_only_when_forced() {
    let env = Env::new();
    let repo = Repo::new(&env);
    let out = tempfile::tempdir().unwrap();
    let folder = repo.add(&out.path().join("work"), new("work")).unwrap().path;
    fs::write(folder.join("new.txt"), "unsaved").unwrap();
    assert!(repo.remove(&folder, false, false).is_err());
    assert_eq!(fs::read_to_string(folder.join("new.txt")).unwrap(), "unsaved");

    // From inside it, the main worktree is where to go next.
    let main = remove_worktree(&env.rt, &folder, &folder, true, false, &env.opts).unwrap();
    assert!(!folder.exists());
    assert!(espalier_git::same_folder(&main, repo.path()));
    // Its branch stays.
    assert!(!repo.git(&["branch", "--list", "work"]).is_empty());
}

#[test]
fn never_deletes_or_renames_the_main_or_a_locked_worktree() {
    let env = Env::new();
    let repo = Repo::new(&env);
    let out = tempfile::tempdir().unwrap();
    let folder = repo.add(&out.path().join("kept"), new("kept")).unwrap().path;
    repo.git(&["worktree", "lock", folder.to_str().unwrap()]);
    for path in [repo.path(), &folder] {
        assert!(repo.remove(path, true, false).is_err());
        assert!(repo.rename(path, "other").is_err());
        assert!(path.join("a.txt").exists());
    }
    assert!(repo.remove(out.path(), true, false).is_err());
    // A locked worktree whose folder is gone may be on an unplugged drive.
    fs::remove_dir_all(&folder).unwrap();
    assert!(!repo.worktrees()[1].is_missing());
}

#[test]
fn a_missing_worktree_that_came_back_is_left_in_place() {
    let env = Env::new();
    let repo = Repo::new(&env);
    let out = tempfile::tempdir().unwrap();
    let folder = repo.add(&out.path().join("away"), new("away")).unwrap().path;
    let aside = out.path().join("aside");
    fs::rename(&folder, &aside).unwrap();
    assert!(repo.worktrees()[1].is_missing());
    fs::rename(&aside, &folder).unwrap();
    assert!(repo.remove(&folder, false, true).is_err());
    assert!(folder.join("a.txt").exists());

    fs::remove_dir_all(&folder).unwrap();
    repo.remove(&folder, false, true).unwrap();
    assert_eq!(repo.worktrees().len(), 1);
}

#[test]
fn renames_a_worktree_with_its_changes() {
    let env = Env::new();
    let repo = Repo::new(&env);
    let out = tempfile::tempdir().unwrap();
    let folder = repo.add(&out.path().join("before"), new("work")).unwrap().path;
    fs::write(folder.join("new.txt"), "unsaved").unwrap();
    fs::write(out.path().join("taken"), "a file").unwrap();
    for name in ["taken", "", "in/side", "in\\side"] {
        assert!(repo.rename(&folder, name).is_err());
    }
    let moved = repo.rename(&folder, "after it").unwrap();
    assert_eq!(fs::read_to_string(moved.join("new.txt")).unwrap(), "unsaved");
    assert!(!folder.exists());
    assert_eq!(repo.worktrees()[1].name(), "after it");
}

#[test]
fn a_force_push_never_overwrites_commits_pushed_since_the_rewrite() {
    let env = Env::new();
    let source = Repo::new(&env);
    let bare = remote_from(&source);
    let mine = Repo::clone_of(&env, bare.path());
    let theirs = Repo::clone_of(&env, bare.path());
    let lease = mine.head("origin/main");
    mine.git(&["commit", "-q", "--amend", "-m", "Rewritten"]);
    let push = |lease: Option<&str>| force_push(&env.rt, mine.path(), "origin", "main", "main", lease, &env.opts);
    assert!(is_ancestor(&env.rt, mine.path(), &lease, "origin/main", &env.opts).unwrap());
    assert!(!is_ancestor(&env.rt, mine.path(), &lease, "main", &env.opts).unwrap());

    theirs.write("b.txt", "theirs");
    theirs.commit_all("Theirs");
    theirs.git(&["push", "-q"]);
    assert!(push(Some(&lease)).is_err());
    // Even once a fetch has moved what's known of the remote.
    fetch(&env.rt, mine.path(), "origin", &env.opts).unwrap();
    assert!(push(Some(&lease)).is_err());
    assert_eq!(env.git(bare.path(), &["log", "-1", "--format=%s", "main"]).trim(), "Theirs");

    // Chosen by hand after fetching, it replaces what was fetched.
    push(None).unwrap();
    assert_eq!(env.git(bare.path(), &["log", "-1", "--format=%s", "main"]).trim(), "Rewritten");
}
