// Remotes, the author and .gitignore, against repositories of their own.

use std::fs;
use std::path::{Path, PathBuf};

use espalier_git::{
    add_remote, add_upstream_remote, check_can_fork, convert_to_fork, ignore, read_git_ignore, remote_urls, remove_remote, repository_author, repository_description, save_git_ignore, set_remote_url,
    set_repository_author, update_upstream_remote, ExecOptions, GitRuntime, Ignore, UpstreamRemote,
};

struct Repo {
    rt: GitRuntime,
    opts: ExecOptions,
    path: PathBuf,
    _home: tempfile::TempDir,
}

impl Repo {
    fn new() -> Self {
        let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".gitconfig");
        fs::write(&config, "[user]\n\tname = Global Name\n\temail = global@example.com\n").unwrap();
        let mut opts = ExecOptions::default();
        opts.env.insert("GIT_CONFIG_GLOBAL".into(), Some(config.to_str().unwrap().into()));
        opts.env.insert("GIT_CONFIG_NOSYSTEM".into(), Some("1".into()));
        let path = home.path().join("repo");
        fs::create_dir(&path).unwrap();
        let repo = Repo { rt, opts, path, _home: home };
        repo.git(&["init", "-b", "main"]);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        self.rt.git(args, &self.path, "test", &self.opts).unwrap().stdout_text().trim_end().to_string()
    }

    fn write(&self, name: &str, text: &str) {
        let file = self.path.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn ignore_file(&self) -> PathBuf {
        self.path.join(".gitignore")
    }

    fn ignore(&self, what: Ignore, tracked: &[&str]) -> Vec<String> {
        ignore(&self.rt, &self.path, &what, &tracked.iter().map(|t| t.to_string()).collect::<Vec<_>>(), &self.opts).unwrap()
    }

    fn is_ignored(&self, path: &str) -> bool {
        let mut opts = self.opts.clone();
        opts.success_exit_codes = vec![0, 1];
        self.rt.git(&["check-ignore", "-q", "--", path], &self.path, "test", &opts).unwrap().exit_code == 0
    }
}

#[test]
fn remotes_are_added_changed_and_removed() {
    let r = Repo::new();
    let urls = || remote_urls(&r.rt, &r.path, &r.opts).unwrap();
    add_remote(&r.rt, &r.path, " origin ", " https://example.com/a.git ", &r.opts).unwrap();
    add_remote(&r.rt, &r.path, "team/docs", "https://example.com/b.git", &r.opts).unwrap();
    assert_eq!(urls(), [("origin".to_string(), "https://example.com/a.git".to_string()), ("team/docs".into(), "https://example.com/b.git".into())]);

    let error = add_remote(&r.rt, &r.path, "origin", "https://example.com/c.git", &r.opts).unwrap_err();
    assert!(error.to_string().contains("already has a remote named origin"));
    assert!(add_remote(&r.rt, &r.path, "other", "  ", &r.opts).is_err());
    assert!(add_remote(&r.rt, &r.path, "bad name", "https://example.com", &r.opts).is_err());

    set_remote_url(&r.rt, &r.path, "origin", "https://example.com/moved.git", &r.opts).unwrap();
    assert!(set_remote_url(&r.rt, &r.path, "origin", " ", &r.opts).is_err());
    assert!(set_remote_url(&r.rt, &r.path, "gone", "https://example.com", &r.opts).is_err());
    assert_eq!(urls()[0].1, "https://example.com/moved.git");
}

#[test]
fn removing_a_remote_keeps_local_branches_and_commits() {
    let r = Repo::new();
    r.git(&["commit", "--allow-empty", "-m", "one"]);
    add_remote(&r.rt, &r.path, "origin", "https://example.com/a.git", &r.opts).unwrap();
    r.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    r.git(&["branch", "--set-upstream-to=origin/main"]);
    remove_remote(&r.rt, &r.path, "origin", &r.opts).unwrap();
    assert_eq!(r.git(&["for-each-ref", "--format=%(refname) %(upstream)"]), "refs/heads/main");
    assert!(remove_remote(&r.rt, &r.path, "origin", &r.opts).unwrap_err().to_string().contains("no longer in this repository"));
}

#[test]
fn an_option_like_remote_name_is_a_name() {
    let r = Repo::new();
    assert!(add_remote(&r.rt, &r.path, "--mirror=push", "https://example.com/a.git", &r.opts).is_err());
    assert!(remote_urls(&r.rt, &r.path, &r.opts).unwrap().is_empty());
}

