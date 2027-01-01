// Credentials, asked for by the real git and its helper program.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use espalier_git::{Answer, Ask, ExecOptions, GitError, GitRuntime, Keeper, Login};

#[derive(Default)]
struct Shared {
    secrets: Mutex<BTreeMap<String, String>>,
    accounts: Mutex<Vec<(String, Login)>>,
    /// Answers, first to last; without one the user cancels.
    answers: Mutex<Vec<Answer>>,
    asked: Mutex<Vec<Ask>>,
}

struct TestKeeper(Arc<Shared>);

impl Keeper for TestKeeper {
    fn secret(&self, key: &str) -> Option<String> {
        self.0.secrets.lock().unwrap().get(key).cloned()
    }
    fn set_secret(&self, key: &str, _: &str, secret: &str) {
        self.0.secrets.lock().unwrap().insert(key.into(), secret.into());
    }
    fn delete_secret(&self, key: &str) {
        self.0.secrets.lock().unwrap().remove(key);
    }
    fn account(&self, host: &str, _: &Path) -> Option<Login> {
        self.0.accounts.lock().unwrap().iter().find(|(h, _)| h == host).map(|(_, login)| login.clone())
    }
    fn has_account_on(&self, host: &str) -> bool {
        self.0.accounts.lock().unwrap().iter().any(|(h, _)| h == host)
    }
    fn uses_manager(&self) -> bool {
        false
    }
    fn ask(&self, ask: Ask) -> Answer {
        self.0.asked.lock().unwrap().push(ask);
        let mut answers = self.0.answers.lock().unwrap();
        if answers.is_empty() { Answer::Cancelled } else { answers.remove(0) }
    }
}

struct Place {
    runtime: GitRuntime,
    dir: tempfile::TempDir,
    shared: Arc<Shared>,
}

fn login(username: &str, password: &str) -> Login {
    Login { username: username.into(), password: password.into() }
}

impl Place {
    fn new() -> Self {
        let runtime = GitRuntime::locate().expect("run windows/scripts/fetch-git.ps1 first");
        let shared = Arc::new(Shared::default());
        runtime.set_keeper(Box::new(TestKeeper(shared.clone())), env!("CARGO_BIN_EXE_espalier-askpass").into()).unwrap();
        let place = Self { runtime, dir: tempfile::tempdir().unwrap(), shared };
        place.git(&["init", "-q"], &place.options()).unwrap();
        place
    }

    fn path(&self) -> PathBuf {
        self.dir.path().into()
    }

    fn options(&self) -> ExecOptions {
        let mut options = ExecOptions::default();
        for (name, value) in [("GIT_CONFIG_NOSYSTEM", Some("1")), ("GIT_CONFIG_GLOBAL", Some("NUL")), ("SSH_AUTH_SOCK", None)] {
            options.env.insert(name.into(), value.map(Into::into));
        }
        options
    }

    fn git(&self, args: &[&str], options: &ExecOptions) -> Result<String, GitError> {
        self.runtime.git(args, &self.path(), "test", options).map(|o| o.stdout_text())
    }

    fn credential(&self, action: &str, text: &str) -> Result<String, GitError> {
        self.git(&["credential", action], &ExecOptions { stdin: Some(text.into()), ..self.options() })
    }

    /// What the helper answers ssh's question with, asked twice by the same
    /// git when `count` is 2.
    fn ssh(&self, prompt: &str, count: usize, fails: bool, options: &ExecOptions) -> Vec<String> {
        let mut options = options.clone();
        options.env.insert("PROMPT".into(), Some(prompt.into()));
        options.success_exit_codes = vec![0, 1];
        let ask = "\"$SSH_ASKPASS\" \"$PROMPT\"; echo; ".repeat(count);
        let alias = format!("alias.ask=!{ask} exit {}", i32::from(fails));
        // A failure is what forgets a pending secret, so it's a real one.
        if fails {
            options.success_exit_codes = vec![0];
            assert!(self.git(&["-c", &alias, "ask"], &options).is_err());
            return Vec::new();
        }
        self.git(&["-c", &alias, "ask"], &options).unwrap().lines().map(String::from).collect()
    }

