// Runs the bundled git against throwaway repositories, with a hermetic
// environment: no inherited global config and a fixed author.

use std::fs;
use std::path::Path;

use espalier_git::{get_changed_files, get_commit_diff, get_commits, get_commits_with_file_counts, get_status, AppFileStatusKind, DiffLineKind, ExecOptions, GitRuntime};

fn hermetic(home: &Path) -> ExecOptions {
    let mut options = ExecOptions::default();
    for (k, v) in [
        ("HOME", home.to_str().unwrap()),
        ("GIT_CONFIG_GLOBAL", home.join(".gitconfig").to_str().unwrap()),
        ("GIT_AUTHOR_NAME", "Joe Bloggs"),
        ("GIT_AUTHOR_EMAIL", "joe.bloggs@somewhere.com"),
        ("GIT_COMMITTER_NAME", "Joe Bloggs"),
        ("GIT_COMMITTER_EMAIL", "joe.bloggs@somewhere.com"),
    ] {
        options.env.insert(k.into(), Some(v.into()));
    }
    options
}

fn run(rt: &GitRuntime, dir: &Path, opts: &ExecOptions, args: &[&str]) {
    rt.git(args, dir, "test", opts).unwrap();
}

#[test]
fn reads_status_and_history_of_a_repository() {
    let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let dir = repo.path();
    let opts = hermetic(home.path());

    run(&rt, dir, &opts, &["init", "-b", "main"]);
    // Unborn: a branch, no tip, no history.
    let status = get_status(&rt, dir, true).unwrap().unwrap();
    assert_eq!(status.current_branch.as_deref(), Some("main"));
    assert_eq!(status.current_tip, None);
    assert!(get_commits(&rt, dir, None, Some(10), None, &[]).unwrap().is_empty());

    fs::write(dir.join("a.txt"), "one\n").unwrap();
    fs::write(dir.join("café é.txt"), "x\n").unwrap();
    run(&rt, dir, &opts, &["add", "."]);
    run(&rt, dir, &opts, &["commit", "-m", "First\n\nBody\n\nCo-authored-by: Ann <ann@x.org>"]);
    run(&rt, dir, &opts, &["tag", "v1"]);

    fs::write(dir.join("a.txt"), "two\n").unwrap();
    fs::write(dir.join("new.txt"), "n\n").unwrap();
    run(&rt, dir, &opts, &["mv", "café é.txt", "renamed.txt"]);

    let status = get_status(&rt, dir, true).unwrap().unwrap();
    let kind = |p: &str| status.files.iter().find(|f| f.path == p).map(|f| f.status.kind());
    assert_eq!(kind("a.txt"), Some(AppFileStatusKind::Modified));
    assert_eq!(kind("new.txt"), Some(AppFileStatusKind::Untracked));
    assert_eq!(kind("renamed.txt"), Some(AppFileStatusKind::Renamed));
    let renamed = status.files.iter().find(|f| f.path == "renamed.txt").unwrap();
    assert_eq!(renamed.old_path.as_deref(), Some("café é.txt"));

    let commits = get_commits(&rt, dir, None, Some(10), None, &[]).unwrap();
    assert_eq!(commits.len(), 1);
    let c = &commits[0];
    assert_eq!(c.summary, "First");
    assert_eq!(c.author.name, "Joe Bloggs");
    assert_eq!(c.tags, ["v1"]);
    assert_eq!(c.trailers[0].token, "Co-authored-by");
    assert!(c.parent_shas.is_empty());
}

#[test]
fn a_folder_that_isnt_a_repository_has_no_status() {
    let rt = GitRuntime::locate().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    // GIT_CEILING_DIRECTORIES stops git from finding a repository above.
    let mut opts = hermetic(home.path());
    opts.env.insert("GIT_CEILING_DIRECTORIES".into(), Some(dir.path().parent().unwrap().to_str().unwrap().into()));
    let out = rt.git(&["status"], dir.path(), "test", &ExecOptions { success_exit_codes: vec![128], ..opts }).unwrap();
    assert_eq!(out.exit_code, 128);
}

