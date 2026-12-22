// Reads and writes a global configuration of its own.

use std::fs;

use espalier_git::{config_lock_file, global_config_path, global_settings, is_valid_author_name, set_global_value, ExecOptions, GitRuntime};

fn setup() -> (GitRuntime, ExecOptions, tempfile::TempDir) {
    let rt = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
    let home = tempfile::tempdir().unwrap();
    let mut opts = ExecOptions::default();
    opts.env.insert("HOME".into(), Some(home.path().to_str().unwrap().into()));
    opts.env.insert("GIT_CONFIG_GLOBAL".into(), Some(home.path().join(".gitconfig").to_str().unwrap().into()));
    (rt, opts, home)
}

#[test]
fn values_round_trip_and_replace_duplicates() {
    let (rt, opts, home) = setup();
    fs::write(home.path().join(".gitconfig"), "[user]\n\tname = One\n\tname = Two\n[core]\n\tautocrlf = false\n").unwrap();
    let read = || global_settings(&rt, home.path(), &opts).unwrap();
    assert_eq!((read().name.as_deref(), read().email, read().default_branch.as_str()), (Some("Two"), None, "main"));

    set_global_value(&rt, home.path(), "user.name", "José \"Pepe\" #1", &opts).unwrap();
    set_global_value(&rt, home.path(), "init.defaultBranch", "trunk", &opts).unwrap();
    assert_eq!((read().name.as_deref(), read().default_branch.as_str()), (Some("José \"Pepe\" #1"), "trunk"));
    let file = fs::read_to_string(home.path().join(".gitconfig")).unwrap();
    assert!(file.contains("autocrlf = false") && file.matches("name = ").count() == 1, "{file}");
}

#[test]
fn a_missing_file_reads_as_unset_and_is_made() {
    let (rt, opts, home) = setup();
    assert_eq!(global_settings(&rt, home.path(), &opts).unwrap().name, None);
    set_global_value(&rt, home.path(), "user.email", "joe@example.com", &opts).unwrap();
    assert_eq!(global_settings(&rt, home.path(), &opts).unwrap().email.as_deref(), Some("joe@example.com"));
}

#[test]
fn a_lock_file_is_named_and_the_value_kept() {
    let (rt, opts, home) = setup();
    set_global_value(&rt, home.path(), "user.name", "Joe", &opts).unwrap();
    let lock = home.path().join(".gitconfig.lock");
    fs::write(&lock, "").unwrap();
    let error = set_global_value(&rt, home.path(), "user.name", "Jane", &opts).unwrap_err();
    let named = config_lock_file(&error).expect("the lock file");
    assert_eq!(fs::canonicalize(named).unwrap(), fs::canonicalize(&lock).unwrap());
    assert_eq!(global_settings(&rt, home.path(), &opts).unwrap().name.as_deref(), Some("Joe"));
}

#[test]
fn the_file_git_edits_is_found_without_changing_it() {
    let (rt, opts, home) = setup();
    let file = home.path().join(".gitconfig");
    fs::write(&file, "[user]\n\tname = Joe\n").unwrap();
    let found = global_config_path(&rt, home.path(), &opts).unwrap();
    assert_eq!(fs::canonicalize(found).unwrap(), fs::canonicalize(&file).unwrap());
    assert_eq!(fs::read_to_string(&file).unwrap(), "[user]\n\tname = Joe\n");
}

#[test]
fn names_git_would_empty_are_refused() {
    for (name, valid) in [("Joe", true), ("", true), (" .,:;<>\"\\'", false), ("  ", false), (".j.", true), ("名", true)] {
        assert_eq!(is_valid_author_name(name), valid, "{name:?}");
    }
}
