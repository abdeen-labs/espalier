// Reads, pushes and cleans up worktrees as Home does, in throwaway
// repositories with the bundled git.

use std::fs;
use std::path::{Path, PathBuf};

use espalier_git::{
    clean_up, push_target, push_worktree, snapshot_worktree, CleanUpKind, CleanUpOutcome, CleanUpRequest, ExecOptions, GitRuntime, PushRefusal,
    WorktreeSnapshot,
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

/// A clone on `main`, with `feature` published and one commit ahead of
/// `main`, checked out in a linked worktree.
struct Merged<'a> {
    repo: Repo<'a>,
    remote: tempfile::TempDir,
    _folders: tempfile::TempDir,
    feature: PathBuf,
}

impl<'a> Merged<'a> {
    fn new(env: &'a Env, folder: &str) -> Self {
        let source = Repo::new(env);
        let remote = tempfile::tempdir().unwrap();
        env.git(remote.path(), &["init", "-q", "--bare", "-b", "main"]);
        source.git(&["push", "-q", remote.path().to_str().unwrap(), "main"]);
        let repo = Repo::clone_of(env, remote.path());
        repo.git(&["checkout", "-q", "-b", "feature"]);
        repo.write("feature.txt", "feature\n");
        repo.commit_all("Feature");
        repo.git(&["push", "-q", "-u", "origin", "feature"]);
        repo.git(&["checkout", "-q", "main"]);
        let folders = tempfile::tempdir().unwrap();
        let feature = folders.path().join(folder);
        repo.git(&["worktree", "add", "-q", feature.to_str().unwrap(), "feature"]);
        Self { repo, remote, _folders: folders, feature }
    }
    fn env(&self) -> &Env {
        self.repo.env
    }
    fn request(&self) -> CleanUpRequest {
        CleanUpRequest { worktree: self.feature.clone(), branch: "feature".into(), merged_commit: self.repo.head("refs/heads/feature") }
    }
    fn clean(&self, request: &CleanUpRequest, confirmed: CleanUpKind) -> Result<CleanUpOutcome, espalier_git::GitError> {
        clean_up(&self.env().rt, self.repo.path(), request, confirmed, &self.env().opts)
    }
    fn local_branches(&self) -> String {
        self.repo.git(&["for-each-ref", "--format=%(refname)", "refs/heads"])
    }
    fn remote_branches(&self) -> String {
        self.env().git(self.remote.path(), &["for-each-ref", "--format=%(refname)", "refs/heads"])
    }
    fn in_feature(&self, args: &[&str]) -> String {
        self.env().git(&self.feature, args)
    }
}

fn snapshot(env: &Env, path: &Path) -> WorktreeSnapshot {
    snapshot_worktree(&env.rt, path, &env.opts).unwrap().unwrap()
}

#[test]
fn cleans_up_a_linked_worktree_and_leaves_the_remote_branch() {
    let env = Env::new();
    let made = Merged::new(&env, "feature-tree");
    // Not an ancestor of main, as after a squash merge.
    made.repo.git(&["tag", "feature", "main"]);
    let outcome = made.clean(&made.request(), CleanUpKind::Linked).unwrap();
    assert!(matches!(outcome, CleanUpOutcome::RemovedWorktree(_)));
    assert!(!made.feature.exists());
    assert_eq!(made.local_branches(), "refs/heads/main\n");
    assert!(made.remote_branches().contains("refs/heads/feature"));
    // The tag of the same name stays.
    assert_eq!(made.repo.git(&["tag"]), "feature\n");
}

#[test]
fn a_worktree_named_like_a_pattern_goes_alone() {
    let env = Env::new();
    let made = Merged::new(&env, "f[eo]ature");
    let decoy = made.feature.with_file_name("feature");
    fs::create_dir(&decoy).unwrap();
    made.clean(&made.request(), CleanUpKind::Linked).unwrap();
    assert!(!made.feature.exists() && decoy.exists());
}

