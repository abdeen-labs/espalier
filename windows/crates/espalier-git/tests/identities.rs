// Commits with an account's name and email, in Espalier and, through the
// global configuration's include, in other git apps.

use std::fs;
use std::path::{Path, PathBuf};

use espalier_git::*;

struct Repo {
    rt: GitRuntime,
    opts: ExecOptions,
    home: tempfile::TempDir,
    dir: PathBuf,
}

impl Repo {
    /// A repository with a commit by git's configured author.
    fn new() -> Self {
        let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let home = tempfile::tempdir().unwrap();
        let mut opts = ExecOptions::default();
        let config = home.path().join("gitconfig");
        for (k, v) in [("HOME", home.path()), ("GIT_CONFIG_GLOBAL", &config)] {
            opts.env.insert(k.into(), Some(v.to_str().unwrap().into()));
        }
        fs::write(config, "[user]\n\tname = Config\n\temail = config@x.com\n").unwrap();
        let dir = home.path().join("Repo [1]");
        fs::create_dir(&dir).unwrap();
        let repo = Self { rt, opts, home, dir };
        repo.git(&["init", "-b", "main"]);
        repo.commit("one");
        repo
    }

    fn at(&self, dir: &Path, args: &[&str]) -> String {
        self.rt.git(args, dir, "test", &self.opts).unwrap().stdout_text().trim().to_string()
    }

    fn git(&self, args: &[&str]) -> String {
        self.at(&self.dir, args)
    }

    fn commit(&self, name: &str) {
        fs::write(self.dir.join(name), name).unwrap();
        self.git(&["add", "-A"]);
        self.git(&["commit", "-m", name]);
    }

    fn people(&self, dir: &Path) -> String {
        self.at(dir, &["log", "-1", "--format=%an <%ae> %cn <%ce>"])
    }

    fn config(&self) -> PathBuf {
        self.home.path().join("gitconfig")
    }
}

fn ann() -> IdentitySource {
    IdentitySource::Override { name: "Ann".into(), email: "ann@x.com".into() }
}

#[test]
fn a_repositorys_identity_goes_to_its_worktrees_and_nowhere_else() {
    let repo = Repo::new();
    let (tree, other) = (repo.home.path().join("tree"), repo.home.path().join("other"));
    repo.git(&["worktree", "add", tree.to_str().unwrap()]);
    repo.git(&["clone", ".", other.to_str().unwrap()]);
    // As Windows would write it, in another case.
    repo.rt.clone().set_commit_identities(vec![(repo.dir.to_str().unwrap().to_uppercase().into(), ann())]);
    repo.commit("two");
    assert_eq!(repo.people(&repo.dir), "Ann <ann@x.com> Ann <ann@x.com>");
    assert!(repo.git(&["var", "GIT_AUTHOR_IDENT"]).starts_with("Ann <ann@x.com>"));
    for (dir, person) in [(&tree, "Ann <ann@x.com>"), (&other, "Config <config@x.com>")] {
        repo.at(dir, &["commit", "--allow-empty", "-m", "x"]);
        assert_eq!(repo.people(dir), format!("{person} {person}"));
    }
}

#[test]
fn picking_and_rebasing_keep_who_wrote_each_commit() {
    let repo = Repo::new();
    repo.git(&["switch", "-c", "topic"]);
    repo.commit("topic");
    repo.git(&["switch", "main"]);
    repo.commit("two");
    repo.rt.set_commit_identities(vec![(repo.dir.clone(), ann())]);
    repo.git(&["cherry-pick", "topic"]);
    assert_eq!(repo.people(&repo.dir), "Config <config@x.com> Ann <ann@x.com>");
    repo.git(&["reset", "--hard", "HEAD~"]);
    repo.git(&["switch", "topic"]);
    repo.git(&["rebase", "main"]);
    assert_eq!(repo.people(&repo.dir), "Config <config@x.com> Ann <ann@x.com>");
}

#[test]
fn nothing_is_committed_without_a_usable_identity() {
    let repo = Repo::new();
    let head = repo.git(&["rev-parse", "HEAD"]);
    repo.rt.set_commit_identities(vec![(repo.dir.clone(), IdentitySource::Unavailable("No name.".into()))]);
    fs::write(repo.dir.join("one"), "changed").unwrap();
    for args in [&["commit", "-am", "two"][..], &["-c", "a.b=c", "stash", "push"], &["tag", "-a", "v1", "-m", "v1"], &["merge", "--no-ff", "HEAD"]] {
        let error = repo.rt.git(args, &repo.dir, "test", &repo.opts).unwrap_err();
        assert_eq!(error.to_string(), "No name.");
    }
    // What records no author still runs.
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert!(repo.git(&["status", "--short"]).ends_with("M one"));
    repo.git(&["stash", "list"]);
    repo.git(&["tag", "--list"]);
}

