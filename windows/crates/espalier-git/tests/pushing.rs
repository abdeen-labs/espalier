// Pushes with tags and to several remotes, prunes merged branches, and
// stops what hangs, in throwaway repositories with the bundled git.

use std::path::Path;
use std::time::{Duration, Instant};

use espalier_git::{
    branches_to_prune, prune_branch, pull, push_all, push_remotes, restore_branch, set_push_destination, ExecOptions, GitError, GitRuntime, PushRequest, Stop,
};

struct Repo {
    rt: GitRuntime,
    opts: ExecOptions,
    dir: tempfile::TempDir,
}

impl Repo {
    /// A repository on `main` with one commit, published to `origin`.
    fn published() -> Self {
        let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let dir = tempfile::tempdir().unwrap();
        let mut opts = ExecOptions::default();
        for (key, value) in [
            ("HOME", dir.path().to_str().unwrap()),
            ("GIT_CONFIG_GLOBAL", dir.path().join("gitconfig").to_str().unwrap()),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_AUTHOR_NAME", "Joe Bloggs"),
            ("GIT_AUTHOR_EMAIL", "joe.bloggs@somewhere.com"),
            ("GIT_COMMITTER_NAME", "Joe Bloggs"),
            ("GIT_COMMITTER_EMAIL", "joe.bloggs@somewhere.com"),
        ] {
            opts.env.insert(key.into(), Some(value.into()));
        }
        let repo = Self { rt, opts, dir };
        std::fs::create_dir(repo.path()).unwrap();
        repo.git(&["init", "-q", "-b", "main"]);
        repo.commit("First");
        repo.add_remote("origin");
        repo.git(&["push", "-q", "-u", "origin", "main"]);
        repo
    }
    fn path(&self) -> std::path::PathBuf {
        self.dir.path().join("work")
    }
    fn at(&self, path: &Path, args: &[&str]) -> String {
        self.rt.git(args, path, "test", &self.opts).unwrap().stdout_text().trim().to_string()
    }
    fn git(&self, args: &[&str]) -> String {
        self.at(&self.path(), args)
    }
    fn commit(&self, message: &str) {
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }
    fn add_remote(&self, name: &str) {
        let remote = self.dir.path().join(format!("{name}.git"));
        self.at(self.dir.path(), &["init", "-q", "--bare", "-b", "main", remote.to_str().unwrap()]);
        self.git(&["remote", "add", name, remote.to_str().unwrap()]);
    }
    /// The commits and tags a remote has.
    fn refs_on(&self, name: &str) -> String {
        self.at(&self.dir.path().join(format!("{name}.git")), &["for-each-ref", "--format=%(refname:short) %(objectname)"])
    }
    fn push(&self, request: PushRequest) -> Result<espalier_git::Pushed, GitError> {
        push_all(&self.rt, &self.path(), &request, &self.opts)
    }
    fn main_with(tags: &[&str]) -> PushRequest {
        PushRequest {
            remote: "origin".into(),
            branch: "main".into(),
            remote_branch: Some("main".into()),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            ..Default::default()
        }
    }
}

#[test]
fn a_push_takes_its_tags_along_and_no_others() {
    let repo = Repo::published();
    for tag in ["v1", "main", "private"] {
        repo.git(&["tag", tag]);
    }
    let head = repo.git(&["rev-parse", "refs/heads/main"]);
    // One deleted since, and one that has the branch's name.
    repo.push(Repo::main_with(&["v1", "main", "gone"])).unwrap();
    let tags = repo.at(&repo.dir.path().join("origin.git"), &["for-each-ref", "--format=%(refname) %(objectname)", "refs/tags"]);
    assert_eq!(tags, format!("refs/tags/main {head}\nrefs/tags/v1 {head}"));
}

