// Hooks, run by the real git through the helper program.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use espalier_git::{Answer, Ask, ExecOptions, GitError, GitRuntime, HookRun, HookState, Keeper, Login};

#[derive(Default)]
struct Shared {
    asked: Mutex<Vec<Ask>>,
    ignores: Mutex<bool>,
    /// Each hook's name and state, as told.
    told: Mutex<Vec<(String, HookState)>>,
    /// Stops the hook once it wrote this.
    stops_at: Mutex<Option<String>>,
    output: Mutex<String>,
    account: Mutex<Option<Login>>,
}

struct TestKeeper(Arc<Shared>);

impl Keeper for TestKeeper {
    fn secret(&self, _: &str) -> Option<String> {
        None
    }
    fn set_secret(&self, _: &str, _: &str, _: &str) {}
    fn delete_secret(&self, _: &str) {}
    fn account(&self, _: &str, _: &Path) -> Option<Login> {
        self.0.account.lock().unwrap().clone()
    }
    fn has_account_on(&self, _: &str) -> bool {
        self.0.account.lock().unwrap().is_some()
    }
    fn uses_manager(&self) -> bool {
        false
    }
    fn ask(&self, ask: Ask) -> Answer {
        self.0.asked.lock().unwrap().push(ask);
        if *self.0.ignores.lock().unwrap() { Answer::Ignore } else { Answer::Cancelled }
    }
    fn follow(&self, hook: &HookRun) {
        let now = (hook.name.clone(), hook.state());
        let mut told = self.0.told.lock().unwrap();
        if told.last() != Some(&now) {
            told.push(now);
        }
        *self.0.output.lock().unwrap() = hook.output();
        if self.0.stops_at.lock().unwrap().as_ref().is_some_and(|text| hook.output().contains(text)) {
            hook.stop();
        }
    }
}

struct Place {
    runtime: GitRuntime,
    dir: tempfile::TempDir,
    shared: Arc<Shared>,
}

impl Place {
    fn new() -> Self {
        let runtime = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let shared = Arc::new(Shared::default());
        runtime.set_keeper(Box::new(TestKeeper(shared.clone())), env!("CARGO_BIN_EXE_espalier-askpass").into()).unwrap();
        let place = Self { runtime, dir: tempfile::Builder::new().prefix("it's a repo ").tempdir().unwrap(), shared };
        place.git(&["init", "-q", "-b", "main"]).unwrap();
        for (key, value) in [("user.name", "Joe Bloggs"), ("user.email", "joe@example.com"), ("commit.gpgsign", "false")] {
            place.git(&["config", key, value]).unwrap();
        }
        place
    }

    fn path(&self) -> PathBuf {
        self.dir.path().into()
    }

    fn git(&self, args: &[&str]) -> Result<String, GitError> {
        let mut options = ExecOptions::default();
        for (name, value) in [("GIT_CONFIG_NOSYSTEM", "1"), ("GIT_CONFIG_GLOBAL", "NUL")] {
            options.env.insert(name.into(), Some(value.into()));
        }
        self.runtime.git(args, &self.path(), "test", &options).map(|o| o.stdout_text())
    }

    fn hook(&self, name: &str, script: &str) {
        std::fs::write(self.path().join(".git/hooks").join(name), format!("#!/bin/sh\n{script}\n")).unwrap();
    }

    fn commit(&self) -> Result<String, GitError> {
        self.git(&["commit", "-q", "--allow-empty", "-m", "A summary with 'quotes' and * stars"])
    }

    fn commits(&self) -> usize {
        self.git(&["rev-list", "--all"]).unwrap().lines().count()
    }

    fn told(&self) -> Vec<(String, HookState)> {
        self.shared.told.lock().unwrap().clone()
    }
}

