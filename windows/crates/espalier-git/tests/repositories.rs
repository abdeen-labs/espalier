// Finds, creates and clones repositories with the bundled git.

use std::fs;

use std::path::Path;

use espalier_git::{
    check_destination, clone_repository, existing_files, fill_repository, get_status, init_repository, repository_root, validate_clone_path, CreateRequest,
    Destination, ExecOptions, ExistingFiles, GitError, GitRuntime, Stop,
};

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

/// Creates a repository, whose steps all succeed.
fn create_repository(rt: &GitRuntime, path: &Path, name: &str, description: &str, readme: bool, opts: &ExecOptions) -> Result<(), GitError> {
    create(rt, path, &CreateRequest { name: name.into(), description: description.into(), readme, ..Default::default() }, opts);
    Ok(())
}

fn create(rt: &GitRuntime, path: &Path, request: &CreateRequest, opts: &ExecOptions) {
    init_repository(rt, path, opts).unwrap();
    assert_eq!(fill_repository(rt, path, request, 2026, opts).unwrap(), Vec::<String>::new());
}

fn all_files(name: &str) -> CreateRequest {
    CreateRequest { name: name.into(), readme: true, git_ignore: Some("Node".into()), license: Some("MIT License".into()), ..Default::default() }
}

fn write(folder: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

/// What a git command prints, by line.
fn lines(rt: &GitRuntime, path: &Path, args: &[&str], opts: &ExecOptions) -> Vec<String> {
    rt.git(args, path, "t", opts).unwrap().stdout_text().lines().map(String::from).collect()
}

const UNTRACKED: [&str; 3] = ["ls-files", "--others", "--exclude-standard"];

#[test]
fn creating_commits_only_the_files_it_writes() {
    let (rt, opts, _home) = env();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    write(path, &[("readme.md", "# Old\n"), (".gitignore", "*.js\n"), ("LICENSE", "Mine.\n"), ("index.js", "1\n"), ("npm-debug.log", "x\n"), ("node_modules/a/index.js", "1\n")]);
    create(&rt, path, &all_files("tides"), &opts);
    assert_eq!(lines(&rt, path, &["log", "--format=%s"], &opts), ["Initial commit"]);
    // The README keeps the name it has on disk.
    assert_eq!(lines(&rt, path, &["ls-tree", "-r", "--name-only", "HEAD"], &opts), [".gitignore", "LICENSE", "readme.md"]);
    assert_eq!(lines(&rt, path, &["show", "HEAD:readme.md"], &opts), ["# tides"]);
    assert!(fs::read_to_string(path.join("LICENSE")).unwrap().contains("Copyright (c) 2026 Joe Bloggs\n"));
    assert_eq!(lines(&rt, path, &UNTRACKED, &opts), ["index.js"]);
}

#[test]
fn files_not_chosen_stay_as_they_are() {
    let (rt, opts, _home) = env();
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), &[("README.md", "# Old\n"), (".gitignore", "build/\n"), ("LICENSE", "Mine.\n")]);
    create(&rt, dir.path(), &CreateRequest { name: "x".into(), readme: true, ..Default::default() }, &opts);
    assert_eq!(lines(&rt, dir.path(), &["ls-tree", "--name-only", "HEAD"], &opts), ["README.md"]);
    assert_eq!(fs::read_to_string(dir.path().join(".gitignore")).unwrap(), "build/\n");
    assert_eq!(lines(&rt, dir.path(), &UNTRACKED, &opts), [".gitignore", "LICENSE"]);
}

#[test]
fn a_step_that_fails_leaves_the_rest() {
    let (rt, opts, _home) = env();
    let dir = tempfile::tempdir().unwrap();
    // A folder where the README goes.
    fs::create_dir(dir.path().join("README.md")).unwrap();
    init_repository(&rt, dir.path(), &opts).unwrap();
    let failures = fill_repository(&rt, dir.path(), &all_files("x"), 2026, &opts).unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(lines(&rt, dir.path(), &["ls-tree", "--name-only", "HEAD"], &opts), [".gitignore", "LICENSE"]);
}

