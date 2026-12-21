// Renames, deletes, checks out and compares branches in throwaway
// repositories with the bundled git: a bare repository stands in for the
// remote, reached by its path.

use std::fs;
use std::path::Path;

use espalier_git::{
    ahead_behind, create_stash_entry, delete_branch, delete_remote_branch, get_stashes, mergeability, recent_branch_names, rename_branch,
    switch_to, ChangesStrategy, CheckoutTarget, ExecOptions, GitRuntime, Mergeability, SwitchOutcome,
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

    fn current(&self) -> String {
        self.git(&["branch", "--show-current"]).trim().to_string()
    }
    fn branches(&self) -> Vec<String> {
        self.git(&["for-each-ref", "--format=%(refname:strip=2)", "refs/heads"]).lines().map(Into::into).collect()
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

fn remote(remote_name: &str, name: &str) -> CheckoutTarget {
    CheckoutTarget::Remote { remote_name: remote_name.into(), name: name.into() }
}

#[test]
fn renaming_moves_the_branchs_stashes_in_order() {
    let env = Env::new();
    let repo = Repo::new(&env);
    for text in ["older\n", "newer\n"] {
        repo.write("a.txt", text);
        create_stash_entry(&env.rt, repo.path(), "main", &env.opts).unwrap();
    }
    repo.write("a.txt", "someone else's\n");
    create_stash_entry(&env.rt, repo.path(), "side", &env.opts).unwrap();
    rename_branch(&env.rt, repo.path(), "main", "trunk", &env.opts).unwrap();
    assert_eq!(repo.current(), "trunk");
    let stashes = get_stashes(&env.rt, repo.path(), &env.opts).unwrap();
    let held: Vec<_> = stashes.iter().map(|s| (s.branch.clone().unwrap(), repo.git(&["show", &format!("{}:a.txt", s.sha)]))).collect();
    let expect = |b: &str, t: &str| (b.to_string(), t.to_string());
    assert_eq!(held, [expect("trunk", "newer\n"), expect("trunk", "older\n"), expect("side", "someone else's\n")]);
}

#[test]
fn renames_only_the_case() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["branch", "fix"]);
    rename_branch(&env.rt, repo.path(), "fix", "Fix", &env.opts).unwrap();
    assert_eq!(repo.branches(), ["Fix", "main"]);
}

#[test]
fn a_rename_never_takes_another_branchs_name() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["branch", "other"]);
    repo.git(&["commit", "-q", "--allow-empty", "-m", "Second"]);
    let other = repo.head("other");
    assert!(rename_branch(&env.rt, repo.path(), "main", "other", &env.opts).is_err());
    assert_eq!(repo.branches(), ["main", "other"]);
    assert_eq!(repo.head("other"), other);
}

#[test]
fn deleting_the_current_branch_leaves_it_first() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["checkout", "-q", "-b", "gone"]);
    // Unmerged commits don't keep it.
    repo.git(&["commit", "-q", "--allow-empty", "-m", "Only here"]);
    delete_branch(&env.rt, repo.path(), "gone", Some(&CheckoutTarget::Local("main".into())), None, &env.opts).unwrap();
    assert_eq!((repo.current().as_str(), repo.branches()), ("main", vec!["main".to_string()]));
}

#[test]
fn a_branch_that_cant_be_left_isnt_deleted() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["checkout", "-q", "-b", "gone"]);
    repo.write("a.txt", "theirs\n");
    repo.commit_all("Change");
    repo.write("a.txt", "uncommitted\n");
    let main = CheckoutTarget::Local("main".into());
    assert!(delete_branch(&env.rt, repo.path(), "gone", Some(&main), None, &env.opts).is_err());
    assert_eq!(repo.current(), "gone");
    assert_eq!(fs::read_to_string(repo.path().join("a.txt")).unwrap(), "uncommitted\n");
}

#[test]
fn nothing_is_deleted_or_renamed_during_a_rebase() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.write("a.txt", "side\n");
    repo.commit_all("Side");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("a.txt", "main\n");
    repo.commit_all("Main");
    repo.git(&["branch", "bystander"]);
    let _ = env.rt.git(&["rebase", "side"], repo.path(), "test", &env.opts);
    assert!(delete_branch(&env.rt, repo.path(), "bystander", None, None, &env.opts).is_err());
    assert!(rename_branch(&env.rt, repo.path(), "bystander", "renamed", &env.opts).is_err());
    assert_eq!(repo.branches(), ["bystander", "main", "side"]);
}