#[test]
fn hooks_run_with_their_arguments_and_are_told_of() {
    let place = Place::new();
    place.hook("pre-commit", "echo out; echo err >&2; echo \"$ESPALIER $(git rev-parse --git-path hooks)\"");
    place.hook("commit-msg", "echo 'Added by a hook' >> \"$1\"");
    // One that isn't followed runs all the same.
    place.hook("reference-transaction", "echo \"$1\" >> transactions.txt");
    place.commit().unwrap();
    use HookState::{Finished, Running};
    let expected = [("pre-commit", Running), ("pre-commit", Finished), ("commit-msg", Running), ("commit-msg", Finished)];
    assert_eq!(place.told(), expected.map(|(name, state)| (name.to_string(), state)));
    let output = place.shared.output.lock().unwrap().clone();
    // The hook's own git has the repository's hooks folder.
    assert!(output.starts_with("Running pre-commit hook...\nout\nerr\n1 .git/hooks\npre-commit hook done"), "{output}");
    assert_eq!(place.git(&["log", "-1", "--format=%B"]).unwrap().trim(), "A summary with 'quotes' and * stars\nAdded by a hook");
    assert!(std::fs::read_to_string(place.path().join("transactions.txt")).unwrap().contains("committed"));
}

#[test]
fn a_failing_hook_stops_the_commit_unless_its_ignored() {
    let place = Place::new();
    place.hook("pre-commit", "echo 'Lint failed'; exit 3");
    let Err(GitError::Failed { stderr, .. }) = place.commit() else { panic!("the commit went through") };
    assert!(stderr.contains("Lint failed"), "{stderr}");
    assert_eq!(place.commits(), 0);
    assert_eq!(place.told().last(), Some(&("pre-commit".into(), HookState::Failed)));
    {
        let asked = place.shared.asked.lock().unwrap();
        let [Ask::Hook { name, output }] = asked.as_slice() else { panic!("asked {asked:?}") };
        assert_eq!(name, "pre-commit");
        assert!(output.starts_with("Lint failed\npre-commit hook failed with code 3 after "), "{output}");
    }
    *place.shared.ignores.lock().unwrap() = true;
    place.commit().unwrap();
    assert_eq!(place.commits(), 1);
}

#[test]
fn a_failing_post_hook_asks_nothing() {
    let place = Place::new();
    place.hook("post-commit", "exit 1");
    place.commit().unwrap();
    assert!(place.shared.asked.lock().unwrap().is_empty());
    assert_eq!(place.told().last(), Some(&("post-commit".into(), HookState::Failed)));
}

#[test]
fn a_stopped_hook_ends_with_all_it_started() {
    let place = Place::new();
    place.hook("pre-commit", "echo waiting; sh -c 'ping -n 30 127.0.0.1 > /dev/null; echo late > late.txt'");
    *place.shared.stops_at.lock().unwrap() = Some("waiting".into());
    let started = Instant::now();
    assert!(place.commit().is_err());
    // A hook that went on would hold the commit for 30 s.
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(place.commits(), 0);
    assert!(place.shared.asked.lock().unwrap().is_empty());
    assert_eq!(place.told().last(), Some(&("pre-commit".into(), HookState::Failed)));
}

#[test]
fn pre_push_reads_what_is_pushed_and_can_refuse_it() {
    let place = Place::new();
    place.commit().unwrap();
    place.git(&["init", "-q", "--bare", "remote.git"]).unwrap();
    // Set by core.hooksPath, relative to the repository.
    std::fs::create_dir(place.path().join("my hooks")).unwrap();
    std::fs::write(place.path().join("my hooks/pre-push"), "#!/bin/sh\necho \"$1 $2\"; cat; grep -q refuse remote.git/description && exit 1; exit 0\n").unwrap();
    place.git(&["config", "core.hooksPath", "my hooks"]).unwrap();
    let remote = format!("{}/remote.git", place.path().to_string_lossy().replace('\\', "/"));
    place.git(&["remote", "add", "origin", &remote]).unwrap();
    place.git(&["push", "-q", "origin", "main"]).unwrap();
    let output = place.shared.output.lock().unwrap().clone();
    assert!(output.contains(&format!("origin {remote}\nrefs/heads/main ")), "{output}");
    std::fs::write(place.path().join("remote.git/description"), "refuse").unwrap();
    place.commit().unwrap();
    assert!(place.git(&["push", "-q", "origin", "main"]).is_err());
    assert_eq!(place.git(&["rev-list", "--count", "origin/main"]).unwrap().trim(), "1");
}

/// A hook that writes its environment, and what the helper answers it.
const LEAKS: &str = "{ env; printf 'protocol=https\\nhost=github.com\\n' | \"${SSH_ASKPASS:-$HELPER}\" --credential-helper get; } >> leaked.txt 2>&1; true";

