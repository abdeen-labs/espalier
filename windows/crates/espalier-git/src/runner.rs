// Ported from GitKit/Core/Dugite.swift and Core/Core.swift: finds the bundled
// git, builds its environment, and runs it.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::credentials::{unauthenticated, Credentials};
use crate::identities::{CommitIdentities, IdentitySource};
use crate::GitError;

/// Overrides the bundled git's folder, as `ESPALIER_GIT_DIR` does on the Mac.
pub const OVERRIDE_VARIABLE: &str = "ESPALIER_GIT_DIR";

/// The bundled git: a dugite-native folder holding `cmd/git.exe`.
#[derive(Clone, Debug)]
pub struct GitRuntime {
    git_dir: PathBuf,
    identities: CommitIdentities,
    pub(crate) credentials: Credentials,
}

impl GitRuntime {
    /// A runtime for the dugite-native folder at `git_dir`.
    pub fn new(git_dir: impl Into<PathBuf>) -> Self {
        Self { git_dir: git_dir.into(), identities: CommitIdentities::default(), credentials: Credentials::default() }
    }

    /// The repositories whose commits get an identity of their own, for
    /// this runtime and every copy of it.
    pub fn set_commit_identities(&self, identities: Vec<(PathBuf, IdentitySource)>) {
        self.identities.set(identities);
    }

    /// Finds the bundled git: `ESPALIER_GIT_DIR` when set, then `git`
    /// beside the executable, then the checkout's `Vendor/git-windows`.
    pub fn locate() -> Result<Self, GitError> {
        if let Some(dir) = std::env::var_os(OVERRIDE_VARIABLE).filter(|v| !v.is_empty()) {
            return Ok(Self::new(dir));
        }
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("git"));
            }
        }
        // A development build: windows/ sits beside Vendor/ in the checkout.
        candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Vendor/git-windows"));
        candidates
            .into_iter()
            .map(Self::new)
            .find(|runtime| runtime.git_executable().is_file())
            .ok_or(GitError::GitNotFound)
    }

    /// The folder git was installed in.
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// `cmd/git.exe`, Git for Windows' launcher.
    pub fn git_executable(&self) -> PathBuf {
        self.git_dir.join("cmd").join("git.exe")
    }

    /// The MSYS2 environment folder the build uses: `ucrt64` in current
    /// builds, `mingw64` in older ones.
    fn msys_env_dir(&self) -> PathBuf {
        let ucrt = self.git_dir.join("ucrt64");
        if ucrt.is_dir() { ucrt } else { self.git_dir.join("mingw64") }
    }

    /// The environment dugite sets for the bundled git, over the process's.
    fn environment(&self, extra: &HashMap<String, Option<String>>) -> Vec<(OsString, Option<OsString>)> {
        let env_dir = self.msys_env_dir();
        let mut vars: Vec<(OsString, Option<OsString>)> = Vec::new();

        let mut path = vec![env_dir.join("bin"), self.git_dir.join("usr").join("bin")];
        if let Some(existing) = std::env::var_os("PATH") {
            path.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(path) {
            vars.push(("PATH".into(), Some(joined)));
        }

        let exec_path = std::env::var_os("GIT_EXEC_PATH")
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| env_dir.join("libexec").join("git-core").into_os_string());
        vars.push(("GIT_EXEC_PATH".into(), Some(exec_path)));
        if std::env::var_os("GIT_CONFIG_SYSTEM").filter(|v| !v.is_empty()).is_none() {
            vars.push(("GIT_CONFIG_SYSTEM".into(), Some(self.git_dir.join("etc").join("gitconfig").into())));
        }
        vars.push((
            "GIT_TEMPLATE_DIR".into(),
            Some(env_dir.join("share").join("git-core").join("templates").into()),
        ));
        // Git never asks on a terminal the app doesn't have.
        vars.push(("GIT_TERMINAL_PROMPT".into(), Some("0".into())));

        // Reading the repository never writes its index, which would look like
        // a change to whoever watches it.
        vars.push(("GIT_OPTIONAL_LOCKS".into(), Some("0".into())));

        for (key, value) in extra {
            vars.push((key.into(), value.as_ref().map(Into::into)));
        }
        vars
    }
}

/// Options for one run of git.
#[derive(Clone, Debug, Default)]
pub struct ExecOptions {
    /// Variables to set; `None` removes one.
    pub env: HashMap<String, Option<String>>,
    /// Written to git's standard input.
    pub stdin: Option<Vec<u8>>,
    /// Exit codes that count as success. Empty means only 0.
    pub success_exit_codes: Vec<i32>,
    /// For work the user didn't ask for: nothing is asked of them.
    pub is_background: bool,
    /// Signs in with the credential helpers of the user's configuration.
    pub uses_own_helpers: bool,
    /// Follows the operation's processes, so it can be stopped.
    pub stop: Option<crate::Stop>,
    /// The repository whose account signs in, when git runs elsewhere: a
    /// clone's folder isn't there yet.
    pub signs_in_for: Option<PathBuf>,
}

/// Standard error with only the last of each line's updates, which end in a
/// carriage return.
fn without_progress(stderr: &[u8]) -> Vec<u8> {
    let last = |line: &[u8]| -> Vec<u8> {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        line.rsplit(|b| *b == b'\r').next().unwrap_or_default().to_vec()
    };
    stderr.split(|b| *b == b'\n').map(last).collect::<Vec<_>>().join(&b'\n')
}

/// What a run of git returned.
#[derive(Clone, Debug)]
pub struct GitOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit_code: i32,
}

