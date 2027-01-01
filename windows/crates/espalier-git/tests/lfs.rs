// Sets Git LFS up in throwaway repositories, with a global configuration of
// their own: the user's hooks are never lost, and submodules follow what's
// checked out.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use espalier_git::{
    checkout_commit, discard_changes, get_status, initialize_lfs, install_lfs_filters, is_lfs_filter_mismatch, is_using_lfs, switch_branch, ChangesStrategy, ExecOptions,
    GitRuntime, LfsAnswer, LfsOutcome, Trash,
};

const NAMES: [&str; 4] = ["pre-push", "post-checkout", "post-commit", "post-merge"];

struct Home {
    rt: GitRuntime,
    opts: ExecOptions,
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Self {
        let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let dir = tempfile::tempdir().unwrap();
        let mut opts = ExecOptions::default();
        for (key, value) in [
            ("HOME", dir.path().to_str().unwrap()),
            ("GIT_CONFIG_GLOBAL", dir.path().join("config").to_str().unwrap()),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_AUTHOR_NAME", "Joe Bloggs"),
            ("GIT_AUTHOR_EMAIL", "joe.bloggs@somewhere.com"),
            ("GIT_COMMITTER_NAME", "Joe Bloggs"),
            ("GIT_COMMITTER_EMAIL", "joe.bloggs@somewhere.com"),
        ] {
            opts.env.insert(key.into(), Some(value.into()));
        }
        // Submodules of these tests are cloned from folders.
        fs::write(dir.path().join("config"), "[protocol \"file\"]\n\tallow = always\n[core]\n\tautocrlf = false\n").unwrap();
        Self { rt, opts, dir }
    }

    fn git(&self, path: &Path, args: &[&str]) -> String {
        self.rt.git(args, path, "test", &self.opts).unwrap().stdout_text()
    }

    fn repository(&self, name: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        fs::create_dir(&path).unwrap();
        self.git(&path, &["init", "-b", "main"]);
        path
    }

    fn commit(&self, path: &Path, file: &str, text: &str) -> String {
        fs::write(path.join(file), text).unwrap();
        self.git(path, &["add", "-A"]);
        self.git(path, &["commit", "-m", text]);
        self.git(path, &["rev-parse", "HEAD"]).trim().to_string()
    }
}

#[derive(Default)]
struct Bin {
    taken: RefCell<Vec<(PathBuf, String)>>,
    refuses: bool,
}

impl Trash for Bin {
    fn move_to_trash(&self, path: &Path) -> Result<(), String> {
        if self.refuses {
            return Err("refused".into());
        }
        self.taken.borrow_mut().push((path.to_path_buf(), fs::read_to_string(path).unwrap()));
        fs::remove_file(path).map_err(|e| e.to_string())
    }
}

fn hook(path: &Path, name: &str) -> PathBuf {
    path.join(".git\\hooks").join(name)
}

fn write_hook(path: &Path, name: &str, text: &str) {
    fs::create_dir_all(path.join(".git/hooks")).unwrap();
    fs::write(hook(path, name), text).unwrap();
}

#[test]
fn tells_which_repositories_use_lfs() {
    let home = Home::new();
    let path = home.repository("a");
    home.commit(&path, "a.txt", "one");
    assert!(!is_using_lfs(&home.rt, &path, &home.opts));
    fs::write(path.join(".gitattributes"), "*.bin filter=lfs diff=lfs merge=lfs -text\n").unwrap();
    assert!(is_using_lfs(&home.rt, &path, &home.opts));
    // Looking installs nothing.
    assert!(!hook(&path, "pre-push").exists());
}

#[test]
fn installs_hooks_and_does_so_again_without_asking() {
    let home = Home::new();
    let paths = [home.repository("a"), home.repository("b")];
    let bin = Bin::default();
    // An empty hook is nobody's.
    write_hook(&paths[1], "post-merge", " \n");
    for _ in 0..2 {
        assert_eq!(initialize_lfs(&home.rt, &paths, None, &bin, &home.opts).unwrap(), LfsOutcome::Done(vec![]));
    }
    for path in &paths {
        assert!(NAMES.iter().all(|n| fs::read_to_string(hook(path, n)).unwrap().contains(&format!("git lfs {n}"))));
    }
    assert!(bin.taken.borrow().is_empty());
}