#[test]
fn reads_a_commits_files_and_a_files_diff() {
    let rt = GitRuntime::locate().unwrap();
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let dir = repo.path();
    let opts = hermetic(home.path());
    run(&rt, dir, &opts, &["init", "-b", "main"]);
    fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    fs::write(dir.join("[x].txt"), "literal\n").unwrap();
    run(&rt, dir, &opts, &["add", "."]);
    run(&rt, dir, &opts, &["commit", "-m", "First"]);
    fs::write(dir.join("a.txt"), "one\nTWO\nthree\nfour\n").unwrap();
    fs::write(dir.join("[x].txt"), "changed\n").unwrap();
    run(&rt, dir, &opts, &["commit", "-am", "Second"]);

    let sha = get_commits(&rt, dir, None, Some(1), None, &[]).unwrap()[0].sha.clone();
    let set = get_changed_files(&rt, dir, &sha).unwrap();
    assert_eq!(set.files.len(), 2);
    assert_eq!((set.lines_added, set.lines_deleted), (3, 2));

    let a = set.files.iter().find(|f| f.path == "a.txt").unwrap();
    let diff = get_commit_diff(&rt, dir, &sha, a).unwrap();
    let adds: Vec<_> = diff.lines.iter().filter(|l| l.kind == DiffLineKind::Add).map(|l| l.text.as_str()).collect();
    assert_eq!(adds, ["TWO", "four"]);

    // A name with pattern characters matches only itself.
    let x = set.files.iter().find(|f| f.path == "[x].txt").unwrap();
    let diff = get_commit_diff(&rt, dir, &sha, x).unwrap();
    assert!(diff.lines.iter().any(|l| l.text == "changed"));
    assert!(!diff.lines.iter().any(|l| l.text == "TWO"));
}

#[test]
fn counts_the_files_each_commit_of_a_line_changed() {
    let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let dir = repo.path();
    let opts = hermetic(home.path());
    let git = |args: &[&str]| run(&rt, dir, &opts, args);

    git(&["init", "-b", "main"]);
    // Settings that would change the counts.
    git(&["config", "log.showRoot", "false"]);
    git(&["config", "log.diffMerges", "off"]);
    for name in ["a.txt", "b.txt"] {
        fs::write(dir.join(name), "one\ntwo\nthree\n").unwrap();
    }
    git(&["add", "."]);
    git(&["commit", "-m", "Root"]);
    git(&["commit", "--allow-empty", "-m", "Empty"]);
    git(&["switch", "-c", "side"]);
    git(&["mv", "a.txt", "moved.txt"]);
    git(&["commit", "-m", "Rename"]);
    fs::write(dir.join("c.txt"), "c\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-m", "Add"]);
    git(&["switch", "main"]);
    git(&["merge", "--no-ff", "-m", "Merge branch 'side'", "side"]);

    let list = |revisions: &[&str], limit, args: &[&str]| -> Vec<(String, usize)> {
        get_commits_with_file_counts(&rt, dir, revisions, limit, args).unwrap().into_iter().map(|(c, files)| (c.summary, files)).collect()
    };
    let rows = |rows: &[(&str, usize)]| rows.iter().map(|(s, n)| (s.to_string(), *n)).collect::<Vec<_>>();
    assert_eq!(list(&["main"], None, &["--first-parent"]), rows(&[("Merge branch 'side'", 2), ("Empty", 0), ("Root", 2)]));
    // What the merge brought in; a rename is one file.
    assert_eq!(list(&["main^2", "^main^1"], None, &["--topo-order"]), rows(&[("Add", 1), ("Rename", 1)]));
    assert_eq!(list(&["main"], Some(1), &["--first-parent"]), rows(&[("Merge branch 'side'", 2)]));
}