#[test]
fn other_git_apps_get_each_repositorys_identity() {
    let repo = Repo::new();
    let folder = repo.home.path().join("it's \"mine\"".replace('"', "")).join("ids");
    let tree = repo.home.path().join("tree");
    repo.git(&["worktree", "add", tree.to_str().unwrap()]);
    let common = common_git_directory(&repo.rt, &repo.dir, &repo.opts).unwrap();
    assert_eq!(common_git_directory(&repo.rt, &tree, &repo.opts).unwrap(), common);
    let identity = SharedIdentity { id: "a1".into(), name: "A \"B\" \\ C #1".into(), email: "ann@x.com".into() };
    let gone = SharedIdentity { id: "b2".into(), ..identity.clone() };
    write_shared_identities(&folder, &[identity.clone(), gone], &[(common.clone(), "a1".into()), ("C:/no".into(), "none".into())]).unwrap();
    update_shared_include(&repo.rt, &folder, &repo.config(), true, &repo.opts).unwrap();
    let name = |dir: &Path| repo.at(dir, &["config", "user.name"]);
    assert_eq!((name(&repo.dir), name(&tree)), (identity.name.clone(), identity.name.clone()));
    let nested = repo.dir.join("nested");
    fs::create_dir(&nested).unwrap();
    repo.at(&nested, &["init"]);
    assert_eq!(name(&nested), "Config");

    // An account that's gone takes its file with it, and nobody else's.
    fs::write(folder.join("notes.txt"), "mine").unwrap();
    write_shared_identities(&folder, &[identity], &[(common, "a1".into())]).unwrap();
    assert!(!folder.join("account-b2.gitconfig").exists());
    update_shared_include(&repo.rt, &folder, &repo.config(), false, &repo.opts).unwrap();
    remove_shared_identities(&folder).unwrap();
    assert_eq!(name(&repo.dir), "Config");
    let left: Vec<_> = fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["notes.txt"]);
}

#[test]
fn the_include_leaves_the_rest_of_the_configuration_alone() {
    let repo = Repo::new();
    let folder = repo.home.path().join("ids");
    let config = repo.config();
    let update = |adds| update_shared_include(&repo.rt, &folder, &config, adds, &repo.opts);
    // Comments, Windows' line endings, and no line break at the end.
    let original = "# mine\r\n[user]\r\n\tname = Config ; me\r\n[include]\r\n\tpath = other.gitconfig\r\n[alias]\r\n\tst = status";
    fs::write(&config, original).unwrap();
    update(true).unwrap();
    let added = fs::read_to_string(&config).unwrap();
    assert!(added.starts_with(&format!("{original}\r\n[include]\r\n")));
    update(true).unwrap();
    assert_eq!(fs::read_to_string(&config).unwrap(), added);
    // Something written after it: the include goes back to the end.
    fs::write(&config, format!("{added}[user]\r\n\temail = late@x.com\r\n")).unwrap();
    update(true).unwrap();
    let moved = fs::read_to_string(&config).unwrap();
    assert_eq!(moved.matches("repositories.gitconfig").count(), 1);
    assert!(moved.trim_end().ends_with("repositories.gitconfig\""));
    update(false).unwrap();
    let removed = fs::read_to_string(&config).unwrap();
    assert!(removed.starts_with(original) && removed.contains("late@x.com") && !removed.contains("repositories"));

    // Another program holds the file, which stays as it is.
    let lock = config.with_file_name("gitconfig.lock");
    fs::write(&lock, "theirs").unwrap();
    assert!(update(true).unwrap_err().to_string().contains("gitconfig.lock"));
    assert_eq!(fs::read_to_string(&config).unwrap(), removed);
    assert_eq!(fs::read_to_string(&lock).unwrap(), "theirs");
    fs::remove_file(&lock).unwrap();
    // One git can't read isn't touched, and no lock is left.
    fs::write(&config, "[broken").unwrap();
    assert!(update(true).is_err());
    assert_eq!(fs::read_to_string(&config).unwrap(), "[broken");
    assert!(!lock.exists());
    // With none at all, one is made.
    fs::remove_file(&config).unwrap();
    update(true).unwrap();
    assert!(fs::read_to_string(&config).unwrap().starts_with("[include]"));
}
