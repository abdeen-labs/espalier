// The hooks of the git Espalier runs (GitKit/Hooks): git gets a hooks
// folder of its own, whose scripts run the repository's hooks through the
// helper program. It tells Espalier when a hook starts and ends and what it
// writes, stops it when asked to, and lets the user ignore its failure.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use crate::credentials::wire;
use crate::{ExecOptions, GitRuntime};

/// The most of a run's output that's kept, from its end.
const LONGEST_OUTPUT: usize = 200_000;

/// Hooks whose failure changes nothing the user asked for.
const FAILURES_IGNORED: [&str; 6] = ["post-applypatch", "post-commit", "post-checkout", "post-merge", "pre-auto-gc", "post-rewrite"];

/// The hooks followed while a git command runs.
fn followed(command: &str) -> &'static [&'static str] {
    match command {
        "commit" => &["pre-commit", "prepare-commit-msg", "commit-msg", "post-commit", "post-rewrite", "pre-auto-gc"],
        "cherry-pick" | "revert" => &["pre-commit", "prepare-commit-msg", "commit-msg", "post-commit", "pre-auto-gc"],
        "merge" => &["pre-merge-commit", "prepare-commit-msg", "commit-msg", "post-merge", "pre-auto-gc"],
        "pull" => &["pre-merge-commit", "prepare-commit-msg", "commit-msg", "post-merge", "pre-rebase", "pre-commit", "post-rewrite"],
        "push" => &["pre-push"],
        "rebase" => &["pre-rebase", "post-checkout", "prepare-commit-msg", "post-commit", "post-rewrite"],
        _ => &[],
    }
}

/// The git command in a run's arguments, after git's own options.
fn command_in<'a>(args: &[&'a str]) -> Option<&'a str> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "-c" | "-C" => drop(args.next()),
            option if option.starts_with('-') => {}
            command => return Some(command),
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookState {
    Running,
    Finished,
    Failed,
}

#[derive(Default)]
struct Progress {
    state: Option<HookState>,
    is_stopped: bool,
    /// What this hook wrote.
    output: Vec<u8>,
}

#[derive(Default)]
struct Shared {
    progress: Mutex<Progress>,
    changed: Condvar,
}

/// A hook git ran or is running.
#[derive(Clone)]
pub struct HookRun {
    pub repository: PathBuf,
    pub name: String,
    shared: Arc<Shared>,
    /// What every hook of the same git wrote.
    transcript: Arc<Mutex<Vec<u8>>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn append(output: &Mutex<Vec<u8>>, bytes: &[u8]) {
    let mut output = locked(output);
    output.extend_from_slice(bytes);
    let extra = output.len().saturating_sub(LONGEST_OUTPUT);
    output.drain(..extra);
}

impl HookRun {
    pub(crate) fn new(repository: &Path, name: &str, transcript: Arc<Mutex<Vec<u8>>>) -> Self {
        let hook = Self { repository: repository.into(), name: name.into(), shared: Arc::default(), transcript };
        locked(&hook.shared.progress).state = Some(HookState::Running);
        append(&hook.transcript, format!("Running {name} hook...\n").as_bytes());
        hook
    }

    pub fn state(&self) -> HookState {
        locked(&self.shared.progress).state.unwrap_or(HookState::Running)
    }

    /// What the hooks of this git have written so far.
    pub fn output(&self) -> String {
        String::from_utf8_lossy(&locked(&self.transcript)).replace("\r\n", "\n")
    }

    /// Stops the hook, which fails what git was doing.
    pub fn stop(&self) {
        let mut progress = locked(&self.shared.progress);
        if progress.state == Some(HookState::Running) {
            (progress.state, progress.is_stopped) = (Some(HookState::Failed), true);
            self.shared.changed.notify_all();
        }
    }

    pub(crate) fn wrote(&self, bytes: &[u8]) {
        append(&self.transcript, bytes);
        locked(&self.shared.progress).output.extend_from_slice(bytes);
    }

