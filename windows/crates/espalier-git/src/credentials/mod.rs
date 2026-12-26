// Credentials for the git Espalier runs (EspalierCore's Trampoline): each
// run gets a token, and git's credential helper and ssh's askpass are the
// helper program, which asks here. A GitHub server gets the account signed
// in to it, other servers what was saved for them or what the user enters,
// and ssh the passphrases, passwords and answers it needs. Nothing asked
// for or answered is ever logged.

mod server;
pub mod wire;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use url::Url;

use crate::hooks::{failure_matters, HookRun, HookState};
use crate::hooks::{Hidden, Reporting};
use crate::{ExecOptions, GitError, GitRuntime};

#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub username: String,
    pub password: String,
}

/// What only the user can answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Whether to connect to an SSH host seen for the first time.
    Host { host: String, ip: String, key_type: String, fingerprint: String },
    Passphrase { key: String, can_remember: bool },
    Password { user: String },
    /// A server that isn't GitHub.
    Login { endpoint: String, username: Option<String> },
    /// The account for a repository on a GitHub server.
    Account { host: String, repository: PathBuf },
    /// Whether to go on after a hook that failed.
    Hook { name: String, output: String },
}

pub enum Answer {
    Cancelled,
    Connect,
    /// Goes on as if the hook hadn't failed.
    Ignore,
    Secret { secret: String, remembers: bool },
    Login(Login),
}

/// The app's side: where secrets are kept, its accounts, and its windows.
pub trait Keeper: Send + Sync {
    fn secret(&self, key: &str) -> Option<String>;
    fn set_secret(&self, key: &str, user: &str, secret: &str);
    fn delete_secret(&self, key: &str);
    /// The account that `repository` uses on the server `host`, which can
    /// be a repository that isn't there yet.
    fn account(&self, host: &str, repository: &Path) -> Option<Login>;
    /// Whether an account is signed in to `host`.
    fn has_account_on(&self, host: &str) -> bool;
    /// Whether Git Credential Manager signs in to servers that aren't
    /// GitHub.
    fn uses_manager(&self) -> bool;
    /// Asks the user, and waits for the answer.
    fn ask(&self, ask: Ask) -> Answer;
    /// A hook started, wrote something, or ended.
    fn follow(&self, _hook: &HookRun) {}
}

/// GitHub's own published keys, which need no question.
const GITHUB_FINGERPRINTS: [(&str, &str); 3] = [
    ("ED25519", "SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU"),
    ("ECDSA", "SHA256:p2QAMXNIC1TJYWeIOttrVc98/R1BUFWu3/LiyKgUfQM"),
    ("RSA", "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s"),
];

pub struct Host {
    keeper: Box<dyn Keeper>,
    helper: PathBuf,
    pipe: String,
    /// The runs of git going on, by token.
    runs: Mutex<HashMap<String, Arc<Run>>>,
    /// The same by the token their hooks have, which gets no credentials.
    hooks: Mutex<HashMap<String, Arc<Run>>>,
}

/// One run of git.
struct Run {
    runtime: GitRuntime,
    path: PathBuf,
    repository: PathBuf,
    is_background: bool,
    state: Mutex<RunState>,
}

#[derive(Default)]
struct RunState {
    /// A secret to keep once git worked with it: its key, user and value.
    pending: Option<(String, String, String)>,
    /// The saved secret given last, to delete when it's refused.
    given: Option<String>,
    /// The saved secrets already given, by key and the ssh that asked.
    given_to: HashSet<(String, u32)>,
    /// Passphrases entered for signing, which rebases ask for again and
    /// again.
    signing: HashMap<String, String>,
    /// Nothing was given for a server.
    was_refused: bool,
    /// The hook git runs now.
    hook: Option<HookRun>,
    transcript: Arc<Mutex<Vec<u8>>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn random_name() -> std::io::Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The credentials every copy of a runtime uses, once the app sets them.
#[derive(Clone, Default)]
pub(crate) struct Credentials(Arc<Mutex<Option<Arc<Host>>>>);

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Credentials")
    }
}

/// The most entries a run adds to git's configuration: two for the
/// credential helper, the hooks folder, and the file system monitor.
const CONFIGURED: usize = 4;