#[test]
fn own_hooks_are_asked_about_then_kept_or_moved_away() {
    let home = Home::new();
    let (a, b) = (home.repository("a"), home.repository("b"));
    let paths = [a.clone(), b.clone()];
    write_hook(&a, "pre-push", "#!/bin/sh\necho mine\n");
    let bin = Bin::default();
    let LfsOutcome::AskAboutHooks(asked) = initialize_lfs(&home.rt, &paths, None, &bin, &home.opts).unwrap() else { panic!("not asked") };
    assert_eq!((asked.len(), &asked[0].repository, &asked[0].hooks), (1, &a, &vec![hook(&a, "pre-push")]));
    assert!(!hook(&b, "pre-push").exists());

    let keep = LfsAnswer { asked: asked.clone(), replaces: false };
    assert_eq!(initialize_lfs(&home.rt, &paths, Some(&keep), &bin, &home.opts).unwrap(), LfsOutcome::Done(vec![]));
    assert_eq!(fs::read_to_string(hook(&a, "pre-push")).unwrap(), "#!/bin/sh\necho mine\n");
    assert!(!hook(&a, "post-merge").exists());
    assert!(hook(&b, "pre-push").exists());

    // One written since the question is asked about too.
    write_hook(&a, "post-commit", "#!/bin/sh\necho later\n");
    let replace = LfsAnswer { asked, replaces: true };
    let LfsOutcome::AskAboutHooks(asked) = initialize_lfs(&home.rt, &paths, Some(&replace), &bin, &home.opts).unwrap() else { panic!("not asked") };
    assert_eq!(asked[0].hooks.len(), 2);
    assert!(bin.taken.borrow().is_empty());

    let replace = LfsAnswer { asked, replaces: true };
    assert_eq!(initialize_lfs(&home.rt, &paths, Some(&replace), &bin, &home.opts).unwrap(), LfsOutcome::Done(vec![]));
    assert_eq!(bin.taken.borrow().iter().map(|t| t.1.as_str()).collect::<Vec<_>>(), ["#!/bin/sh\necho mine\n", "#!/bin/sh\necho later\n"]);
    assert!(NAMES.iter().all(|n| fs::read_to_string(hook(&a, n)).unwrap().contains("git lfs")));
}

#[test]
fn a_hook_that_cannot_be_moved_stays() {
    let home = Home::new();
    let path = home.repository("a");
    write_hook(&path, "pre-push", "#!/bin/sh\necho mine\n");
    let bin = Bin { refuses: true, ..Default::default() };
    let LfsOutcome::AskAboutHooks(asked) = initialize_lfs(&home.rt, &[path.clone()], None, &bin, &home.opts).unwrap() else { panic!("not asked") };
    let answer = LfsAnswer { asked, replaces: true };
    let LfsOutcome::Done(failures) = initialize_lfs(&home.rt, &[path.clone()], Some(&answer), &bin, &home.opts).unwrap() else { panic!("asked again") };
    assert_eq!(failures.len(), 1);
    assert_eq!(fs::read_to_string(hook(&path, "pre-push")).unwrap(), "#!/bin/sh\necho mine\n");
    assert!(!hook(&path, "post-merge").exists());
}

#[test]
fn other_filters_are_replaced_only_when_forced() {
    let home = Home::new();
    home.git(home.dir.path(), &["config", "--global", "filter.lfs.smudge", "my-smudge %f"]);
    let error = install_lfs_filters(&home.rt, false, &home.opts).unwrap_err();
    assert!(is_lfs_filter_mismatch(&error), "{error}");
    let smudge = || home.git(home.dir.path(), &["config", "--global", "filter.lfs.smudge"]);
    assert_eq!(smudge().trim(), "my-smudge %f");
    install_lfs_filters(&home.rt, true, &home.opts).unwrap();
    assert!(smudge().contains("git-lfs smudge"));
}

// MARK: Submodules

/// A repository whose `main` has a submodule at `parts [1]` a commit ahead
/// of the branch `before`.
fn with_submodule(home: &Home) -> (PathBuf, String, String) {
    let part = home.repository("part");
    let first = home.commit(&part, "p.txt", "one");
    let whole = home.repository("whole");
    home.commit(&whole, "w.txt", "start");
    home.git(&whole, &["submodule", "add", part.to_str().unwrap(), "parts [1]"]);
    home.git(&whole, &["commit", "-m", "Add the part"]);
    home.git(&whole, &["branch", "before"]);
    let second = home.commit(&part, "p.txt", "two");
    let inside = whole.join("parts [1]");
    home.git(&inside, &["pull"]);
    home.git(&whole, &["commit", "-am", "Move the part"]);
    (whole, first, second)
}

#[test]
fn a_checkout_brings_submodules_along() {
    let home = Home::new();
    let (whole, first, second) = with_submodule(&home);
    let inside = whole.join("parts [1]");
    let head = || home.git(&inside, &["rev-parse", "HEAD"]).trim().to_string();
    assert_eq!(head(), second);
    switch_branch(&home.rt, &whole, "before", ChangesStrategy::Bring, &home.opts).unwrap();
    assert_eq!(head(), first);
    assert!(get_status(&home.rt, &whole, true).unwrap().unwrap().files.is_empty());
    let main = home.git(&whole, &["rev-parse", "main"]).trim().to_string();
    checkout_commit(&home.rt, &whole, &main, &home.opts).unwrap();
    assert_eq!(head(), second);
}

#[test]
fn discarding_a_submodule_checks_its_commit_out_again() {
    let home = Home::new();
    let (whole, first, second) = with_submodule(&home);
    let inside = whole.join("parts [1]");
    home.git(&inside, &["checkout", &first]);
    fs::write(whole.join("w.txt"), "mine").unwrap();
    let files = get_status(&home.rt, &whole, true).unwrap().unwrap().files;
    let part: Vec<_> = files.into_iter().filter(|f| f.path == "parts [1]").collect();
    assert_eq!(part.len(), 1);
    let bin = Bin::default();
    discard_changes(&home.rt, &whole, &part, Some(&bin), false, &home.opts).unwrap();
    assert_eq!(home.git(&inside, &["rev-parse", "HEAD"]).trim(), second);
    assert_eq!(fs::read_to_string(whole.join("w.txt")).unwrap(), "mine");
    assert!(bin.taken.borrow().is_empty());
}
