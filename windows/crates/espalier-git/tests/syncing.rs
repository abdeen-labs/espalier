// Switches branches, stashes, fetches, pulls and pushes in throwaway
// repositories with the bundled git: a bare repository stands in for the
// remote, reached by its path.

use std::fs;
use std::path::{Path, PathBuf};

use espalier_git::{
    branches_on_remote, pull_request_seed,
    check_branch_name, create_branch, fast_forward_other_branches, fetch, fetch_and_fast_forward, get_remotes, get_stashes, get_status, last_stash_for_branch, pop_stash, pull, prune_fork_remotes, pull_request_branch, pull_request_changes, push, remote_urls, is_fork_remote_marked, switch_branch, urls_match, DiffSource, PullRequestHead,
    ChangesStrategy, ExecOptions, GitRuntime, StatusResult, SwitchOutcome, SyncAction,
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
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path().join(name)).unwrap()
    }
    fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }
    fn status(&self) -> StatusResult {
        get_status(&self.env.rt, self.path(), true).unwrap().unwrap()
    }
    fn branch(&self) -> Option<String> {
        self.status().current_branch
    }
    fn changed(&self) -> Vec<String> {
        let mut paths: Vec<String> = self.status().files.into_iter().map(|f| f.path).collect();
        paths.sort();
        paths
    }
    fn head(&self, reference: &str) -> String {
        self.git(&["rev-parse", reference]).trim().to_string()
    }
    fn switch(&self, target: &str, strategy: ChangesStrategy) -> SwitchOutcome {
        switch_branch(&self.env.rt, self.path(), target, strategy, &self.env.opts).unwrap()
    }
}

/// A bare repository holding `source`'s `main`.
fn remote_from(source: &Repo) -> tempfile::TempDir {
    let bare = tempfile::tempdir().unwrap();
    source.env.git(bare.path(), &["init", "-q", "--bare", "-b", "main"]);
    source.git(&["push", "-q", bare.path().to_str().unwrap(), "main"]);
    bare
}

fn path_of(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().to_path_buf()
}

#[test]
fn switches_with_no_changes() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["branch", "other"]);
    assert_eq!(repo.switch("other", ChangesStrategy::LeaveOnCurrent), SwitchOutcome::Switched);
    assert_eq!(repo.branch().as_deref(), Some("other"));
    assert!(get_stashes(&env.rt, repo.path(), &env.opts).unwrap().is_empty());
}

#[test]
fn leaves_changes_on_the_branch_and_restores_them() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["branch", "other"]);
    repo.write("a.txt", "one\nTWO\nthree\n");
    repo.write("new.txt", "brand new\n");

    repo.switch("other", ChangesStrategy::LeaveOnCurrent);
    assert_eq!(repo.branch().as_deref(), Some("other"));
    assert!(repo.changed().is_empty(), "the changes stay behind");
    assert!(!repo.path().join("new.txt").exists(), "the untracked file is stashed too");

    // Back on main, the entry is there to restore.
    repo.switch("main", ChangesStrategy::LeaveOnCurrent);
    let entry = last_stash_for_branch(&env.rt, repo.path(), "main", &env.opts).unwrap().expect("a stash for main");
    assert!(pop_stash(&env.rt, repo.path(), &entry.sha, &env.opts).unwrap());
    assert_eq!(repo.read("a.txt"), "one\nTWO\nthree\n");
    assert_eq!(repo.read("new.txt"), "brand new\n");
    assert!(get_stashes(&env.rt, repo.path(), &env.opts).unwrap().is_empty(), "restoring drops the entry");
}

#[test]
fn brings_changes_git_can_carry() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["branch", "other"]);
    repo.write("a.txt", "one\nTWO\nthree\n");
    repo.write("new.txt", "brand new\n");

    assert_eq!(repo.switch("other", ChangesStrategy::Bring), SwitchOutcome::Switched);
    assert_eq!(repo.branch().as_deref(), Some("other"));
    assert_eq!(repo.changed(), vec!["a.txt", "new.txt"]);
    assert!(get_stashes(&env.rt, repo.path(), &env.opts).unwrap().is_empty());
}