/// A run's credentials, taken back when it's dropped.
pub(crate) struct Session {
    host: Arc<Host>,
    token: String,
    hook_token: String,
    run: Arc<Run>,
    _hooks: Option<tempfile::TempDir>,
}

impl GitRuntime {
    /// Has git, in this runtime and every copy of it, ask `keeper` for
    /// credentials through `helper`, the espalier-askpass program.
    pub fn set_keeper(&self, keeper: Box<dyn Keeper>, helper: PathBuf) -> std::io::Result<()> {
        let pipe = format!(r"\\.\pipe\espalier-askpass-{}", random_name()?);
        let host = Arc::new(Host { keeper, helper, pipe: pipe.clone(), runs: Mutex::default(), hooks: Mutex::default() });
        server::start(pipe, Arc::downgrade(&host))?;
        *locked(&self.credentials.0) = Some(host);
        Ok(())
    }

    /// Starts a run's credentials, and gives `command` what the helper
    /// needs. Hooks don't get it: git has a folder of scripts that take it
    /// out of the environment first. Without that folder a run whose hooks
    /// would get it has no credentials.
    pub(crate) fn begin_credentials(&self, command: &mut std::process::Command, args: &[&str], path: &Path, options: &ExecOptions) -> Option<Session> {
        let host = locked(&self.credentials.0).clone().filter(|_| !options.uses_own_helpers)?;
        let (token, hook_token) = (random_name().ok()?, random_name().ok()?);
        // What was configured through the environment stays.
        let given = |name: &str| options.env.get(name).cloned().unwrap_or_else(|| std::env::var(name).ok());
        let count: usize = given("GIT_CONFIG_COUNT").and_then(|n| n.parse().ok()).unwrap_or(0);
        let hidden = Hidden {
            restored: ["GIT_CONFIG_COUNT", "GIT_ASKPASS", "SSH_ASKPASS", "SSH_ASKPASS_REQUIRE", "DISPLAY"].map(|name| (name, given(name))).into(),
            removed: (count..count + CONFIGURED).flat_map(|n| [format!("GIT_CONFIG_KEY_{n}"), format!("GIT_CONFIG_VALUE_{n}")]).collect(),
        };
        let hooks = match self.guarded_hooks(args, path, options, &Reporting { helper: &host.helper, pipe: &host.pipe, token: &hook_token }, &hidden) {
            Ok(hooks) => hooks,
            Err(error) => {
                log::error!("The hooks can't be kept from the credentials, so git gets none: {error}");
                return None;
            }
        };
        let run = Arc::new(Run { runtime: self.clone(), path: path.into(), repository: options.signs_in_for.clone().unwrap_or_else(|| path.into()), is_background: options.is_background, state: Mutex::default() });
        locked(&host.runs).insert(token.clone(), run.clone());
        locked(&host.hooks).insert(hook_token.clone(), run.clone());
        let helper = host.helper.to_string_lossy().replace('\\', "/");
        let quoted = helper.replace('\'', r"'\''");
        command
            .env(wire::PIPE_VARIABLE, &host.pipe)
            .env(wire::TOKEN_VARIABLE, &token)
            // An empty helper forgets those of the user's configuration.
            .env(format!("GIT_CONFIG_KEY_{count}"), "credential.helper")
            .env(format!("GIT_CONFIG_VALUE_{count}"), "")
            .env(format!("GIT_CONFIG_KEY_{}", count + 1), "credential.helper")
            .env(format!("GIT_CONFIG_VALUE_{}", count + 1), format!("!'{quoted}' {}", wire::CREDENTIAL_ARGUMENT))
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", &helper)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env("DISPLAY", ".");
        let mut configured = count + 2;
        for (key, value) in hooks.iter().flat_map(|h| &h.configuration) {
            command.env(format!("GIT_CONFIG_KEY_{configured}"), key).env(format!("GIT_CONFIG_VALUE_{configured}"), value);
            configured += 1;
        }
        command.env("GIT_CONFIG_COUNT", configured.to_string());
        Some(Session { host, token, hook_token, run, _hooks: hooks.map(|h| h.folder) })
    }
}