    fn asked(&self) -> Vec<Ask> {
        std::mem::take(&mut self.shared.asked.lock().unwrap())
    }

    fn will_answer(&self, answer: Answer) {
        self.shared.answers.lock().unwrap().push(answer);
    }
}

fn secret(secret: &str, remembers: bool) -> Answer {
    Answer::Secret { secret: secret.into(), remembers }
}

#[test]
fn github_gets_its_account_and_only_over_https() {
    let place = Place::new();
    place.shared.accounts.lock().unwrap().extend([
        ("github.com".to_string(), login("octo", "token-1")),
        ("git.corp.example:8443".into(), login("work", "token-2")),
    ]);
    let answer = place.credential("fill", "protocol=https\nhost=github.com\n\n").unwrap();
    assert!(answer.contains("username=octo\n") && answer.contains("password=token-1\n"));
    let answer = place.credential("fill", "protocol=https\nhost=git.corp.example:8443\n\n").unwrap();
    assert!(answer.contains("password=token-2\n"));
    assert_eq!(place.asked(), []);

    // Servers that only look like it, and one that isn't encrypted, are
    // asked about like any other.
    for (protocol, host) in [("http", "github.com"), ("https", "github.com.evil.example"), ("https", "gist.github.com"), ("https", "git.corp.example")] {
        assert!(place.credential("fill", &format!("protocol={protocol}\nhost={host}\n\n")).is_err(), "{host}");
        assert_eq!(place.asked(), [Ask::Login { endpoint: format!("{protocol}://{host}/"), username: None }]);
    }
}

#[test]
fn an_accounts_token_is_never_saved_or_erased_by_git() {
    let place = Place::new();
    place.shared.accounts.lock().unwrap().push(("github.com".into(), login("octo", "token")));
    let described = "protocol=https\nhost=github.com\nusername=octo\npassword=token\n\n";
    place.credential("approve", described).unwrap();
    assert!(place.shared.secrets.lock().unwrap().is_empty());
    place.credential("reject", described).unwrap();
    assert!(place.credential("fill", "protocol=https\nhost=github.com\n\n").unwrap().contains("password=token\n"));
}

#[test]
fn a_github_server_without_an_account_asks_for_one() {
    let place = Place::new();
    let ask = |host: &str| Ask::Account { host: host.into(), repository: place.path() };
    place.will_answer(Answer::Login(login("octo", "token")));
    assert!(place.credential("fill", "protocol=https\nhost=github.com\n\n").unwrap().contains("password=token\n"));
    assert_eq!(place.asked(), [ask("github.com")]);
    // GitHub says who it is when it refuses.
    let refused = "protocol=https\nhost=code.example\nwwwauth[]=Basic realm=\"GitHub\"\n\n";
    let Err(GitError::Failed { stderr, .. }) = place.credential("fill", refused) else { panic!("it was cancelled") };
    assert!(stderr.contains("Authentication failed"), "{stderr}");
    assert_eq!(place.asked(), [ask("code.example")]);
}

/// A server that wants tides:right, and says who asked.
fn server() -> (u16, Arc<Mutex<Vec<bool>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            let Ok(mut connection) = connection else { return };
            let (mut request, mut buffer) = (Vec::new(), [0u8; 1024]);
            while !request.ends_with(b"\r\n\r\n") {
                match connection.read(&mut buffer) {
                    Ok(count) if count > 0 => request.extend_from_slice(&buffer[..count]),
                    _ => break,
                }
            }
            // "tides:right" in Base64.
            let is_right = String::from_utf8_lossy(&request).contains("Basic dGlkZXM6cmlnaHQ=");
            log.lock().unwrap().push(is_right);
            let body = "0123456789012345678901234567890123456789\trefs/heads/main\n";
            let answer = if is_right {
                format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
            } else {
                "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"Gitea\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
            };
            let _ = connection.write_all(answer.as_bytes());
        }
    });
    (port, seen)
}