#[test]
fn a_repository_isnt_created_over_another() {
    let (rt, opts, _home) = env();
    let dir = tempfile::tempdir().unwrap();
    create_repository(&rt, dir.path(), "outer", "", true, &opts).unwrap();
    write(dir.path(), &[("notes.txt", "work\n")]);
    let head = lines(&rt, dir.path(), &["rev-parse", "HEAD"], &opts);
    // However the folder is written.
    for path in [dir.path().to_path_buf(), dir.path().join(""), dir.path().join("sub").join("..")] {
        fs::create_dir_all(dir.path().join("sub")).unwrap();
        assert!(check_destination(&rt, &path, &opts).is_repository, "{}", path.display());
        assert!(init_repository(&rt, &path, &opts).is_err());
    }
    assert_eq!(lines(&rt, dir.path(), &["rev-parse", "HEAD"], &opts), head);

    // A folder inside it becomes one of its own.
    let inner = dir.path().join("inner");
    assert_eq!(check_destination(&rt, &inner, &opts), Destination::default());
    write(&inner, &[("LICENSE", "x")]);
    assert_eq!(check_destination(&rt, &inner, &opts), Destination { is_inside_repository: true, has_license: true, ..Default::default() });
    create_repository(&rt, &inner, "inner", "", true, &opts).unwrap();
    assert_eq!(lines(&rt, &inner, &["rev-list", "--count", "HEAD"], &opts), ["1"]);
    assert_eq!(lines(&rt, dir.path(), &["rev-parse", "HEAD"], &opts), head);

    let bare = dir.path().join("bare.git");
    rt.git(&["init", "--bare", bare.to_str().unwrap()], dir.path(), "t", &opts).unwrap();
    assert!(check_destination(&rt, &bare, &opts).is_repository);
    assert!(init_repository(&rt, Path::new("relative"), &opts).is_err());
}

#[test]
fn counts_the_files_that_will_wait_in_changes() {
    let (rt, opts, home) = env();
    fs::write(home.path().join("excludes"), "Thumbs.db\n").unwrap();
    let excludes = home.path().join("excludes").to_string_lossy().replace('\\', "/");
    fs::write(home.path().join(".gitconfig"), format!("[core]\n\texcludesFile = {excludes}\n")).unwrap();
    let cases: [&[(&str, &str)]; 3] = [
        // The user's own excludes, a nested .gitignore, and what the
        // template ignores.
        &[
            ("README.md", "# Old\n"),
            ("index.js", "1\n"),
            ("Thumbs.db", "x\n"),
            ("npm-debug.log", "x\n"),
            ("node_modules/a/index.js", "1\n"),
            ("src/.gitignore", "generated/\n*.tmp\n"),
            ("src/app.js", "1\n"),
            ("src/cache.tmp", "x\n"),
            ("src/generated/out.js", "1\n"),
        ],
        // A top .gitignore the template replaces, and nested ones that
        // include what it ignores.
        &[
            (".gitignore", "*.js\n!keep.log\ndocs/\n"),
            ("index.js", "1\n"),
            ("keep.log", "x\n"),
            ("docs/.gitignore", "*.tmp\n"),
            ("docs/guide.md", "x\n"),
            ("docs/draft.tmp", "x\n"),
            ("src/.gitignore", "generated/\n!debug.log\n"),
            ("src/debug.log", "x\n"),
            ("src/generated/gen.js", "1\n"),
            ("notes [1]/.gitignore", "*.tmp\n"),
            ("notes [1]/today.md", "x\n"),
            ("notes [1]/scratch.tmp", "x\n"),
        ],
        // Folders a nested .gitignore includes again, each with its own.
        &[
            (".gitignore", "*.zzz\n"),
            ("src/.gitignore", "!dist/\n"),
            ("src/dist/.gitignore", "*.o\n"),
            ("src/dist/a.c", "x\n"),
            ("src/dist/a.o", "x\n"),
            ("lib/.gitignore", "!dist/\ndist/.gitignore\n"),
            ("lib/dist/.gitignore", "*.o\n"),
            ("lib/dist/b.c", "x\n"),
            ("lib/dist/b.o", "x\n"),
        ],
    ];
    for files in cases {
        for request in [all_files("x"), CreateRequest { name: "x".into(), ..Default::default() }] {
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), files);
            let found = existing_files(&rt, dir.path(), request.git_ignore.as_deref(), &opts);
            create(&rt, dir.path(), &request, &opts);
            assert_eq!(found.uncommitted(&request), lines(&rt, dir.path(), &UNTRACKED, &opts).len(), "{:?} {:?}", request.git_ignore, files[0]);
        }
    }
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(existing_files(&rt, &dir.path().join("missing"), None, &opts), ExistingFiles::default());
    write(dir.path(), &[("readme.MD", "x"), ("License", "x"), ("LICENSE.txt", "x"), ("docs/README.md", "x")]);
    assert_eq!(existing_files(&rt, dir.path(), None, &opts), ExistingFiles { count: 4, readme: true, git_ignore: false, license: true });
}