impl Session {
    /// Keeps or forgets the secrets git used, by how it ended. True when
    /// it failed for want of a credential.
    pub(crate) fn finish(self, succeeded: bool, stderr: &str) -> bool {
        let mut state = std::mem::take(&mut *locked(&self.run.state));
        // Dropping the session ends a hook that never did.
        locked(&self.run.state).hook = state.hook.take();
        if succeeded {
            if let Some((key, user, secret)) = state.pending {
                self.host.keeper.set_secret(&key, &user, &secret);
            }
        } else if stderr.contains("incorrect passphrase supplied to decrypt private key") {
            if let Some(key) = state.given {
                self.host.keeper.delete_secret(&key);
            }
        }
        !succeeded && state.was_refused
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        locked(&self.host.runs).remove(&self.token);
        locked(&self.host.hooks).remove(&self.hook_token);
        if let Some(hook) = locked(&self.run.state).hook.take() {
            hook.end(HookState::Failed);
            self.host.keeper.follow(&hook);
        }
    }
}

impl Host {
    /// The answer to a helper's request; None for one without a running
    /// git's token.
    fn answer(&self, fields: &[Vec<u8>]) -> Option<Vec<u8>> {
        let [token, kind, process, question, input] = fields else { return None };
        let (token, kind) = (std::str::from_utf8(token).ok()?, std::str::from_utf8(kind).ok()?);
        let runs = if kind.starts_with("hook-") { &self.hooks } else { &self.runs };
        let run = locked(runs).get(token).cloned()?;
        let question = std::str::from_utf8(question).ok()?;
        match kind {
            wire::ASKPASS => {
                let process = std::str::from_utf8(process).ok()?.parse().unwrap_or(0);
                self.answer_ssh(&run, question, server::asking_ssh(process)).map(String::into_bytes)
            }
            kind if kind.starts_with("hook-") => self.answer_hook(&run, kind, question, input).map(String::into_bytes),
            wire::CREDENTIAL => self.answer_credential(&run, question, &Credential::parse(std::str::from_utf8(input).ok()?)).map(String::into_bytes),
            _ => None,
        }
    }

    fn ask(&self, run: &Run, ask: Ask) -> Answer {
        if run.is_background { Answer::Cancelled } else { self.keeper.ask(ask) }
    }

    // MARK: Hooks

    fn answer_hook(&self, run: &Run, kind: &str, name: &str, input: &[u8]) -> Option<String> {
        if kind == wire::HOOK_STARTED {
            let hook = HookRun::new(&run.path, name, locked(&run.state).transcript.clone());
            locked(&run.state).hook = Some(hook.clone());
            self.keeper.follow(&hook);
            return None;
        }
        let hook = locked(&run.state).hook.clone().filter(|h| h.name == name)?;
        match kind {
            wire::HOOK_WROTE => {
                hook.wrote(input);
                self.keeper.follow(&hook);
                None
            }
            wire::HOOK_STOP => {
                let stops = hook.wait_for_stop();
                if stops {
                    self.keeper.follow(&hook);
                }
                stops.then(|| "stop".into())
            }
            wire::HOOK_ENDED => {
                let ends_well = input == b"0";
                let ignores = !ends_well
                    && failure_matters(name)
                    && matches!(self.ask(run, Ask::Hook { name: name.into(), output: hook.own_output() }), Answer::Ignore);
                hook.end(if ends_well || ignores { HookState::Finished } else { HookState::Failed });
                self.keeper.follow(&hook);
                ignores.then(|| "ignore".into())
            }
            _ => None,
        }
    }

    // MARK: ssh