#[test]
fn a_servers_login_is_kept_once_it_works_and_forgotten_when_refused() {
    let place = Place::new();
    let (port, _) = server();
    let url = format!("http://127.0.0.1:{port}/tides.git");
    let endpoint = format!("http://127.0.0.1:{port}/");
    let list = |options: &ExecOptions| place.git(&["ls-remote", &url], options);
    let ask = Ask::Login { endpoint: endpoint.clone(), username: None };

    // A wrong password isn't kept.
    place.will_answer(Answer::Login(login("tides", "wrong")));
    assert!(list(&place.options()).is_err());
    assert_eq!(place.asked(), [ask.clone()]);
    assert!(place.shared.secrets.lock().unwrap().is_empty());

    place.will_answer(Answer::Login(login("tides", "right")));
    assert!(list(&place.options()).unwrap().contains("refs/heads/main"));
    assert_eq!(place.asked(), [ask.clone()]);

    // Kept, and used in the background too.
    let background = ExecOptions { is_background: true, ..place.options() };
    assert!(list(&background).is_ok());
    assert_eq!(place.asked(), []);

    // One that stopped working is forgotten.
    place.shared.secrets.lock().unwrap().values_mut().filter(|v| *v == "right").for_each(|v| *v = "old".into());
    assert!(list(&background).is_err());
    assert!(place.shared.secrets.lock().unwrap().is_empty());
    let Err(GitError::Failed { stderr, .. }) = list(&background) else { panic!("nothing is saved") };
    assert!(stderr.contains("Authentication failed"), "{stderr}");
    assert_eq!(place.asked(), []);
}

const UNKNOWN: &str = "The authenticity of host 'git.example (203.0.113.9)' can't be established.\nED25519 key fingerprint is SHA256:abc.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";

#[test]
fn an_unknown_ssh_host_is_the_users_to_accept() {
    let place = Place::new();
    let options = place.options();
    place.will_answer(Answer::Connect);
    assert_eq!(place.ssh(UNKNOWN, 1, false, &options), ["yes"]);
    assert_eq!(place.ssh(UNKNOWN, 1, false, &options), ["no"]);
    assert_eq!(place.asked().len(), 2);
    assert_eq!(place.ssh(UNKNOWN, 1, false, &ExecOptions { is_background: true, ..options.clone() }), [""]);

    // GitHub's own key needs no question; another key as GitHub's does.
    let github = UNKNOWN.replace("git.example", "github.com");
    let real = github.replace("SHA256:abc", "SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU");
    assert_eq!(place.ssh(&real, 1, false, &options), ["yes"]);
    assert_eq!(place.asked(), []);
    assert_eq!(place.ssh(&github, 1, false, &options), ["no"]);
    assert_eq!(place.asked().len(), 1);
}

#[test]
fn a_passphrase_is_kept_only_when_asked_to_and_only_once_it_works() {
    let place = Place::new();
    let options = place.options();
    let key = place.path().join("id");
    std::fs::write(&key, "a key").unwrap();
    let prompt = format!("Enter passphrase for key '{}': ", key.display());
    let saved = || place.shared.secrets.lock().unwrap().values().cloned().collect::<Vec<_>>();
    let ask = Ask::Passphrase { key: key.display().to_string(), can_remember: true };

    place.will_answer(secret("tide", false));
    assert_eq!(place.ssh(&prompt, 1, false, &options), ["tide"]);
    assert!(saved().is_empty());
    place.will_answer(secret("wrong", true));
    place.ssh(&prompt, 1, true, &options);
    assert!(saved().is_empty());
    place.will_answer(secret("tide", true));
    place.ssh(&prompt, 1, false, &options);
    assert_eq!(saved(), ["tide"]);
    assert_eq!(place.asked(), [ask.clone(), ask.clone(), ask.clone()]);

    assert_eq!(place.ssh(&prompt, 1, false, &options), ["tide"]);
    assert_eq!(place.asked(), []);
    // Asked again by the same ssh, the saved one was wrong.
    place.will_answer(secret("new", true));
    assert_eq!(place.ssh(&prompt, 2, false, &options), ["tide", "new"]);
    assert_eq!(saved(), ["new"]);
    assert_eq!(place.asked(), [ask]);

    // Another key in its place has a passphrase of its own.
    std::fs::write(&key, "another key").unwrap();
    assert_eq!(place.ssh(&prompt, 1, false, &options), [""]);
    assert_eq!(place.asked().len(), 1);
    // A key that can't be read has nowhere to be kept.
    place.ssh("Enter passphrase for key '/nowhere/id': ", 1, false, &options);
    assert_eq!(place.asked(), [Ask::Passphrase { key: "/nowhere/id".into(), can_remember: false }]);
}