#[test]
fn brings_changes_through_a_stash_when_the_branch_changed_the_file() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["checkout", "-q", "-b", "other"]);
    repo.write("a.txt", "one\ntwo\nthree\nfour\n");
    repo.commit_all("Add four");
    repo.git(&["checkout", "-q", "main"]);
    // A change git won't carry over as is (the file differs on other), but
    // one that applies cleanly on other's version.
    repo.write("a.txt", "ONE\ntwo\nthree\n");

    assert_eq!(repo.switch("other", ChangesStrategy::Bring), SwitchOutcome::Switched);
    assert_eq!(repo.branch().as_deref(), Some("other"));
    assert_eq!(repo.read("a.txt"), "ONE\ntwo\nthree\nfour\n");
    assert!(get_stashes(&env.rt, repo.path(), &env.opts).unwrap().is_empty(), "the stash is dropped once applied");
}

#[test]
fn keeps_the_stash_when_brought_changes_conflict() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["checkout", "-q", "-b", "other"]);
    repo.write("a.txt", "one\nOTHER\nthree\n");
    repo.commit_all("Change two on other");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("a.txt", "one\nMINE\nthree\n");

    assert!(matches!(repo.switch("other", ChangesStrategy::Bring), SwitchOutcome::SwitchedWithConflicts(_)));
    assert_eq!(repo.branch().as_deref(), Some("other"));
    assert!(repo.read("a.txt").contains("MINE"), "the change is in the file, with conflict markers");
    let entry = last_stash_for_branch(&env.rt, repo.path(), "other", &env.opts).unwrap();
    assert!(entry.is_some(), "the entry holding the change is kept, so nothing is lost");
}

#[test]
fn leaves_changes_on_an_unborn_branch_alone_when_bringing() {
    let env = Env::new();
    let dir = tempfile::tempdir().unwrap();
    env.git(dir.path(), &["init", "-q", "-b", "main"]);
    fs::write(dir.path().join("x.txt"), "x\n").unwrap();
    let error = switch_branch(&env.rt, dir.path(), "nowhere", ChangesStrategy::Bring, &env.opts);
    assert!(error.is_err(), "there's no branch to switch to");
    assert!(dir.path().join("x.txt").exists(), "and the file is untouched");
}

#[test]
fn creates_branches_and_checks_names() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.write("a.txt", "changed\n");
    create_branch(&env.rt, repo.path(), "feature/one", &env.opts).unwrap();
    assert_eq!(repo.branch().as_deref(), Some("feature/one"));
    assert_eq!(repo.changed(), vec!["a.txt"], "changes stay on the new branch");

    for bad in ["", "  ", "-x", "a..b", "has space", "x[1]", "ends.lock", "feature/one"] {
        assert!(check_branch_name(&env.rt, repo.path(), bad, &env.opts).is_err(), "{bad:?} is refused");
    }
    assert!(check_branch_name(&env.rt, repo.path(), "café/ünïcode", &env.opts).is_ok());
    assert!(create_branch(&env.rt, repo.path(), "-x", &env.opts).is_err());
}

#[test]
fn creates_a_branch_on_an_unborn_repository() {
    let env = Env::new();
    let dir = tempfile::tempdir().unwrap();
    env.git(dir.path(), &["init", "-q", "-b", "main"]);
    create_branch(&env.rt, dir.path(), "start", &env.opts).unwrap();
    let status = get_status(&env.rt, dir.path(), true).unwrap().unwrap();
    assert_eq!(status.current_branch.as_deref(), Some("start"));
}