    fn answer_ssh(&self, run: &Run, prompt: &str, ssh: u32) -> Option<String> {
        if let Some((host, ip, key_type, fingerprint)) = host_prompt(prompt) {
            if host == "github.com" && GITHUB_FINGERPRINTS.contains(&(key_type, fingerprint)) {
                return Some("yes".into());
            }
            if run.is_background {
                return None;
            }
            let ask = Ask::Host { host: host.into(), ip: ip.into(), key_type: key_type.into(), fingerprint: fingerprint.into() };
            return Some(if matches!(self.ask(run, ask), Answer::Connect) { "yes" } else { "no" }.into());
        }
        let between = |start: &str, end: &str| prompt.strip_prefix(start)?.strip_suffix(end).filter(|s| !s.is_empty());
        if let Some(path) = between("Enter passphrase for key '", "': ") {
            let key = key_name(path);
            return self.secret_for(run, key, path, ssh, Ask::Passphrase { key: path.into(), can_remember: false });
        }
        // ssh-keygen, signing a commit or tag.
        if let Some(path) = between("Enter passphrase for \"", "\": ") {
            if let Some(entered) = locked(&run.state).signing.get(path).cloned() {
                return Some(entered);
            }
            let key = key_name(path);
            if let Some(saved) = key.as_deref().and_then(|key| self.keeper.secret(key)) {
                locked(&run.state).given = key;
                return Some(saved);
            }
            let entered = self.secret_for(run, key, path, ssh, Ask::Passphrase { key: path.into(), can_remember: false })?;
            if !entered.is_empty() {
                locked(&run.state).signing.insert(path.into(), entered.clone());
            }
            return Some(entered);
        }
        if let Some(user) = prompt.strip_suffix("'s password: ").filter(|user| user.contains('@')) {
            return self.secret_for(run, Some(format!("SSH user password - {user}")), user, ssh, Ask::Password { user: user.into() });
        }
        None
    }

    /// The secret saved under `key`, once for each ssh: one asking again
    /// was refused it, so it's forgotten and the user is asked.
    fn secret_for(&self, run: &Run, key: Option<String>, user: &str, ssh: u32, ask: Ask) -> Option<String> {
        if let Some((key, saved)) = key.as_ref().and_then(|key| Some((key, self.keeper.secret(key)?))) {
            if locked(&run.state).given_to.insert((key.clone(), ssh)) {
                return Some(saved);
            }
            self.keeper.delete_secret(key);
        }
        if run.is_background {
            return None;
        }
        let ask = match ask {
            Ask::Passphrase { key: path, .. } => Ask::Passphrase { key: path, can_remember: key.is_some() },
            other => other,
        };
        let Answer::Secret { secret, remembers } = self.ask(run, ask) else {
            locked(&run.state).pending = None;
            return Some(String::new());
        };
        locked(&run.state).pending = key.filter(|_| remembers).map(|key| (key, user.into(), secret.clone()));
        Some(secret)
    }

    // MARK: git

    fn answer_credential(&self, run: &Run, action: &str, credential: &Credential) -> Option<String> {
        let url = credential.url()?;
        let is_github = self.is_github(credential, &url);
        match action {
            "get" => {
                let found = if is_github { self.account(run, &url) } else { self.login(run, credential, &url) };
                if found.is_none() {
                    locked(&run.state).was_refused = true;
                }
                found.map(|login| credential.with(&login))
            }
            // An account's token isn't git's to keep or forget.
            _ if is_github => None,
            "store" if self.keeper.uses_manager() => self.run_manager(run, "approve", credential).and(None),
            "erase" if self.keeper.uses_manager() => self.run_manager(run, "reject", credential).and(None),
            "store" => {
                let (username, password) = (credential.get("username")?, credential.get("password")?);
                let endpoint = endpoint_of(&url);
                self.keeper.set_secret(&password_key(&endpoint, username), username, password);
                self.keeper.set_secret(&username_key(&endpoint), username, username);
                None
            }
            "erase" => {
                let username = credential.get("username")?;
                let endpoint = endpoint_of(&url);
                // Only the one refused: another may have been saved since.
                let key = password_key(&endpoint, username);
                if credential.get("password").is_none_or(|p| self.keeper.secret(&key).as_deref() == Some(p)) {
                    self.keeper.delete_secret(&key);
                    self.keeper.delete_secret(&username_key(&endpoint));
                }
                None
            }
            _ => None,
        }
    }