    /// What the hook alone wrote.
    pub(crate) fn own_output(&self) -> String {
        String::from_utf8_lossy(&locked(&self.shared.progress).output).replace("\r\n", "\n")
    }

    /// Ends the hook. A stopped one stays as it is.
    pub(crate) fn end(&self, state: HookState) {
        let mut progress = locked(&self.shared.progress);
        if progress.state == Some(HookState::Running) {
            progress.state = Some(state);
            self.shared.changed.notify_all();
        }
    }

    /// Waits for the hook to end; true when it's to be stopped.
    pub(crate) fn wait_for_stop(&self) -> bool {
        let mut progress = locked(&self.shared.progress);
        while progress.state == Some(HookState::Running) {
            progress = self.shared.changed.wait(progress).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        progress.is_stopped
    }
}

/// Whether the user is asked about a hook's failure.
pub(crate) fn failure_matters(name: &str) -> bool {
    !FAILURES_IGNORED.contains(&name)
}

fn shell_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Commands that run no hooks: they change no ref and don't write the index.
const WITHOUT_HOOKS: [&str; 18] = [
    "cat-file", "check-attr", "check-ignore", "check-ref-format", "config", "credential", "diff-tree", "for-each-ref", "log", "ls-remote", "ls-tree", "merge-base", "merge-tree",
    "rev-list", "rev-parse", "show", "show-ref", "var",
];

/// What of the environment hooks mustn't have, or have as it was before
/// Espalier's own went in.
pub(crate) struct Hidden {
    pub restored: Vec<(&'static str, Option<String>)>,
    pub removed: Vec<String>,
}

impl Hidden {
    /// The lines of a script that hide it from what the script runs then.
    fn script(&self) -> String {
        let mut lines = format!("unset {} {}", wire::PIPE_VARIABLE, wire::TOKEN_VARIABLE);
        for name in &self.removed {
            lines.push(' ');
            lines.push_str(name);
        }
        for (name, value) in &self.restored {
            match value {
                Some(value) => lines.push_str(&format!("\nexport {name}={}", shell_quoted(value))),
                None => lines.push_str(&format!("\nunset {name}")),
            }
        }
        lines
    }
}

/// How a followed hook tells of itself.
pub(crate) struct Reporting<'a> {
    pub helper: &'a Path,
    pub pipe: &'a str,
    pub token: &'a str,
}

/// The scripts git runs in place of the repository's hooks, and the
/// configuration that has it do so. The folder goes when this does.
pub(crate) struct GuardedHooks {
    pub folder: tempfile::TempDir,
    pub configuration: Vec<(&'static str, String)>,
}

impl GitRuntime {
    /// Scripts for the hooks a run of git could start, which hide the run's
    /// credentials from them and tell of those that are followed. None when
    /// it could start none.
    pub(crate) fn guarded_hooks(&self, args: &[&str], path: &Path, options: &ExecOptions, reporting: &Reporting, hidden: &Hidden) -> std::io::Result<Option<GuardedHooks>> {
        let Some(command) = command_in(args).filter(|c| !WITHOUT_HOOKS.contains(c)) else { return Ok(None) };
        let followed = if options.is_background { &[] } else { followed(command) };
        let quiet = ExecOptions { env: options.env.clone(), is_background: true, uses_own_helpers: true, ..Default::default() };
        let read = |args: &[&str]| self.git(args, path, "getHooks", &quiet).ok().map(|o| o.stdout_text().trim_end_matches(['\r', '\n']).to_string());
        let (hooks, monitor) = std::thread::scope(|scope| {
            let monitor = scope.spawn(|| read(&["config", "--get", "core.fsmonitor"]));
            (read(&["rev-parse", "--git-path", "hooks"]), monitor.join().ok().flatten())
        });
        // Not a repository yet: git has only the user's own templates.
        let Some(hooks) = hooks else { return Ok(None) };
        let present: Vec<(String, PathBuf)> = match std::fs::read_dir(path.join(hooks)) {
            Ok(entries) => entries
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter(|e| e.path().is_file())
                .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
                .filter(|(name, _)| !name.starts_with('.') && !name.ends_with(".sample"))
                // Git runs `<hook>.exe` too.
                .map(|(name, path)| (name.strip_suffix(".exe").map(Into::into).unwrap_or(name), path))
                .collect(),
            Err(error) if matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => Vec::new(),
            Err(error) => return Err(error),
        };
        // Other than a yes or no it's a command, run like a hook.
        let is_command = |value: &String| !matches!(value.to_ascii_lowercase().as_str(), "" | "true" | "false" | "yes" | "no" | "on" | "off") && value.parse::<i64>().is_err();
        let monitor = monitor.filter(is_command);
        if present.is_empty() && monitor.is_none() {
            return Ok(None);
        }
        written(&present, monitor.as_deref(), followed, reporting, hidden).map(Some)
    }
}

fn written(hooks: &[(String, PathBuf)], monitor: Option<&str>, followed: &[&str], reporting: &Reporting, hidden: &Hidden) -> std::io::Result<GuardedHooks> {
    let folder = tempfile::Builder::new().prefix("espalier-hooks-").tempdir()?;
    // Not among the hooks, where a hook could have either name.
    let (inner, own) = (folder.path().join("hooks"), folder.path().join("own"));
    std::fs::create_dir(&inner)?;
    std::fs::create_dir(&own)?;
    let runner = folder.path().join("run");
    std::fs::write(&runner, format!("#!/bin/sh\neval \"${}\"\n", wire::HOOK_COMMAND_VARIABLE))?;
    let hide = hidden.script();
    for (name, path) in hooks {
        // Git LFS uploads and downloads in its hooks, with the run's
        // credentials as its filters have them. What runs then is the script
        // Git LFS is known to install, not the repository's file.
        let (hook, hide) = match crate::lfs::installed_hook(path, name) {
            Some(script) => {
                let copy = own.join(name);
                std::fs::write(&copy, script)?;
                (shell_quoted(&slashed(&copy)), "")
            }
            None => (shell_quoted(&slashed(path)), hide.as_str()),
        };
        let script = if followed.contains(&name.as_str()) {
            format!(
                "#!/bin/sh\n{hide}\n{}={hook} {}={} {}={} {}={} MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' exec {} {} {name} \"$@\"\n",
                wire::HOOK_VARIABLE,
                wire::HOOK_RUNNER_VARIABLE,
                shell_quoted(&slashed(&runner)),
                wire::HOOK_PIPE_VARIABLE,
                shell_quoted(reporting.pipe),
                wire::HOOK_TOKEN_VARIABLE,
                reporting.token,
                shell_quoted(&slashed(reporting.helper)),
                wire::HOOK_ARGUMENT,
            )
        } else {
            format!("#!/bin/sh\n{hide}\nexec {hook} \"$@\"\n")
        };
        std::fs::write(inner.join(name), script)?;
    }
    let mut configuration = vec![("core.hooksPath", slashed(&inner))];
    if let Some(command) = monitor {
        let script = folder.path().join("fsmonitor");
        std::fs::write(&script, format!("#!/bin/sh\n{hide}\n{command} \"$@\"\n"))?;
        configuration.push(("core.fsmonitor", shell_quoted(&slashed(&script))));
    }
    Ok(GuardedHooks { folder, configuration })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_command_after_gits_options() {
        assert_eq!(command_in(&["-c", "commit.gpgsign=false", "--no-pager", "rebase", "--continue"]), Some("rebase"));
        assert_eq!(command_in(&["--version"]), None);
    }

    #[test]
    fn stopping_an_ended_hook_does_nothing() {
        let hook = HookRun::new(Path::new("x"), "pre-commit", Arc::default());
        hook.end(HookState::Finished);
        hook.stop();
        assert_eq!((hook.state(), hook.wait_for_stop()), (HookState::Finished, false));
    }
}