#[test]
fn publishes_pushes_fetches_and_pulls() {
    let env = Env::new();
    let source = Repo::new(&env);
    let remote = remote_from(&source);
    let mine = Repo::clone_of(&env, &path_of(&remote));
    let theirs = Repo::clone_of(&env, &path_of(&remote));
    let remotes = get_remotes(&env.rt, mine.path(), &env.opts).unwrap();
    assert_eq!(remotes, vec!["origin"]);

    // Publishing a new branch makes it track the remote's.
    mine.git(&["checkout", "-q", "-b", "topic"]);
    assert_eq!(SyncAction::for_status(&mine.status(), &remotes), SyncAction::PublishBranch { remote: "origin".into() });
    push(&env.rt, mine.path(), "origin", "topic", None, &env.opts).unwrap();
    assert_eq!(mine.status().current_upstream_branch.as_deref(), Some("origin/topic"));

    // A commit to push.
    mine.git(&["checkout", "-q", "main"]);
    mine.write("b.txt", "b\n");
    mine.commit_all("Add b");
    assert_eq!(SyncAction::for_status(&mine.status(), &remotes), SyncAction::Push { remote: "origin".into(), ahead: 1 });
    push(&env.rt, mine.path(), "origin", "main", Some("main"), &env.opts).unwrap();
    assert_eq!(SyncAction::for_status(&mine.status(), &remotes), SyncAction::Fetch { remote: "origin".into() });

    // Their clone fetches it, and pulls fast-forward.
    fetch(&env.rt, theirs.path(), "origin", &env.opts).unwrap();
    assert_eq!(
        SyncAction::for_status(&theirs.status(), &remotes),
        SyncAction::Pull { remote: "origin".into(), ahead: 0, behind: 1 }
    );
    pull(&env.rt, theirs.path(), "origin", &env.opts).unwrap();
    assert_eq!(theirs.head("HEAD"), mine.head("HEAD"));

    // Diverged: a pull merges.
    theirs.write("c.txt", "c\n");
    theirs.commit_all("Add c");
    push(&env.rt, theirs.path(), "origin", "main", Some("main"), &env.opts).unwrap();
    mine.write("d.txt", "d\n");
    mine.commit_all("Add d");
    let rejected = push(&env.rt, mine.path(), "origin", "main", Some("main"), &env.opts).unwrap_err();
    assert_eq!(espalier_git::describe_error(&rejected), "The remote has commits you don't have yet. Pull, then push again.");
    pull(&env.rt, mine.path(), "origin", &env.opts).unwrap();
    assert!(mine.path().join("c.txt").exists() && mine.path().join("d.txt").exists());
    assert_eq!(mine.git(&["rev-list", "--parents", "-n", "1", "HEAD"]).split_whitespace().count(), 3, "a merge commit");
    push(&env.rt, mine.path(), "origin", "main", Some("main"), &env.opts).unwrap();

    // Fetching prunes a branch the remote no longer has.
    theirs.git(&["push", "-q", "origin", "--delete", "topic"]);
    fetch(&env.rt, mine.path(), "origin", &env.opts).unwrap();
    assert!(mine.git(&["branch", "-r"]).lines().all(|l| !l.contains("origin/topic")));
}

#[test]
fn a_pull_that_conflicts_says_so_and_loses_nothing() {
    let env = Env::new();
    let source = Repo::new(&env);
    let remote = remote_from(&source);
    let mine = Repo::clone_of(&env, &path_of(&remote));
    let theirs = Repo::clone_of(&env, &path_of(&remote));
    theirs.write("a.txt", "one\nTHEIRS\nthree\n");
    theirs.commit_all("Theirs");
    push(&env.rt, theirs.path(), "origin", "main", Some("main"), &env.opts).unwrap();
    mine.write("a.txt", "one\nMINE\nthree\n");
    mine.commit_all("Mine");
    let mine_head = mine.head("HEAD");

    let error = pull(&env.rt, mine.path(), "origin", &env.opts).unwrap_err();
    assert_eq!(espalier_git::describe_error(&error), "The merge has conflicts. Resolve them, then commit the changes.");
    assert_eq!(mine.head("HEAD"), mine_head, "the commit is untouched");
    assert!(mine.read("a.txt").contains("MINE") && mine.read("a.txt").contains("THEIRS"));
}