    /// Whether a server is GitHub, so an account is what signs in to it.
    /// A token only ever goes over HTTPS.
    fn is_github(&self, credential: &Credential, url: &Url) -> bool {
        let host = url.host_str().unwrap_or_default();
        if url.scheme() != "https" || host == "gist.github.com" {
            return false;
        }
        if host == "github.com" || host.ends_with(".ghe.com") {
            return true;
        }
        let realms = || credential.0.iter().filter(|(key, _)| key.starts_with("wwwauth[")).map(|(_, value)| value);
        if realms().any(|r| r.contains("realm=\"GitHub\"")) {
            return true;
        }
        let is_other = |r: &String| ["GitLab", "Gitea", "Atlassian Bitbucket"].iter().any(|name| r.contains(&format!("realm=\"{name}\"")));
        !realms().any(is_other) && self.keeper.has_account_on(&host_and_port(url))
    }

    fn account(&self, run: &Run, url: &Url) -> Option<Login> {
        let host = host_and_port(url);
        if let Some(login) = self.keeper.account(&host, &run.repository) {
            return Some(login);
        }
        match self.ask(run, Ask::Account { host, repository: run.repository.clone() }) {
            Answer::Login(login) => Some(login),
            _ => None,
        }
    }

    fn login(&self, run: &Run, credential: &Credential, url: &Url) -> Option<Login> {
        if self.keeper.uses_manager() {
            let filled = Credential::parse(&self.run_manager(run, "fill", credential)?);
            return Some(Login { username: filled.get("username")?.into(), password: filled.get("password")?.into() });
        }
        let endpoint = endpoint_of(url);
        let known = credential.get("username").map(String::from).or_else(|| self.keeper.secret(&username_key(&endpoint)));
        if let Some((username, password)) = known.and_then(|name| Some((self.keeper.secret(&password_key(&endpoint, &name))?, name))).map(|(p, n)| (n, p)) {
            return Some(Login { username, password });
        }
        match self.ask(run, Ask::Login { endpoint, username: credential.get("username").map(Into::into) }) {
            Answer::Login(login) => Some(login),
            _ => None,
        }
    }

    /// Runs `git credential`, with the user's own helpers.
    fn run_manager(&self, run: &Run, action: &str, credential: &Credential) -> Option<String> {
        let mut options = ExecOptions { stdin: Some(credential.text().into_bytes()), uses_own_helpers: true, ..Default::default() };
        options.env.insert("GCM_INTERACTIVE".into(), Some(if run.is_background { "never" } else { "auto" }.into()));
        let place = if run.path.is_dir() { run.path.clone() } else { std::env::temp_dir() };
        run.runtime.git(&["credential", action], &place, "credential", &options).ok().map(|o| o.stdout_text())
    }
}

/// The lines git describes a credential with.
struct Credential(Vec<(String, String)>);

impl Credential {
    fn parse(text: &str) -> Self {
        let mut fields: Vec<(String, String)> = Vec::new();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            // `wwwauth[]` is a list; an empty value starts it over.
            match key.strip_suffix("[]") {
                Some(name) if value.is_empty() => fields.retain(|(k, _)| !k.starts_with(&format!("{name}["))),
                Some(name) => {
                    let count = fields.iter().filter(|(k, _)| k.starts_with(&format!("{name}["))).count();
                    fields.push((format!("{name}[{count}]"), value.into()));
                }
                None => fields.push((key.into(), value.into())),
            }
        }
        Self(fields)
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
    }

    fn url(&self) -> Option<Url> {
        if let Some(url) = self.get("url") {
            return Url::parse(url).ok();
        }
        let mut url = Url::parse(&format!("{}://{}/", self.get("protocol")?, self.get("host")?)).ok()?;
        url.set_path(self.get("path").unwrap_or_default());
        Some(url)
    }

    fn text(&self) -> String {
        self.0
            .iter()
            .map(|(key, value)| match key.split_once('[') {
                Some((name, _)) => format!("{name}[]={value}\n"),
                None => format!("{key}={value}\n"),
            })
            .collect()
    }

    fn with(&self, login: &Login) -> String {
        let mut answer: Vec<(String, String)> = self.0.iter().filter(|(k, _)| ["protocol", "host", "path"].contains(&k.as_str())).cloned().collect();
        answer.push(("username".into(), login.username.clone()));
        answer.push(("password".into(), login.password.clone()));
        // A line break would start another field.
        if answer.iter().any(|(_, v)| v.contains(['\n', '\r', '\0'])) {
            return String::new();
        }
        Self(answer).text()
    }
}