#[test]
fn a_users_password_is_kept_by_user_and_host() {
    let place = Place::new();
    place.will_answer(secret("tide", true));
    assert_eq!(place.ssh("git@one.example's password: ", 1, false, &place.options()), ["tide"]);
    assert_eq!(place.ssh("git@one.example's password: ", 1, false, &place.options()), ["tide"]);
    assert_eq!(place.ssh("git@two.example's password: ", 1, false, &place.options()), [""]);
    assert_eq!(place.asked(), ["git@one.example", "git@two.example"].map(|user| Ask::Password { user: user.into() }));
    // Anything else isn't answered.
    assert_eq!(place.ssh("What is your name? ", 1, false, &place.options()), [""]);
    assert_eq!(place.asked(), []);
}

#[test]
fn a_helper_without_a_running_gits_token_gets_nothing() {
    let place = Place::new();
    place.shared.accounts.lock().unwrap().push(("github.com".into(), login("octo", "token")));
    let ask = "printf 'protocol=https\\nhost=github.com\\n' | \"$SSH_ASKPASS\" --credential-helper get";
    let with_token = place.git(&["-c", &format!("alias.ask=!{ask}"), "ask"], &place.options()).unwrap();
    assert!(with_token.contains("password=token"));
    let ask = ask.replace("\"$SSH", "ESPALIER_ASKPASS_TOKEN=0123 \"$SSH");
    assert_eq!(place.git(&["-c", &format!("alias.ask=!{ask}"), "ask"], &place.options()).unwrap(), "");
}

#[test]
fn signing_with_a_locked_key_asks_for_its_passphrase() {
    let place = Place::new();
    let key = place.path().join("signing");
    let made = std::process::Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "tide", "-C", "test", "-f"]).arg(&key).status();
    if !made.is_ok_and(|s| s.success()) {
        eprintln!("ssh-keygen isn't on this computer");
        return;
    }
    let key = key.display().to_string().replace('\\', "/");
    let commit = |options: &ExecOptions| {
        let signing = format!("user.signingkey={key}");
        place.git(&["-c", "gpg.format=ssh", "-c", &signing, "-c", "user.name=Joe Bloggs", "-c", "user.email=joe@bloggs.com", "commit", "-q", "-S", "--allow-empty", "-m", "Signed"], options)
    };
    assert!(commit(&ExecOptions { is_background: true, ..place.options() }).is_err());
    assert_eq!(place.asked(), []);
    place.will_answer(secret("wrong", true));
    assert!(commit(&place.options()).is_err());
    assert!(place.shared.secrets.lock().unwrap().is_empty());
    place.will_answer(secret("tide", true));
    commit(&place.options()).unwrap();
    assert!(place.git(&["cat-file", "commit", "HEAD"], &place.options()).unwrap().contains("BEGIN SSH SIGNATURE"));
    assert_eq!(place.asked().len(), 2);
    // Kept now, until it's refused.
    commit(&place.options()).unwrap();
    assert_eq!(place.asked(), []);
    place.shared.secrets.lock().unwrap().values_mut().for_each(|v| *v = "old".into());
    assert!(commit(&place.options()).is_err());
    assert!(place.shared.secrets.lock().unwrap().is_empty());
}