#[test]
fn a_local_author_is_set_and_taken_away() {
    let r = Repo::new();
    let read = || repository_author(&r.rt, &r.path, &r.opts).unwrap();
    let loaded = read();
    assert!(!loaded.is_local());
    assert_eq!(loaded.local_values(), ("Global Name".into(), "global@example.com".into()));

    set_repository_author(&r.rt, &r.path, Some(("Work Name", "work@example.com")), &loaded, &r.opts).unwrap();
    assert_eq!(r.git(&["config", "user.email"]), "work@example.com");
    let local = read();
    assert_eq!(local.local_values(), ("Work Name".into(), "work@example.com".into()));

    set_repository_author(&r.rt, &r.path, None, &local, &r.opts).unwrap();
    assert!(!read().is_local());
    // Taken away already: nothing to do.
    set_repository_author(&r.rt, &r.path, None, &local, &r.opts).unwrap();
    assert_eq!(r.git(&["config", "--global", "user.name"]), "Global Name");
}

#[test]
fn an_unusable_author_changes_nothing() {
    let r = Repo::new();
    let loaded = repository_author(&r.rt, &r.path, &r.opts).unwrap();
    for author in [(" ", "a@example.com"), ("Name", " "), ("...", "a@example.com")] {
        assert!(set_repository_author(&r.rt, &r.path, Some(author), &loaded, &r.opts).is_err());
    }
    assert_eq!(repository_author(&r.rt, &r.path, &r.opts).unwrap(), loaded);
}

#[test]
fn half_a_local_author_leaves_the_other_field_empty() {
    let r = Repo::new();
    r.git(&["config", "user.name", "Only Name"]);
    let author = repository_author(&r.rt, &r.path, &r.opts).unwrap();
    assert_eq!(author.local_values(), ("Only Name".into(), String::new()));
}

#[test]
fn git_ignore_is_written_and_deleted() {
    let r = Repo::new();
    let save = |text: &str| save_git_ignore(&r.rt, &r.path, text, &r.opts).unwrap();
    assert_eq!(read_git_ignore(&r.path).unwrap(), None);
    save("");
    assert!(!r.ignore_file().exists());
    save("build/\n*.log");
    assert_eq!(fs::read_to_string(r.ignore_file()).unwrap(), "build/\n*.log\n");
    save("");
    assert!(!r.ignore_file().exists());
}

#[test]
fn line_endings_follow_the_configuration() {
    let r = Repo::new();
    let save = |text: &str| {
        save_git_ignore(&r.rt, &r.path, text, &r.opts).unwrap();
        fs::read_to_string(r.ignore_file()).unwrap()
    };
    r.git(&["config", "core.autocrlf", "true"]);
    r.git(&["config", "core.safecrlf", "false"]);
    assert_eq!(save("a\nb"), "a\nb\r\n");
    r.git(&["config", "core.safecrlf", "true"]);
    assert_eq!(save("a\nb\r\nc\rd"), "a\r\nb\r\nc\r\nd\r\n");
    r.git(&["config", "core.autocrlf", "input"]);
    assert_eq!(save("a"), "a\n");
}

#[test]
fn ignoring_appends_after_what_is_there() {
    let r = Repo::new();
    r.write(".gitignore", "build/");
    r.ignore(Ignore::Patterns(vec!["*.log".into()]), &[]);
    assert_eq!(fs::read_to_string(r.ignore_file()).unwrap(), "build/\n*.log\n");
    r.ignore(Ignore::Files(vec![]), &[]);
    assert_eq!(fs::read_to_string(r.ignore_file()).unwrap(), "build/\n*.log\n");
}

#[test]
fn special_names_are_ignored_as_names() {
    let r = Repo::new();
    for name in ["#notes", "!keep", "a[1].txt", "dir/é b.txt"] {
        r.write(name, "x");
        r.ignore(Ignore::Files(vec![name.into()]), &[]);
        assert!(r.is_ignored(name), "{name}");
    }
    r.write("a1.txt", "x");
    assert!(!r.is_ignored("a1.txt"));
    let line_break = ignore(&r.rt, &r.path, &Ignore::Files(vec!["a\nb".into()]), &[], &r.opts);
    assert!(line_break.is_err());
}

#[test]
fn tracked_files_a_rule_matches_are_named() {
    let r = Repo::new();
    r.write("a.log", "x");
    r.write("b.txt", "x");
    r.git(&["add", "."]);
    r.git(&["commit", "-m", "one"]);
    assert_eq!(r.ignore(Ignore::Patterns(vec!["*.log".into()]), &["a.log", "b.txt"]), ["a.log"]);
    assert!(r.ignore(Ignore::Patterns(vec!["*.tmp".into()]), &["b.txt"]).is_empty());
}