fn host_and_port(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    url.port().map_or_else(|| host.to_string(), |port| format!("{host}:{port}"))
}

/// Where a login is saved and shown: the URL without a user.
fn endpoint_of(url: &Url) -> String {
    let mut url = url.clone();
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.to_string()
}

fn username_key(endpoint: &str) -> String {
    format!("username - {endpoint}")
}

fn password_key(endpoint: &str, username: &str) -> String {
    format!("{endpoint} - {username}")
}

/// Where a key's passphrase is saved: by what's in the file, so another key
/// put in its place doesn't get it. None when it can't be read.
fn key_name(path: &str) -> Option<String> {
    use sha2::Digest;
    let bytes = std::fs::read(windows_path(path)).ok()?;
    let hash: String = sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    Some(format!("SSH key passphrase - {hash}"))
}

/// The bundled ssh writes `C:\Users` as `/c/Users`.
fn windows_path(path: &str) -> PathBuf {
    let mut chars = path.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some('/'), Some(drive), Some('/')) if drive.is_ascii_alphabetic() => PathBuf::from(format!("{drive}:/{}", &path[3..])),
        _ => PathBuf::from(path),
    }
}

/// The host, address, key type and fingerprint of ssh's question about a
/// host it doesn't know. OpenSSH 10 writes `is:`, and no period.
fn host_prompt(prompt: &str) -> Option<(&str, &str, &str, &str)> {
    let rest = prompt.strip_prefix("The authenticity of host '")?;
    let (host, rest) = rest.split_once(" (")?;
    let (ip, rest) = rest.split_once(")' can't be established")?;
    let line = rest.lines().find(|l| l.contains(" key fingerprint is"))?;
    let (key_type, fingerprint) = line.split_once(" key fingerprint is")?;
    let fingerprint = fingerprint.trim_start_matches(':').trim().trim_end_matches('.');
    (!host.is_empty() && !fingerprint.is_empty()).then_some((host, ip, key_type, fingerprint))
}

/// Git's words for a credential nobody gave.
pub(crate) fn unauthenticated(name: &str, exit_code: i32) -> GitError {
    GitError::Failed { name: name.into(), exit_code, stderr: "Authentication failed: user cancelled authentication".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_about_a_host_is_read_from_every_openssh() {
        let old = "The authenticity of host 'git.example (203.0.113.9)' can't be established.\nED25519 key fingerprint is SHA256:abc+/9.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";
        let new = "The authenticity of host '[git.example]:2222 ([203.0.113.9]:2222)' can't be established.\nED25519 key fingerprint is: SHA256:abc\nThis key is not known by any other names.\nAre you sure? ";
        assert_eq!(host_prompt(old), Some(("git.example", "203.0.113.9", "ED25519", "SHA256:abc+/9")));
        assert_eq!(host_prompt(new), Some(("[git.example]:2222", "[203.0.113.9]:2222", "ED25519", "SHA256:abc")));
        assert_eq!(host_prompt("Enter passphrase for key 'x': "), None);
    }

    #[test]
    fn a_request_is_read_once_it_is_all_there() {
        let bytes = wire::encoded(&[b"token", b"", "caf\u{e9}".as_bytes()]);
        for end in 0..bytes.len() {
            assert!(wire::decoded(&bytes[..end]).is_none());
        }
        assert_eq!(wire::decoded(&bytes).unwrap(), [b"token".to_vec(), Vec::new(), "caf\u{e9}".as_bytes().to_vec()]);
    }

    #[test]
    fn msys_paths_are_windows_ones() {
        assert_eq!(windows_path("/c/Users/a/.ssh/id"), PathBuf::from("c:/Users/a/.ssh/id"));
        assert_eq!(windows_path("C:\\keys\\id"), PathBuf::from("C:\\keys\\id"));
        assert_eq!(windows_path("/\u{e9}/x"), PathBuf::from("/\u{e9}/x"));
    }
}