#[test]
fn a_missing_worktree_is_removed_and_one_that_came_back_asks_again() {
    let env = Env::new();
    let made = Merged::new(&env, "feature-tree");
    let request = made.request();
    let aside = made.feature.with_file_name("aside");
    // Agreed to as missing, but it's there: nothing goes.
    let outcome = made.clean(&request, CleanUpKind::MissingLinked).unwrap();
    assert!(matches!(outcome, CleanUpOutcome::AskAgain(plan) if plan.kind == CleanUpKind::Linked));
    assert!(made.feature.exists() && made.local_branches().contains("feature"));

    fs::rename(&made.feature, &aside).unwrap();
    made.clean(&request, CleanUpKind::MissingLinked).unwrap();
    assert_eq!(made.local_branches(), "refs/heads/main\n");
    assert!(aside.join("feature.txt").exists());
}

#[test]
fn the_main_worktree_checks_out_the_default_branch() {
    let env = Env::new();
    for has_local_main in [true, false] {
        let made = Merged::new(&env, "feature-tree");
        made.repo.git(&["worktree", "remove", made.feature.to_str().unwrap()]);
        made.repo.git(&["checkout", "-q", "feature"]);
        if !has_local_main {
            made.repo.git(&["branch", "-q", "-D", "main"]);
        }
        let request = CleanUpRequest { worktree: made.repo.path().into(), ..made.request() };
        // Agreeing to delete a worktree isn't agreeing to this.
        assert!(matches!(made.clean(&request, CleanUpKind::Linked).unwrap(), CleanUpOutcome::AskAgain(_)));
        assert_eq!(made.clean(&request, CleanUpKind::Main).unwrap(), CleanUpOutcome::CheckedOut("main".into()));
        assert_eq!(made.repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main\n");
        assert_eq!(made.repo.git(&["rev-parse", "--abbrev-ref", "main@{upstream}"]), "origin/main\n");
        assert_eq!(made.local_branches(), "refs/heads/main\n");
    }
}

#[test]
fn refuses_to_clean_up_and_changes_nothing() {
    let env = Env::new();
    for case in ["tip moved", "changed", "untracked", "locked", "another branch", "twice", "default", "no default", "merging"] {
        let made = Merged::new(&env, "feature-tree");
        let mut request = made.request();
        let folder = made.feature.to_str().unwrap().to_string();
        let mut confirmed = CleanUpKind::Linked;
        match case {
            "tip moved" => {
                made.in_feature(&["commit", "-q", "--allow-empty", "-m", "After"]);
            }
            "changed" => fs::write(made.feature.join("feature.txt"), "changed\n").unwrap(),
            "untracked" => fs::write(made.feature.join("new.txt"), "new\n").unwrap(),
            "locked" => {
                made.repo.git(&["worktree", "lock", &folder]);
            }
            "another branch" => {
                made.in_feature(&["checkout", "-q", "-b", "other"]);
            }
            "twice" => {
                let second = made.feature.with_file_name("second");
                made.repo.git(&["worktree", "add", "-q", "--force", second.to_str().unwrap(), "feature"]);
            }
            "default" => {
                request = CleanUpRequest { worktree: made.repo.path().into(), branch: "main".into(), merged_commit: made.repo.head("main") };
                confirmed = CleanUpKind::Main;
            }
            "no default" => {
                made.repo.git(&["remote", "set-head", "origin", "-d"]);
                made.repo.git(&["branch", "-q", "-m", "main", "trunk"]);
            }
            _ => {
                made.repo.git(&["commit", "-q", "--allow-empty", "-m", "Main"]);
                made.in_feature(&["merge", "-q", "--no-commit", "-s", "ours", "main"]);
            }
        }
        let before = (made.repo.git(&["worktree", "list", "--porcelain"]), made.repo.git(&["show-ref"]));
        assert!(made.clean(&request, confirmed).is_err(), "{case}");
        assert_eq!((made.repo.git(&["worktree", "list", "--porcelain"]), made.repo.git(&["show-ref"])), before, "{case}");
        assert!(made.feature.exists(), "{case}");
    }
}

#[test]
fn pushes_a_linked_worktree_and_leaves_the_others() {
    let env = Env::new();
    let made = Merged::new(&env, "feature-tree");
    fs::write(made.feature.join("draft.txt"), "draft\n").unwrap();
    made.in_feature(&["commit", "-q", "--allow-empty", "-m", "More"]);
    // Commits on main that nobody asked to push.
    made.repo.git(&["commit", "-q", "--allow-empty", "-m", "Main"]);
    let remote_main = env.git(made.remote.path(), &["rev-parse", "main"]);
    let (target, _) = push_worktree(&env.rt, &made.feature, &[], &env.opts).unwrap();
    assert_eq!((target.branch.as_str(), target.ahead_behind), ("feature", Some((1, 0))));
    assert_eq!(env.git(made.remote.path(), &["rev-parse", "feature"]).trim(), made.repo.head("feature"));
    assert_eq!(env.git(made.remote.path(), &["rev-parse", "main"]), remote_main);
    assert!(made.feature.join("draft.txt").exists());
}

#[test]
fn says_how_far_behind_a_branch_is_and_never_forces_it() {
    let env = Env::new();
    let made = Merged::new(&env, "feature-tree");
    made.in_feature(&["commit", "-q", "--allow-empty", "-m", "Theirs"]);
    made.in_feature(&["push", "-q"]);
    let theirs = env.git(made.remote.path(), &["rev-parse", "feature"]);
    made.in_feature(&["reset", "-q", "--hard", "HEAD~1"]);
    made.in_feature(&["commit", "-q", "--allow-empty", "-m", "Mine"]);
    made.in_feature(&["commit", "-q", "--allow-empty", "-m", "Mine too"]);
    let target = push_target(&env.rt, &made.feature, &env.opts).unwrap().unwrap();
    assert_eq!(target.ahead_behind, Some((2, 1)));
    assert!(push_worktree(&env.rt, &made.feature, &[], &env.opts).is_err());
    assert_eq!(env.git(made.remote.path(), &["rev-parse", "feature"]), theirs);
}

#[test]
fn refuses_to_push_what_has_nowhere_to_go() {
    let env = Env::new();
    let made = Merged::new(&env, "feature-tree");
    let refusal = || push_target(&env.rt, &made.feature, &env.opts).unwrap().unwrap_err();
    made.in_feature(&["checkout", "-q", "--detach"]);
    assert_eq!(refusal(), PushRefusal::Detached("feature-tree".into()));
    made.in_feature(&["checkout", "-q", "--no-track", "-b", "local"]);
    assert_eq!(refusal(), PushRefusal::NoUpstream("local".into()));
    made.in_feature(&["checkout", "-q", "--orphan", "empty"]);
    assert_eq!(refusal(), PushRefusal::Unborn("empty".into()));
    made.in_feature(&["checkout", "-q", "-f", "feature"]);
    made.repo.git(&["config", "branch.feature.remote", "gone"]);
    assert_eq!(refusal(), PushRefusal::RemoteGone { branch: "feature".into(), remote: "gone".into() });
    fs::remove_dir_all(&made.feature).unwrap();
    assert_eq!(refusal(), PushRefusal::FolderMissing("feature-tree".into()));
}

#[test]
fn a_snapshot_tells_where_the_worktree_is() {
    let env = Env::new();
    let made = Merged::new(&env, "feature-tree");
    let clean = snapshot(&env, &made.feature);
    assert_eq!((clean.branch.as_deref(), clean.upstream.as_deref()), (Some("feature"), Some("origin/feature")));
    assert_eq!((clean.ahead_behind, clean.changed_files, clean.fingerprint.as_str()), (Some((0, 0)), 0, ""));
    assert_eq!(clean.tip.as_deref(), Some(made.repo.head("feature").as_str()));
    assert!(clean.last_changed.is_some());
    for n in 1..=4 {
        made.in_feature(&["commit", "-q", "--allow-empty", "-m", &format!("Commit {n}")]);
    }
    assert_eq!(snapshot(&env, &made.feature).unpushed, ["Commit 4", "Commit 3", "Commit 2"]);
}

#[test]
fn a_snapshot_names_conflicts_first_and_the_stopped_operation() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["checkout", "-q", "-b", "other"]);
    repo.write("a.txt", "theirs\n");
    for name in ["0.txt", "1.txt", "2.txt"] {
        repo.write(name, "new\n");
    }
    repo.commit_all("Theirs");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("a.txt", "ours\n");
    repo.commit_all("Ours");
    assert!(env.rt.git(&["merge", "other"], repo.path(), "test", &env.opts).is_err());
    let stopped = snapshot(&env, repo.path());
    assert_eq!((stopped.operation, stopped.conflicted_files, stopped.changed_files), (Some("Merge"), 1, 4));
    assert_eq!(stopped.sample.iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(), ["a.txt", "0.txt", "1.txt"]);
}