#[test]
fn deletes_the_upstream_only_when_asked() {
    let env = Env::new();
    let source = Repo::new(&env);
    source.git(&["branch", "one"]);
    source.git(&["branch", "two"]);
    let bare = remote_from(&source);
    source.git(&["push", "-q", bare.path().to_str().unwrap(), "one", "two"]);
    // A tag of the branch's name must stay.
    source.git(&["tag", "two"]);
    source.git(&["push", "-q", bare.path().to_str().unwrap(), "refs/tags/two"]);
    let repo = Repo::clone_of(&env, bare.path());
    for name in ["one", "two"] {
        switch_to(&env.rt, repo.path(), &remote(&format!("origin/{name}"), name), ChangesStrategy::LeaveOnCurrent, &env.opts).unwrap();
    }
    repo.git(&["checkout", "-q", "main"]);
    delete_branch(&env.rt, repo.path(), "one", None, None, &env.opts).unwrap();
    delete_branch(&env.rt, repo.path(), "two", None, Some(("origin", "two")), &env.opts).unwrap();
    let left = env.git(bare.path(), &["for-each-ref", "--format=%(refname)"]);
    assert_eq!(left.lines().collect::<Vec<_>>(), ["refs/heads/main", "refs/heads/one", "refs/tags/two"]);
}

#[test]
fn a_remote_branch_already_gone_loses_its_ref_here() {
    let env = Env::new();
    let source = Repo::new(&env);
    source.git(&["branch", "gone"]);
    let bare = remote_from(&source);
    source.git(&["push", "-q", bare.path().to_str().unwrap(), "gone"]);
    let repo = Repo::clone_of(&env, bare.path());
    env.git(bare.path(), &["branch", "-D", "gone"]);
    delete_remote_branch(&env.rt, repo.path(), "origin", "gone", &env.opts).unwrap();
    assert!(!repo.git(&["for-each-ref", "refs/remotes"]).contains("gone"));
}

#[test]
fn checks_out_a_remote_branch_with_changes_brought_along() {
    let env = Env::new();
    let source = Repo::new(&env);
    source.git(&["checkout", "-q", "-b", "feature/x"]);
    source.write("a.txt", "ONE\ntwo\nthree\n");
    source.commit_all("Feature");
    let bare = remote_from(&source);
    source.git(&["push", "-q", bare.path().to_str().unwrap(), "feature/x"]);
    let repo = Repo::clone_of(&env, bare.path());
    repo.write("a.txt", "one\ntwo\nTHREE\n");
    let outcome = switch_to(&env.rt, repo.path(), &remote("origin/feature/x", "feature/x"), ChangesStrategy::Bring, &env.opts).unwrap();
    // Lines too close to merge conflict; the changes stay stashed then.
    assert_eq!(repo.current(), "feature/x");
    assert_eq!(repo.git(&["rev-parse", "--abbrev-ref", "@{upstream}"]).trim(), "origin/feature/x");
    let text = fs::read_to_string(repo.path().join("a.txt")).unwrap();
    assert!(text.contains("ONE") && text.contains("THREE"));
    let stashed = get_stashes(&env.rt, repo.path(), &env.opts).unwrap().len();
    assert_eq!(stashed, if outcome == SwitchOutcome::Switched { 0 } else { 1 });
}

#[test]
fn lists_recent_branches_and_none_before_the_first_commit() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["checkout", "-q", "-b", "one"]);
    repo.git(&["checkout", "-q", "-b", "two"]);
    repo.git(&["checkout", "-q", "main"]);
    assert_eq!(recent_branch_names(&env.rt, repo.path(), 6, &env.opts).unwrap(), ["main", "two", "one"]);
    let empty = tempfile::tempdir().unwrap();
    env.git(empty.path(), &["init", "-q"]);
    assert!(recent_branch_names(&env.rt, empty.path(), 6, &env.opts).unwrap().is_empty());
}

#[test]
fn compares_and_tries_merges_without_touching_files() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["checkout", "-q", "-b", "clash"]);
    repo.write("a.txt", "clash\n");
    repo.commit_all("Clash");
    repo.git(&["commit", "-q", "--allow-empty", "-m", "More"]);
    repo.git(&["checkout", "-q", "-b", "clean", "main"]);
    repo.write("b.txt", "b\n");
    repo.commit_all("Clean");
    repo.git(&["checkout", "-q", "--orphan", "island"]);
    repo.commit_all("Island");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("a.txt", "main\n");
    repo.commit_all("Main");
    let try_merge = |b: &str| mergeability(&env.rt, repo.path(), &repo.head("main"), &repo.head(b), &env.opts).unwrap();
    assert_eq!(ahead_behind(&env.rt, repo.path(), "main", "clash", &env.opts).unwrap(), (2, 1));
    assert_eq!(try_merge("clash"), Mergeability::Conflicts(1));
    assert_eq!(try_merge("clean"), Mergeability::Clean);
    assert_eq!(try_merge("island"), Mergeability::Unrelated);
    assert_eq!(repo.git(&["status", "--short"]), "");
}