#[test]
fn a_push_also_goes_to_the_marked_remotes_and_leaves_the_upstream() {
    let repo = Repo::published();
    for name in ["mirror", "Back.Up", "other"] {
        repo.add_remote(name);
    }
    let path = repo.path();
    for name in ["mirror", "Back.Up"] {
        set_push_destination(&repo.rt, &path, name, true, &repo.opts).unwrap();
    }
    repo.git(&["remote", "add", "fork", "nowhere"]);
    repo.git(&["config", "remote.fork.espalierFork", "true"]);
    let remotes = push_remotes(&repo.rt, &path, &repo.opts).unwrap();
    assert_eq!(remotes, [("origin", false), ("Back.Up", true), ("mirror", true), ("other", false)].map(|(n, on)| (n.to_string(), on)));

    repo.commit("Second");
    repo.git(&["tag", "v2"]);
    let pushed = repo.push(Repo::main_with(&["v2"])).unwrap();
    assert!(pushed.others.iter().all(|(_, failure)| failure.is_none()), "{pushed:?}");
    assert_eq!(pushed.others.len(), 2);
    let origin = repo.refs_on("origin");
    assert!(origin.contains("v2"));
    assert_eq!((repo.refs_on("mirror"), repo.refs_on("Back.Up")), (origin.clone(), origin));
    assert_eq!(repo.refs_on("other"), "");
    assert_eq!(repo.git(&["rev-parse", "--abbrev-ref", "main@{upstream}"]), "origin/main");

    set_push_destination(&repo.rt, &path, "mirror", false, &repo.opts).unwrap();
    // Taking the mark off twice is no error; a remote that's gone is.
    set_push_destination(&repo.rt, &path, "mirror", false, &repo.opts).unwrap();
    assert!(set_push_destination(&repo.rt, &path, "gone", true, &repo.opts).is_err());
    assert!(!push_remotes(&repo.rt, &path, &repo.opts).unwrap().contains(&("mirror".into(), true)));
}

#[test]
fn one_remote_that_refuses_leaves_the_push_done() {
    let repo = Repo::published();
    repo.git(&["remote", "add", "broken", repo.dir.path().join("missing.git").to_str().unwrap()]);
    set_push_destination(&repo.rt, &repo.path(), "broken", true, &repo.opts).unwrap();
    repo.commit("Second");
    let pushed = repo.push(Repo::main_with(&[])).unwrap();
    assert!(matches!(&pushed.others[..], [(name, Some(_))] if name == "broken"));
    assert!(repo.refs_on("origin").contains(&repo.git(&["rev-parse", "main"])));
}

#[test]
fn a_forced_push_replaces_only_what_was_seen() {
    let repo = Repo::published();
    let seen = repo.git(&["rev-parse", "main"]);
    repo.git(&["commit", "-q", "--amend", "--allow-empty", "-m", "Mine"]);
    let forced = |lease: &str| PushRequest { force: true, lease: Some(lease.into()), ..Repo::main_with(&[]) };
    let wrong = repo.git(&["rev-parse", "main"]);
    assert!(repo.push(forced(&wrong)).is_err());
    assert!(repo.refs_on("origin").contains(&seen));
    repo.push(forced(&seen)).unwrap();
    assert!(repo.refs_on("origin").contains(&wrong));
    assert!(repo.push(PushRequest { remote_branch: None, ..forced(&wrong) }).is_err());
}

const LATER: i64 = 60 * 60 * 24 * 30;