#[test]
fn a_file_that_is_not_utf8_keeps_its_bytes() {
    let r = Repo::new();
    let bytes = b"caf\xe9/\n";
    fs::write(r.ignore_file(), bytes).unwrap();
    assert!(read_git_ignore(&r.path).is_err());
    assert!(ignore(&r.rt, &r.path, &Ignore::Patterns(vec!["*.log".into()]), &[], &r.opts).is_err());
    assert_eq!(fs::read(r.ignore_file()).unwrap(), bytes);
}

#[test]
fn a_linked_git_ignore_is_left_alone() {
    let r = Repo::new();
    let target = r.path.join("elsewhere");
    fs::write(&target, "keep\n").unwrap();
    // Making links needs developer mode or an administrator.
    if std::os::windows::fs::symlink_file(&target, r.ignore_file()).is_err() {
        eprintln!("skipped: this account can't make symbolic links");
        return;
    }
    assert!(read_git_ignore(&r.path).is_err());
    assert!(save_git_ignore(&r.rt, &r.path, "x", &r.opts).is_err());
    assert!(save_git_ignore(&r.rt, &r.path, "", &r.opts).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "keep\n");
}

#[test]
fn the_placeholder_description_is_empty() {
    let r = Repo::new();
    let read = |path: &Path| repository_description(&r.rt, path, &r.opts);
    r.write(".git/description", "Unnamed repository; edit this file 'description' to name the repository.\n");
    assert_eq!(read(&r.path), "");
    r.write(".git/description", "Tides and winds\n");
    assert_eq!(read(&r.path), "Tides and winds");
}

const OURS: &str = "https://github.com/me/harbor.git";
const THEIRS: &str = "https://github.com/harbor-labs/harbor.git";

fn remotes(r: &Repo) -> Vec<(String, String)> {
    let mut remotes = remote_urls(&r.rt, &r.path, &r.opts).unwrap();
    remotes.sort();
    remotes
}

fn both() -> Vec<(String, String)> {
    vec![("origin".into(), OURS.into()), ("upstream".into(), THEIRS.into())]
}

#[test]
fn forking_points_origin_at_the_fork_and_keeps_the_original() {
    let r = Repo::new();
    assert_eq!(convert_to_fork(&r.rt, &r.path, OURS, &r.opts).unwrap(), None);
    assert!(remotes(&r).is_empty());
    r.git(&["remote", "add", "origin", THEIRS]);
    assert_eq!(convert_to_fork(&r.rt, &r.path, OURS, &r.opts).unwrap(), None);
    assert_eq!(remotes(&r), both());
}

#[test]
fn forking_with_only_an_upstream_makes_it_origin() {
    let r = Repo::new();
    r.git(&["remote", "add", "upstream", THEIRS]);
    assert_eq!(convert_to_fork(&r.rt, &r.path, OURS, &r.opts).unwrap(), None);
    assert_eq!(remotes(&r), both());

    // An origin without a URL would be in the way.
    let r = Repo::new();
    r.git(&["remote", "add", "upstream", THEIRS]);
    r.git(&["config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"]);
    assert!(check_can_fork(&r.rt, &r.path, &r.opts).is_err());
    assert!(convert_to_fork(&r.rt, &r.path, OURS, &r.opts).is_err());
    assert_eq!(remotes(&r), vec![("upstream".to_string(), THEIRS.to_string())]);
}

#[test]
fn an_upstream_elsewhere_is_left_for_the_user() {
    let other = "https://github.com/other/harbor.git";
    let r = Repo::new();
    r.git(&["remote", "add", "origin", THEIRS]);
    r.git(&["remote", "add", "upstream", other]);
    assert_eq!(convert_to_fork(&r.rt, &r.path, OURS, &r.opts).unwrap().as_deref(), Some(other));
    assert_eq!(add_upstream_remote(&r.rt, &r.path, THEIRS, &r.opts).unwrap(), UpstreamRemote::Elsewhere(other.into()));
    update_upstream_remote(&r.rt, &r.path, THEIRS, &r.opts).unwrap();
    assert_eq!(remotes(&r), both());
    // The same repository in ssh's form is its parent too.
    r.git(&["remote", "set-url", "upstream", "git@github.com:harbor-labs/harbor.git"]);
    assert_eq!(add_upstream_remote(&r.rt, &r.path, THEIRS, &r.opts).unwrap(), UpstreamRemote::Matches);
    r.git(&["remote", "remove", "upstream"]);
    assert_eq!(add_upstream_remote(&r.rt, &r.path, THEIRS, &r.opts).unwrap(), UpstreamRemote::Added);
    assert_eq!(remotes(&r), both());
}