impl GitOutput {
    /// Standard output decoded as UTF-8 with replacement characters.
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    /// Standard error decoded as UTF-8 with replacement characters.
    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

impl GitRuntime {
    /// Git with its environment, ready to start. Fails when it would record
    /// an author the repository doesn't have.
    pub(crate) fn command(&self, args: &[&str], cwd: &Path, options: &ExecOptions) -> Result<Command, GitError> {
        let mut command = Command::new(self.git_executable());
        command.args(args).current_dir(cwd);
        for (key, value) in self.environment(&options.env) {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
        if options.is_background {
            command.env("GCM_INTERACTIVE", "never");
        }
        command.envs(self.identities.environment(args, cwd, options)?);
        // Reading a remote's address talks to no one.
        if !args.contains(&"--get-url") {
            command.envs(self.proxy_variable(args, cwd, options));
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window flashes up for each run.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        Ok(command)
    }

    /// Runs git like `git`, handing each line of its standard error to
    /// `on_line` as it's written: progress lines end in a carriage return,
    /// so each update is a line of its own.
    pub fn git_with_progress(
        &self,
        args: &[&str],
        cwd: &Path,
        name: &str,
        options: &ExecOptions,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<GitOutput, GitError> {
        use std::io::Read;
        let stop = options.stop.as_ref();
        if stop.is_some_and(|s| s.is_stopped()) {
            return Err(GitError::Stopped);
        }
        let mut command = self.command(args, cwd, options)?;
        let credentials = self.begin_credentials(&mut command, args, cwd, options);
        let started = std::time::Instant::now();
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|source| GitError::Spawn { name: name.into(), source })?;
        if let Some(stop) = stop {
            stop.started(child.id(), args);
        }
        let mut stdout = child.stdout.take().expect("stdout is piped");
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stdout.read_to_end(&mut bytes);
            bytes
        });
        let mut stderr = child.stderr.take().expect("stderr is piped");
        let mut all = Vec::new();
        let mut line = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let n = stderr.read(&mut buffer).map_err(|source| GitError::Spawn { name: name.into(), source })?;
            if n == 0 {
                break;
            }
            if let Some(stop) = stop {
                stop.heard();
            }
            all.extend_from_slice(&buffer[..n]);
            for &byte in &buffer[..n] {
                if byte == b'\r' || byte == b'\n' {
                    if !line.is_empty() {
                        on_line(&String::from_utf8_lossy(&line));
                        line.clear();
                    }
                } else {
                    line.push(byte);
                }
            }
        }
        if !line.is_empty() {
            on_line(&String::from_utf8_lossy(&line));
        }
        if let Some(stop) = stop {
            stop.ended();
            all = without_progress(&all);
        }
        let status = child.wait().map_err(|source| GitError::Spawn { name: name.into(), source })?;
        let stdout = reader.join().unwrap_or_default();
        let exit_code = status.code().unwrap_or(-1);
        let result = GitOutput { stdout, stderr: all, exit_code };
        let accepted = if options.success_exit_codes.is_empty() { exit_code == 0 } else { options.success_exit_codes.contains(&exit_code) };
        log::info!("{name} ended with {exit_code} in {} ms", started.elapsed().as_millis());
        let was_refused = credentials.is_some_and(|c| c.finish(accepted, &result.stderr_text()));
        if accepted {
            Ok(result)
        } else if stop.is_some_and(|s| s.is_stopped()) {
            Err(GitError::Stopped)
        } else if was_refused {
            Err(unauthenticated(name, exit_code))
        } else {
            Err(GitError::Failed { name: name.into(), exit_code, stderr: result.stderr_text() })
        }
    }

    /// Runs git with `args` in `cwd`, failing when its exit code isn't one
    /// of `options.success_exit_codes`. `name` names the call in errors.
    pub fn git(&self, args: &[&str], cwd: &Path, name: &str, options: &ExecOptions) -> Result<GitOutput, GitError> {
        if let (Some(stop), None) = (&options.stop, &options.stdin) {
            return self.git_with_progress(args, cwd, name, options, &mut |line| stop.said(line));
        }
        let mut command = self.command(args, cwd, options)?;
        let credentials = self.begin_credentials(&mut command, args, cwd, options);
        let started = std::time::Instant::now();
        command
            .stdin(if options.stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|source| GitError::Spawn { name: name.into(), source })?;
        if let Some(input) = &options.stdin {
            let mut stdin = child.stdin.take().expect("stdin is piped");
            let input = input.clone();
            // Written on its own thread so a large input can't deadlock
            // against git filling its output pipes.
            std::thread::spawn(move || {
                let _ = stdin.write_all(&input);
            });
        }
        let output = child.wait_with_output().map_err(|source| GitError::Spawn { name: name.into(), source })?;
        let exit_code = output.status.code().unwrap_or(-1);
        let result = GitOutput { stdout: output.stdout, stderr: output.stderr, exit_code };

        let accepted = if options.success_exit_codes.is_empty() {
            exit_code == 0
        } else {
            options.success_exit_codes.contains(&exit_code)
        };
        // Only the call's name: arguments and output may be private.
        log::info!("{name} ended with {exit_code} in {} ms", started.elapsed().as_millis());
        let was_refused = credentials.is_some_and(|c| c.finish(accepted, &result.stderr_text()));
        if accepted {
            Ok(result)
        } else if was_refused {
            Err(unauthenticated(name, exit_code))
        } else {
            Err(GitError::Failed {
                name: name.into(),
                exit_code,
                stderr: result.stderr_text(),
            })
        }
    }
}