#[test]
fn prunes_only_merged_branches_whose_upstream_is_gone() {
    let repo = Repo::published();
    let path = repo.path();
    for name in ["merged", "local", "kept", "dev", "ahead", "elsewhere", "rebasing", "moved"] {
        repo.git(&["branch", name]);
    }
    repo.git(&["branch", "-q", "tracks-local", "--track", "local"]);
    for name in ["merged", "kept", "dev", "ahead", "elsewhere", "rebasing", "moved"] {
        repo.git(&["push", "-q", "-u", "origin", name]);
        if name != "kept" {
            repo.git(&["push", "-q", "origin", "--delete", name]);
        }
    }
    repo.git(&["checkout", "-q", "ahead"]);
    repo.commit("Not in main");
    repo.git(&["checkout", "-q", "main"]);
    let tree = repo.dir.path().join("tree");
    repo.git(&["worktree", "add", "-q", tree.to_str().unwrap(), "elsewhere"]);
    // As a rebase stopped in another worktree leaves it.
    let other = repo.dir.path().join("other");
    repo.git(&["worktree", "add", "-q", "--detach", other.to_str().unwrap()]);
    let state = path.join(".git/worktrees/other/rebase-merge");
    std::fs::create_dir(&state).unwrap();
    std::fs::write(state.join("head-name"), "refs/heads/rebasing\n").unwrap();

    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let find = |now| branches_to_prune(&repo.rt, &path, "refs/heads/main", now, &repo.opts).unwrap();
    assert_eq!(find(now).iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["merged", "moved"]);
    // Checked out lately, it stays; a month later it goes.
    repo.git(&["checkout", "-q", "merged"]);
    assert!(!find(now + LATER).iter().any(|b| b.name == "merged"), "it's checked out");
    repo.git(&["checkout", "-q", "main"]);
    assert_eq!(find(now).iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["moved"]);
    let found = find(now + LATER);
    assert_eq!(found.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["merged", "moved"]);

    // One that moved, or was checked out, since is kept.
    repo.git(&["update-ref", "refs/heads/moved", "ahead"]);
    assert!(!prune_branch(&repo.rt, &path, &found[1], &repo.opts).unwrap());
    repo.git(&["checkout", "-q", "merged"]);
    assert!(!prune_branch(&repo.rt, &path, &found[0], &repo.opts).unwrap());
    repo.git(&["checkout", "-q", "main"]);
    assert!(prune_branch(&repo.rt, &path, &found[0], &repo.opts).unwrap());
    let names = repo.git(&["for-each-ref", "--format=%(refname:short)", "refs/heads"]);
    assert!(!names.lines().any(|n| n == "merged") && names.lines().any(|n| n == "moved"));
    assert!(!repo.git(&["config", "--local", "--list"]).contains("branch.merged."));

    restore_branch(&repo.rt, &path, &found[0], &repo.opts).unwrap();
    assert_eq!(repo.git(&["rev-parse", "refs/heads/merged"]), found[0].sha);
    assert!(restore_branch(&repo.rt, &path, &found[0], &repo.opts).is_err(), "it's there");
}

/// Runs `job` against a server that never answers, and stops it.
fn stopped(job: impl FnOnce(&Repo, &ExecOptions) -> Result<(), GitError> + Send) {
    let repo = Repo::published();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    repo.git(&["remote", "set-url", "origin", &format!("http://{}/a.git", server.local_addr().unwrap())]);
    let stop = Stop::default();
    let mut options = repo.opts.clone();
    options.stop = Some(stop.clone());
    let started = Instant::now();
    std::thread::scope(|scope| {
        let job = scope.spawn(|| job(&repo, &options));
        // Git's connection says it has started.
        let _connection = server.accept().unwrap();
        assert!(!stop.is_hanging(), "it only just started");
        assert!(stop.stop());
        assert!(matches!(job.join().unwrap(), Err(GitError::Stopped)));
    });
    assert!(started.elapsed() < Duration::from_secs(60));
    assert!(!stop.stop(), "nothing is left to stop");
}

#[test]
fn stops_a_fetch() {
    stopped(|repo, options| espalier_git::fetch(&repo.rt, &repo.path(), "origin", options));
}

#[test]
fn stops_a_pull_while_it_fetches() {
    stopped(|repo, options| pull(&repo.rt, &repo.path(), "origin", options));
}

#[test]
fn stops_a_push() {
    stopped(|repo, options| push_all(&repo.rt, &repo.path(), &Repo::main_with(&[]), options).map(|_| ()));
}