#[test]
fn fetching_moves_up_only_branches_that_are_just_behind() {
    let env = Env::new();
    let remote = tempfile::tempdir().unwrap();
    let work = Repo::new(&env);
    for name in ["behind", "diverged", "elsewhere"] {
        work.git(&["branch", name]);
    }
    env.git(work.dir.path(), &["clone", "--bare", work.dir.path().to_str().unwrap(), remote.path().join("r.git").to_str().unwrap()]);
    let remote = remote.path().join("r.git");
    let clone = Repo::clone_of(&env, &remote);
    let side = tempfile::tempdir().unwrap();
    for name in ["behind", "diverged"] {
        clone.git(&["branch", name, &format!("origin/{name}")]);
    }
    clone.git(&["worktree", "add", "-b", "elsewhere", side.path().join("w").to_str().unwrap(), "origin/elsewhere"]);
    clone.git(&["checkout", "diverged"]);
    clone.write("mine.txt", "mine\n");
    clone.commit_all("Mine");
    clone.git(&["checkout", "main"]);
    // Every branch of the remote moves on.
    for name in ["main", "behind", "diverged", "elsewhere"] {
        work.git(&["checkout", name]);
        work.write("new.txt", name);
        work.commit_all("Theirs");
        work.git(&["push", remote.to_str().unwrap(), name]);
    }
    let tip = |name: &str| clone.git(&["rev-parse", name]);
    let before: Vec<String> = ["main", "diverged", "elsewhere"].map(tip).to_vec();
    fetch(&env.rt, clone.dir.path(), "origin", &env.opts).unwrap();
    fast_forward_other_branches(&env.rt, clone.dir.path(), &env.opts).unwrap();
    assert_eq!(tip("behind"), tip("origin/behind"));
    // The current branch, one with its own commit, and one another worktree
    // has checked out stay.
    assert_eq!(["main", "diverged", "elsewhere"].map(tip).to_vec(), before);
    assert_eq!(clone.git(&["status", "--porcelain"]), "");
}

fn head_of(remote: &Path, branch: &str) -> PullRequestHead {
    PullRequestHead { number: 7, owner: "octo".into(), clone_url: remote.to_str().unwrap().into(), branch: branch.into() }
}

#[test]
fn urls_name_the_same_repository_over_https_and_ssh() {
    assert!(urls_match("git@github.com:Octo/Hello.git", "https://GitHub.com/octo/hello"));
    assert!(!urls_match("https://github.com/octo/hello", "https://example.com/octo/hello"));
    assert!(!urls_match("https://github.com/octo/hello", "https://github.com/fork/hello"));
}

#[test]
fn a_pull_request_from_this_repository_is_fetched_once_it_is_needed() {
    let env = Env::new();
    let source = Repo::new(&env);
    let bare = remote_from(&source);
    let repo = Repo::clone_of(&env, bare.path());
    // Pushed after the clone's last fetch.
    source.git(&["push", "-q", bare.path().to_str().unwrap(), "main:refs/heads/topic"]);
    let find = || pull_request_branch(&env.rt, repo.path(), &head_of(bare.path(), "topic"), Some("origin"), &env.opts);
    assert_eq!(find().unwrap(), "refs/remotes/origin/topic");
    // The local branch tracking it is used, whatever its name.
    repo.git(&["branch", "--track", "mine", "origin/topic"]);
    assert_eq!(find().unwrap(), "refs/heads/mine");
    assert_eq!(repo.branch().as_deref(), Some("main"), "nothing is checked out");
}

