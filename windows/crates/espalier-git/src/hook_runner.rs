// The helper's side of a hook (HooksProxy.swift): runs the repository's
// hook with its input and arguments, and tells Espalier how it goes. The
// hook's own exit code is what git gets, unless its failure is ignored.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::{answer, wire};

/// How long to wait for more output of a hook that ended: something it
/// left running can hold its output open.
const AFTER_THE_END: Duration = Duration::from_millis(150);

fn tell(kind: &str, name: &str, input: &[u8]) -> Option<Vec<u8>> {
    let (pipe, token) = (std::env::var(wire::PIPE_VARIABLE).ok()?, std::env::var(wire::TOKEN_VARIABLE).ok()?);
    let request = wire::encoded(&[token.as_bytes(), kind.as_bytes(), std::process::id().to_string().as_bytes(), name.as_bytes(), input]);
    answer(&pipe, &request).ok()
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Puts this process in a job, with everything it starts from then on.
fn job() -> Option<usize> {
    use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: both take no memory of ours; the job lives as long as this
    // process does.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        (!job.is_null() && AssignProcessToJobObject(job, GetCurrentProcess()) != 0).then_some(job as usize)
    }
}

pub fn run(arguments: &[String]) -> i32 {
    let (Some((name, arguments)), Ok(hook), Ok(runner)) = (arguments.split_first(), std::env::var(wire::HOOK_VARIABLE), std::env::var(wire::HOOK_RUNNER_VARIABLE)) else {
        eprintln!("espalier-askpass is run by the git Espalier starts.");
        return 1;
    };
    let started = Instant::now();
    let _ = writeln!(std::io::stderr(), "Running {name} hook...");
    tell(wire::HOOK_STARTED, name, b"");
    if let Some(job) = job() {
        let name = name.clone();
        std::thread::spawn(move || {
            if tell(wire::HOOK_STOP, &name, b"").is_some_and(|a| a == b"stop") {
                let _ = writeln!(std::io::stderr(), "{name} hook stopped");
                // SAFETY: the job is open for as long as this process runs.
                unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(job as _, 1) };
            }
        });
    }

    let run = Command::new("sh.exe").arg(&runner).envs(environment(&hook, arguments)).removing().start();
    let (mut child, chunks) = match run {
        Ok(started) => started,
        Err(error) => {
            let message = format!("Failed to run {name} hook: {error}\n");
            let _ = std::io::stderr().write_all(message.as_bytes());
            tell(wire::HOOK_WROTE, name, message.as_bytes());
            return end(name, 1);
        }
    };
    let mut has_ended = false;
    loop {
        match chunks.recv_timeout(AFTER_THE_END) {
            Ok(chunk) => {
                let _ = std::io::stderr().write_all(&chunk);
                tell(wire::HOOK_WROTE, name, &chunk);
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) if has_ended => break,
            Err(RecvTimeoutError::Timeout) => has_ended = !matches!(child.try_wait(), Ok(None)),
        }
    }
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
    let result = if code == 0 { "done".to_string() } else { format!("failed with code {code}") };
    let message = format!("{name} hook {result} after {:.2}s\n", started.elapsed().as_secs_f64());
    let _ = std::io::stderr().write_all(message.as_bytes());
    tell(wire::HOOK_WROTE, name, message.as_bytes());
    end(name, code)
}

/// Tells of the end, and returns the exit code for git.
fn end(name: &str, code: i32) -> i32 {
    let ignores = tell(wire::HOOK_ENDED, name, code.to_string().as_bytes()).is_some_and(|a| a == b"ignore");
    if ignores {
        let _ = writeln!(std::io::stderr(), "{name} hook failure ignored by user");
        return 0;
    }
    code
}

/// What the hook's environment has besides git's: the command that runs it,
/// and how a hook knows it's run from the app.
fn environment(hook: &str, arguments: &[String]) -> Vec<(String, String)> {
    let mut command = format!("unset {}; exec {}", wire::HOOK_COMMAND_VARIABLE, quoted(hook));
    for argument in arguments {
        command.push(' ');
        command.push_str(&quoted(argument));
    }
    let mut variables = vec![
        (wire::HOOK_COMMAND_VARIABLE.to_string(), command),
        ("GITHUB_DESKTOP".into(), "1".into()),
        ("ESPALIER".into(), "1".into()),
    ];
    // Tools that ask for the terminal's type get one without colors.
    if std::env::var_os("TERM").is_none_or(|t| t.is_empty()) {
        variables.push(("TERM".into(), "dumb".into()));
    }
    if let Some(path) = path_with_tools() {
        variables.push(("PATH".into(), path));
    }
    // Git the hook runs has the repository's own hooks folder.
    let count = std::env::var("GIT_CONFIG_COUNT").ok().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
    if count > 0 && std::env::var(format!("GIT_CONFIG_KEY_{}", count - 1)).is_ok_and(|key| key == "core.hooksPath") {
        variables.push(("GIT_CONFIG_COUNT".into(), (count - 1).to_string()));
    }
    variables
}

/// The PATH with the tools of the user's own Git for Windows at its end:
/// the bundled git has few of those that hooks use (sleep, awk, find).
fn path_with_tools() -> Option<String> {
    let path = std::env::var_os("PATH")?;
    let mut folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    let installed = folders.iter().filter(|f| f.join("git.exe").is_file()).filter_map(|f| f.parent().map(PathBuf::from));
    let usual = std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("Git"));
    let tools = installed.chain(usual).map(|root| root.join("usr").join("bin")).find(|f| f.join("sleep.exe").is_file())?;
    folders.push(tools);
    std::env::join_paths(folders).ok()?.into_string().ok()
}

trait Hook {
    fn removing(&mut self) -> &mut Self;
    fn start(&mut self) -> std::io::Result<(std::process::Child, mpsc::Receiver<Vec<u8>>)>;
}

impl Hook for Command {
    /// Takes out what only the helper needs.
    fn removing(&mut self) -> &mut Self {
        for name in [wire::HOOK_VARIABLE, wire::HOOK_RUNNER_VARIABLE, "MSYS_NO_PATHCONV", "MSYS2_ARG_CONV_EXCL"] {
            self.env_remove(name);
        }
        self
    }

    /// Starts the hook, and reads both its outputs as they come.
    fn start(&mut self) -> std::io::Result<(std::process::Child, mpsc::Receiver<Vec<u8>>)> {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let (mut reader, writer) = std::io::pipe()?;
        let child = self.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::inherit()).stdout(writer.try_clone()?).stderr(writer).spawn()?;
        // The command holds the pipe's other end until it's given another.
        self.stdout(Stdio::null()).stderr(Stdio::null());
        let (sender, chunks) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 16 * 1024];
            while let Ok(count) = reader.read(&mut buffer) {
                if count == 0 || sender.send(buffer[..count].to_vec()).is_err() {
                    return;
                }
            }
        });
        Ok((child, chunks))
    }
}