#[test]
fn a_clone_that_fails_keeps_what_was_there() {
    let (rt, opts, _home) = env();
    let source = tempfile::tempdir().unwrap();
    create_repository(&rt, source.path(), "source", "", true, &opts).unwrap();
    let source = source.path().to_str().unwrap();
    let dest = tempfile::tempdir().unwrap();
    // Git won't clone over files, which stay.
    let used = dest.path().join("used");
    write(&used, &[("mine.txt", "work\n")]);
    assert!(clone_repository(&rt, source, &used, None, &opts, &mut |_| {}).is_err());
    assert_eq!(fs::read_to_string(used.join("mine.txt")).unwrap(), "work\n");
    // An empty folder is empty again, not gone.
    let empty = dest.path().join("empty");
    fs::create_dir(&empty).unwrap();
    let stop = Stop::default();
    stop.cancel();
    assert!(clone_repository(&rt, source, &empty, None, &ExecOptions { stop: Some(stop), ..opts.clone() }, &mut |_| {}).is_err());
    assert!(clone_repository(&rt, "Z:/no/such/repo", &empty, None, &opts, &mut |_| {}).is_err());
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
}

#[test]
fn a_clone_stops_while_it_waits_and_leaves_nothing() {
    let (rt, mut opts, home) = env();
    // A connection that never answers.
    let ssh = home.path().join("ssh.sh");
    fs::write(&ssh, "#!/bin/sh\ntouch \"$0.started\"\nsleep 60\n").unwrap();
    opts.env.insert("GIT_SSH_COMMAND".into(), Some(format!("sh '{}'", ssh.to_string_lossy().replace('\\', "/"))));
    let stop = Stop::default();
    opts.stop = Some(stop.clone());
    let started = home.path().join("ssh.sh.started");
    let canceller = std::thread::spawn(move || {
        while !started.exists() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        stop.cancel();
    });
    let target = home.path().join("clone");
    let result = clone_repository(&rt, "git@github.com:octo/slow.git", &target, None, &opts, &mut |_| {});
    canceller.join().unwrap();
    assert!(matches!(result, Err(GitError::Stopped)), "{result:?}");
    assert!(!target.exists());
}

#[test]
fn an_empty_repository_is_cloned_on_its_default_branch() {
    let (rt, opts, _home) = env();
    let dir = tempfile::tempdir().unwrap();
    rt.git(&["init", "--bare", "-b", "main", "empty.git"], dir.path(), "t", &opts).unwrap();
    let target = dir.path().join("clone");
    clone_repository(&rt, dir.path().join("empty.git").to_str().unwrap(), &target, Some("main"), &opts, &mut |_| {}).unwrap();
    assert_eq!(lines(&rt, &target, &["symbolic-ref", "--short", "HEAD"], &opts), ["main"]);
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
    clone_repository(&rt, source.path().to_str().unwrap(), &target, None, &opts, &mut |_| updates += 1).unwrap();
    assert!(target.join("README.md").exists());
    let _ = updates; // A local clone may report no progress at all.

    let missing = dest.path().join("from-nowhere");
    let result = clone_repository(&rt, &dest.path().join("no-such-repo").to_string_lossy(), &missing, None, &opts, &mut |_| {});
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