#[test]
fn a_forks_pull_request_gets_its_own_remote_and_branch() {
    let env = Env::new();
    let source = Repo::new(&env);
    let bare = remote_from(&source);
    let repo = Repo::clone_of(&env, bare.path());
    source.write("b.txt", "fork\n");
    source.commit_all("Fork's");
    // Made from the fork's own main, and a tag has the remote branch's name.
    let fork = remote_from(&source);
    repo.git(&["tag", "espalier-octo/main"]);
    let find = || pull_request_branch(&env.rt, repo.path(), &head_of(fork.path(), "main"), Some("origin"), &env.opts);
    assert_eq!(find().unwrap(), "refs/heads/pr/7");
    assert_eq!(repo.head("refs/heads/pr/7"), source.head("main"));
    assert!(is_fork_remote_marked(&env.rt, repo.path(), "espalier-octo", &env.opts));
    assert!(!is_fork_remote_marked(&env.rt, repo.path(), "origin", &env.opts));
    // Again, it's the same branch and remote.
    assert_eq!(find().unwrap(), "refs/heads/pr/7");
    assert_eq!(remote_urls(&env.rt, repo.path(), &env.opts).unwrap().len(), 2);
    // The remote stays while a branch tracks it or a pull request is open,
    // and the user's own remotes always do.
    repo.git(&["remote", "add", "espalier-mine", "https://example.com/mine.git"]);
    let prune = |open: &[String]| prune_fork_remotes(&env.rt, repo.path(), open, &env.opts).unwrap();
    assert_eq!(prune(&[]), 0);
    repo.git(&["branch", "-D", "pr/7"]);
    assert_eq!(prune(&[head_of(fork.path(), "main").clone_url]), 0);
    assert_eq!(prune(&[]), 1);
    let left: Vec<String> = remote_urls(&env.rt, repo.path(), &env.opts).unwrap().into_iter().map(|(name, _)| name).collect();
    assert_eq!(left, ["origin", "espalier-mine"]);
}

#[test]
fn a_pull_request_whose_branch_is_gone_says_so_and_a_taken_name_is_kept() {
    let env = Env::new();
    let source = Repo::new(&env);
    let bare = remote_from(&source);
    let repo = Repo::clone_of(&env, bare.path());
    let missing = pull_request_branch(&env.rt, repo.path(), &head_of(bare.path(), "gone"), Some("origin"), &env.opts);
    assert!(missing.unwrap_err().to_string().starts_with("Couldn't find the branch gone on origin."));
    // The user's own pr/7 isn't replaced.
    repo.git(&["branch", "pr/7"]);
    let before = repo.head("pr/7");
    source.write("b.txt", "fork\n");
    source.commit_all("Fork's");
    let fork = remote_from(&source);
    assert!(pull_request_branch(&env.rt, repo.path(), &head_of(fork.path(), "main"), Some("origin"), &env.opts).is_err());
    assert_eq!(repo.head("pr/7"), before);
}

#[test]
fn a_pull_requests_changes_start_where_it_left_its_base() {
    let env = Env::new();
    let repo = Repo::new(&env);
    repo.git(&["switch", "-q", "-c", "topic"]);
    repo.write("[a].txt", "topic\n");
    repo.write("a.txt", "one\n2\nthree\n");
    repo.commit_all("Topic");
    repo.git(&["switch", "-q", "main"]);
    repo.write("main.txt", "main\n");
    repo.commit_all("Main moves on");
    let changes = |head: &str, bases: &[&str]| {
        let bases: Vec<String> = bases.iter().map(|b| b.to_string()).collect();
        pull_request_changes(&env.rt, repo.path(), head, &bases, &env.opts).unwrap()
    };
    let range = changes("topic", &["refs/remotes/origin/main", "main"]).unwrap();
    assert_eq!(range.files.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["[a].txt", "a.txt"]);
    let source = DiffSource::Range { base: range.base.clone(), head: range.head.clone(), file: range.files.files[1].clone() };
    let diff = source.load(&env.rt, repo.path(), &env.opts, false).unwrap();
    assert_eq!(diff.lines.iter().filter(|l| l.is_change()).count(), 2);
    assert_eq!(source.texts(&env.rt, repo.path(), 1000).0.as_deref(), Some("one\ntwo\nthree\n"));
    // A commit that isn't here has no changes to show.
    assert_eq!(changes("0123456789012345678901234567890123456789", &["main"]), None);
    assert_eq!(changes("topic", &["refs/heads/nowhere"]), None);
}