#[test]
fn hooks_have_nothing_to_ask_for_credentials_with() {
    let place = Place::new();
    *place.shared.account.lock().unwrap() = Some(Login { username: "octo".into(), password: "the-secret".into() });
    let fill = ExecOptions { stdin: Some("protocol=https\nhost=github.com\n\n".into()), ..Default::default() };
    let given = place.runtime.git(&["credential", "fill"], &place.path(), "test", &fill).unwrap();
    assert!(given.stdout_text().contains("the-secret"), "git itself gets it");

    // Followed, not followed, and run while nobody is told of hooks.
    let helper = env!("CARGO_BIN_EXE_espalier-askpass").replace('\\', "/");
    let script = format!("HELPER='{helper}'\n{LEAKS}");
    for name in ["pre-commit", "reference-transaction", "post-index-change"] {
        place.hook(name, &script);
    }
    let monitor = place.path().join("monitor.sh");
    std::fs::write(&monitor, format!("#!/bin/sh\n{script}\necho monitored >> leaked.txt\nexit 1\n")).unwrap();
    place.git(&["config", "core.fsmonitor", "./monitor.sh"]).unwrap();
    place.commit().unwrap();
    let background = ExecOptions { is_background: true, ..Default::default() };
    for args in [&["update-ref", "refs/heads/x", "HEAD"][..], &["add", "monitor.sh"], &["status"], &["diff"]] {
        place.runtime.git(args, &place.path(), "test", &background).unwrap();
    }

    let leaked = std::fs::read_to_string(place.path().join("leaked.txt")).unwrap();
    assert!(leaked.contains("monitored") && leaked.contains("ESPALIER=1"));
    for hidden in ["ESPALIER_ASKPASS", "ESPALIER_HOOK_TOKEN", "ESPALIER_HOOK_PIPE", "\\pipe\\espalier", "--credential-helper'", "espalier-hooks-", "the-secret"] {
        // The helper's own complaint names it.
        assert!(!leaked.lines().any(|l| l.contains(hidden) && !l.starts_with('_')), "{hidden}: {}", leaked.lines().find(|l| l.contains(hidden)).unwrap());
    }
}

#[test]
fn a_hook_has_the_users_own_configuration_back() {
    let place = Place::new();
    place.hook("pre-commit", "echo \"[$GIT_CONFIG_COUNT] $(git config --get user.nickname) [$GIT_ASKPASS] [${SSH_ASKPASS-none}]\" > seen.txt");
    let mut options = ExecOptions::default();
    for (name, value) in [("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "user.nickname"), ("GIT_CONFIG_VALUE_0", "it's Joe"), ("GIT_ASKPASS", "mine")] {
        options.env.insert(name.into(), Some(value.into()));
    }
    options.env.insert("SSH_ASKPASS".into(), None);
    place.runtime.git(&["commit", "-q", "--allow-empty", "-m", "x"], &place.path(), "test", &options).unwrap();
    assert_eq!(std::fs::read_to_string(place.path().join("seen.txt")).unwrap().trim(), "[1] it's Joe [mine] [none]");
}

#[test]
fn only_git_lfss_own_hook_keeps_the_credentials() {
    // The shell's `git` is a function here, which writes the environment.
    let run = |hook: &str| {
        let place = Place::new();
        std::fs::write(place.path().join(".git/hooks/post-commit"), hook).unwrap();
        let mut options = ExecOptions::default();
        options.env.insert("BASH_FUNC_git%%".into(), Some("() { env > seen.txt; }".into()));
        place.runtime.git(&["commit", "-q", "--allow-empty", "-m", "x"], &place.path(), "test", &options).unwrap();
        std::fs::read_to_string(place.path().join("seen.txt")).unwrap()
    };
    assert!(run("#!/bin/sh\ncommand -v git-lfs >/dev/null 2>&1 || { echo >&2 \"\\nThis repository is configured for Git LFS but 'git-lfs' was not found on your path. If you no longer wish to use Git LFS, remove this hook by deleting .git/hooks/post-commit.\\n\"; exit 2; }\ngit lfs post-commit \"$@\"\n").contains("ESPALIER_ASKPASS_TOKEN="));
    assert!(!run("#!/bin/sh\ngit lfs post-commit \"$@\"\necho mine\n").contains("ESPALIER_ASKPASS_TOKEN="));
}
