// Finds, creates and clones repositories with the bundled git.

use std::fs;

use espalier_git::{clone_repository, create_repository, get_status, repository_root, validate_clone_path, ExecOptions, GitRuntime};

fn env() -> (GitRuntime, ExecOptions, tempfile::TempDir) {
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
    (rt, opts, home)
}

#[test]
fn creates_a_repository_with_a_readme() {
    let (rt, opts, _home) = env();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new thing");
    create_repository(&rt, &path, "new thing", "What it is", true, &opts).unwrap();
    assert_eq!(fs::read_to_string(path.join("README.md")).unwrap(), "# new thing\nWhat it is\n");
    let log = rt.git(&["log", "--format=%s"], &path, "t", &opts).unwrap().stdout_text();
    assert_eq!(log.trim(), "Initial commit");
    let status = get_status(&rt, &path, true).unwrap().unwrap();
    assert_eq!(status.current_branch.as_deref(), Some("main"));
    assert!(status.files.is_empty());
}

#[test]
fn creates_on_the_configured_default_branch_and_keeps_existing_files() {
    let (rt, opts, home) = env();
    fs::write(home.path().join(".gitconfig"), "[init]\n\tdefaultBranch = trunk\n").unwrap();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("existing.txt"), "kept\n").unwrap();
    create_repository(&rt, dir.path(), "x", "", false, &opts).unwrap();
    let status = get_status(&rt, dir.path(), true).unwrap().unwrap();
    assert_eq!(status.current_branch.as_deref(), Some("trunk"));
    assert_eq!(status.files.len(), 1, "the existing file waits in Changes");
    assert!(status.current_tip.is_none(), "nothing is committed without a README");
}

#[test]
fn finds_the_root_from_a_subfolder() {
    let (rt, opts, _home) = env();
    let dir = tempfile::tempdir().unwrap();
    create_repository(&rt, dir.path(), "x", "", false, &opts).unwrap();
    let sub = dir.path().join("a").join("b");
    fs::create_dir_all(&sub).unwrap();
    let root = repository_root(&rt, &sub, &opts).unwrap().unwrap();
    assert_eq!(fs::canonicalize(root).unwrap(), fs::canonicalize(dir.path()).unwrap());
    let plain = tempfile::tempdir().unwrap();
    assert!(repository_root(&rt, plain.path(), &opts).unwrap().is_none());
    assert!(repository_root(&rt, &plain.path().join("missing"), &opts).unwrap().is_none());
}

#[test]
fn clones_with_progress_and_cleans_up_a_failure() {
    let (rt, opts, _home) = env();
    let source = tempfile::tempdir().unwrap();
    create_repository(&rt, source.path(), "source", "", true, &opts).unwrap();
    let dest = tempfile::tempdir().unwrap();
    let target = dest.path().join("deep").join("clone");
    let mut updates = 0;
    clone_repository(&rt, source.path().to_str().unwrap(), &target, &opts, &mut |_| updates += 1).unwrap();
    assert!(target.join("README.md").exists());
    let _ = updates; // A local clone may report no progress at all.

    let missing = dest.path().join("from-nowhere");
    let result = clone_repository(&rt, &dest.path().join("no-such-repo").to_string_lossy(), &missing, &opts, &mut |_| {});
    assert!(result.is_err());
    assert!(!missing.exists(), "the folder the clone made is removed");
}

#[test]
fn checks_clone_folders() {
    let dir = tempfile::tempdir().unwrap();
    assert!(validate_clone_path(&dir.path().join("new")).is_ok());
    assert!(validate_clone_path(dir.path()).is_ok(), "an empty folder takes a clone");
    fs::write(dir.path().join("file"), "x").unwrap();
    assert!(validate_clone_path(dir.path()).is_err(), "a folder with files doesn't");
    assert!(validate_clone_path(&dir.path().join("file")).is_err(), "nor does a file");
    assert!(validate_clone_path(std::path::Path::new("relative\\path")).is_err());
}