#[test]
fn a_new_pull_request_starts_as_githubs_form_does() {
    let env = Env::new();
    let bare = remote_from(&Repo::new(&env));
    let repo = Repo::clone_of(&env, bare.path());
    let base = repo.head("refs/remotes/origin/main");
    let seed = |head: &str| {
        let seed = pull_request_seed(&env.rt, repo.path(), "fix-the_tides", &repo.head(head), Some(&base), &repo.head(head), &env.opts);
        (seed.title, seed.body)
    };
    repo.git(&["switch", "-q", "-c", "topic"]);
    assert_eq!(seed("topic"), ("Fix the tides".into(), String::new()));
    repo.git(&["commit", "-q", "--allow-empty", "-m", "Draw the tide", "-m", "As a chart."]);
    assert_eq!(seed("topic"), ("Draw the tide".into(), "As a chart.".into()));
    repo.git(&["commit", "-q", "--allow-empty", "-m", "Round it"]);
    assert_eq!(seed("topic"), ("Fix the tides".into(), String::new()));
    // The template in .github comes before the one in the root.
    repo.write("Pull_Request_Template.md", "Root\n");
    repo.commit_all("Root template");
    assert_eq!(seed("topic").1, "Root\n");
    fs::create_dir_all(repo.path().join(".github")).unwrap();
    repo.write(".github/pull_request_template.md", "## What changed\n");
    repo.commit_all("Template");
    assert_eq!(seed("topic").1, "## What changed\n");

    repo.git(&["push", "-q", "origin", "topic:feature/a"]);
    repo.git(&["remote", "set-head", "origin", "main"]);
    let names: Vec<String> = branches_on_remote(&env.rt, repo.path(), "origin", &env.opts).unwrap().into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["feature/a", "main"]);
}

#[test]
fn a_linked_branch_is_the_local_one_first() {
    let env = Env::new();
    let source = Repo::new(&env);
    let bare = remote_from(&source);
    source.git(&["push", "-q", bare.path().to_str().unwrap(), "main:fix/a"]);
    let repo = Repo::clone_of(&env, bare.path());
    let find = |name: &str| espalier_git::branch_named(&env.rt, repo.path(), name, &env.opts).unwrap();
    assert_eq!(find("fix/a").as_deref(), Some("refs/remotes/origin/fix/a"));
    // A remote before origin in the alphabet doesn't come before it.
    repo.git(&["remote", "add", "alpha", &bare.path().to_string_lossy()]);
    repo.git(&["fetch", "alpha"]);
    assert_eq!(find("fix/a").as_deref(), Some("refs/remotes/origin/fix/a"));
    repo.git(&["branch", "fix/a", "origin/fix/a"]);
    assert_eq!(find("fix/a").as_deref(), Some("refs/heads/fix/a"));
    // A tag isn't a branch.
    repo.git(&["tag", "v1"]);
    assert_eq!(find("v1"), None);
}

#[test]
fn fetching_follows_the_remotes_default_branch() {
    let env = Env::new();
    let source = Repo::new(&env);
    let remote = tempfile::tempdir().unwrap();
    env.git(remote.path(), &["clone", "-q", "--bare", source.path().to_str().unwrap(), "."]);
    let clone = Repo::clone_of(&env, remote.path());
    env.git(remote.path(), &["branch", "trunk", "main"]);
    env.git(remote.path(), &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
    fetch_and_fast_forward(&env.rt, clone.path(), &["origin".into()], &env.opts).unwrap();
    assert_eq!(clone.git(&["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]).trim(), "origin/trunk");
}

#[test]
fn a_fetch_from_a_remote_with_no_default_branch_succeeds() {
    let env = Env::new();
    let repo = Repo::new(&env);
    let remote = tempfile::tempdir().unwrap();
    env.git(remote.path(), &["init", "-q", "--bare", "-b", "main"]);
    repo.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    fetch_and_fast_forward(&env.rt, repo.path(), &["origin".into()], &env.opts).unwrap();
}