#[test]
fn the_fingerprint_follows_the_changed_files_alone() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.write(".gitignore", "*.log\n");
    repo.commit_all("Ignore");
    let print = || snapshot(&env, repo.path()).fingerprint;
    let set_time = |name: &str, seconds: u64| {
        let file = fs::File::options().write(true).open(repo.path().join(name)).unwrap();
        file.set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds)).unwrap();
    };
    // An ignored file, and a file touched without a change.
    repo.write("build.log", "log\n");
    set_time("a.txt", 1_700_000_000);
    assert_eq!(print(), "");
    repo.write("a.txt", "changed\n");
    set_time("a.txt", 1_700_000_100);
    let changed = print();
    assert!(!changed.is_empty());
    assert_eq!(print(), changed);
    // Written again, staged, and deleted.
    set_time("a.txt", 1_700_000_200);
    let again = print();
    repo.git(&["add", "a.txt"]);
    let staged = print();
    fs::remove_file(repo.path().join("a.txt")).unwrap();
    let deleted = print();
    let all = [changed, again, staged, deleted];
    assert_eq!(all.iter().collect::<std::collections::HashSet<_>>().len(), 4);
}

#[test]
fn tells_where_branches_are_pushed_and_which_are_gone() {
    let env = Env::new();
    let origin = Repo::new(&env);
    for branch in ["tides", "tides-old", "team/x"] {
        origin.git(&["branch", branch]);
    }
    let repo = Repo::clone_of(&env, origin.path());
    repo.git(&["branch", "mine", "origin/tides"]);
    repo.git(&["branch", "old", "origin/tides-old"]);
    repo.git(&["branch", "team/x", "origin/team/x"]);
    repo.git(&["branch", "local", "--track", "main"]);
    repo.git(&["branch", "alone", "--no-track"]);
    origin.git(&["branch", "-D", "tides-old"]);
    repo.git(&["fetch", "--prune"]);
    // "team" is a folder of branches, not one.
    let mut found = espalier_git::branch_upstreams(&env.rt, repo.path(), &["mine", "old", "team", "local", "alone", "missing"], &env.opts).unwrap();
    found.sort_by(|a, b| a.branch.cmp(&b.branch));
    let found: Vec<_> = found.iter().map(|u| (u.branch.as_str(), u.remote.as_str(), u.remote_branch.as_str(), u.is_gone)).collect();
    assert_eq!(found, [("mine", "origin", "tides", false), ("old", "origin", "tides-old", true)]);
}

#[test]
fn a_commit_graph_is_written_once_for_a_repository_and_its_worktrees() {
    let env = Env::new();
    let merged = Merged::new(&env, "feature-tree");
    let (repo, write) = (&merged.repo, |path: &Path| espalier_git::write_commit_graph_if_missing(&env.rt, path, &env.opts).unwrap());
    let refs = repo.git(&["for-each-ref"]);
    assert!(write(&merged.feature));
    assert!(repo.path().join(".git/objects/info/commit-graphs/commit-graph-chain").exists());
    assert!(!write(repo.path()));
    assert_eq!(repo.git(&["for-each-ref"]), refs);
    repo.git(&["commit-graph", "verify"]);
}
