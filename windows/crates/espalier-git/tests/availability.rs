// What folders are to git, and trusting another user's repository, with a
// global configuration of the test's own.

use std::fs;

use espalier_git::{add_safe_directory, repository_type, ExecOptions, GitRuntime, RepositoryType};

fn setup() -> (GitRuntime, ExecOptions, tempfile::TempDir) {
    let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".gitconfig");
    fs::write(&config, "").unwrap();
    let mut opts = ExecOptions::default();
    opts.env.insert("GIT_CONFIG_GLOBAL".into(), Some(config.to_str().unwrap().into()));
    opts.env.insert("GIT_CONFIG_NOSYSTEM".into(), Some("1".into()));
    (rt, opts, home)
}

#[test]
fn folders_are_told_apart() {
    let (rt, opts, home) = setup();
    let (repo, bare, plain) = (home.path().join("repo"), home.path().join("bare.git"), home.path().join("plain"));
    fs::create_dir_all(repo.join("inside")).unwrap();
    fs::create_dir_all(&bare).unwrap();
    fs::create_dir_all(&plain).unwrap();
    rt.git(&["init"], &repo, "test", &opts).unwrap();
    rt.git(&["init", "--bare"], &bare, "test", &opts).unwrap();
    let kind = |path: &std::path::Path| repository_type(&rt, path, &opts).unwrap();
    assert!(matches!(kind(&repo.join("inside")), RepositoryType::Regular(top) if top.ends_with("repo")));
    assert_eq!(kind(&bare), RepositoryType::Bare);
    assert_eq!(kind(&plain), RepositoryType::Missing);
    assert_eq!(kind(&home.path().join("gone")), RepositoryType::Missing);
}

#[test]
fn another_users_repository_opens_once_trusted() {
    let (rt, mut opts, home) = setup();
    let repo = home.path().join("Übung repo");
    fs::create_dir(&repo).unwrap();
    rt.git(&["init"], &repo, "test", &opts).unwrap();
    opts.env.insert("GIT_TEST_ASSUME_DIFFERENT_OWNER".into(), Some("1".into()));
    let RepositoryType::Unsafe(path) = repository_type(&rt, &repo, &opts).unwrap() else { panic!("it was trusted") };
    add_safe_directory(&rt, home.path(), &path, &opts).unwrap();
    add_safe_directory(&rt, home.path(), &path, &opts).unwrap();
    assert!(matches!(repository_type(&rt, &repo, &opts).unwrap(), RepositoryType::Regular(_)));
    let config = fs::read_to_string(home.path().join(".gitconfig")).unwrap();
    assert_eq!(config.matches("directory =").count(), 1);
}

#[test]
fn an_exception_is_for_one_folder() {
    let (rt, opts, home) = setup();
    for path in ["*", "C:/work/*", "relative"] {
        assert!(add_safe_directory(&rt, home.path(), path, &opts).is_err(), "{path}");
    }
    assert_eq!(fs::read_to_string(home.path().join(".gitconfig")).unwrap(), "");
}
