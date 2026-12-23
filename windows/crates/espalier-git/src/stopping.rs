//! Stopping a fetch, pull or push that hangs (OperationStop.swift,
//! OperationStall.swift).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long git says nothing before it counts as hanging.
const HANGS_AFTER: Duration = Duration::from_secs(10);

/// Follows the git processes of one operation, and ends them when asked.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<State>);

#[derive(Debug, Default)]
struct State {
    is_stopped: AtomicBool,
    running: Mutex<Option<Running>>,
}

#[derive(Clone, Debug)]
struct Running {
    process: u32,
    /// A pull also merges or rebases, which mustn't end halfway: only the
    /// connection to the remote is ended, and git stops before it does.
    only_connection: bool,
    last_activity: Instant,
    says: String,
}

impl Stop {
    fn running(&self) -> MutexGuard<'_, Option<Running>> {
        self.0.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn started(&self, process: u32, args: &[&str]) {
        let only_connection = args.contains(&"pull");
        *self.running() = Some(Running { process, only_connection, last_activity: Instant::now(), says: String::new() });
        // Stopped between two of the operation's commands.
        if self.is_stopped() {
            self.end();
        }
    }

    pub(crate) fn heard(&self) {
        if let Some(running) = self.running().as_mut() {
            running.last_activity = Instant::now();
        }
    }

    pub(crate) fn said(&self, line: &str) {
        if let Some(running) = self.running().as_mut() {
            running.says = line.trim().to_string();
        }
    }

    pub(crate) fn ended(&self) {
        *self.running() = None;
    }

    pub fn is_stopped(&self) -> bool {
        self.0.is_stopped.load(Ordering::SeqCst)
    }

    /// Git's step now, such as "Receiving objects:  52% (13/25)".
    pub fn says(&self) -> Option<String> {
        self.running().as_ref().map(|r| r.says.clone()).filter(|s| !s.is_empty())
    }

    /// Whether git has said nothing for a while and there's something to
    /// stop.
    pub fn is_hanging(&self) -> bool {
        let Some(running) = self.running().clone() else { return false };
        !self.is_stopped() && running.last_activity.elapsed() >= HANGS_AFTER && !victims(&running).is_empty()
    }

    /// Ends what runs. Answers whether there was anything.
    pub fn stop(&self) -> bool {
        // Marked first: git fails as soon as its process ends.
        self.0.is_stopped.store(true, Ordering::SeqCst);
        let ended = self.end();
        if !ended {
            self.0.is_stopped.store(false, Ordering::SeqCst);
        }
        ended
    }

    /// Stops for good, what hasn't started yet too.
    pub fn cancel(&self) {
        self.0.is_stopped.store(true, Ordering::SeqCst);
        self.end();
    }

    fn end(&self) -> bool {
        // Held, so git can't be waited for, and its id reused, meanwhile.
        let running = self.running();
        let victims = running.as_ref().map(victims).unwrap_or_default();
        victims.into_iter().filter(|process| end_process(*process)).count() > 0
    }
}

/// The processes to end: git and all it started, or a pull's connections
/// and what they started.
fn victims(running: &Running) -> Vec<u32> {
    let processes = processes();
    let children = |parent: u32| processes.iter().filter(move |(id, (p, _))| *p == parent && **id != parent).map(|(id, _)| *id);
    let mut found = vec![(running.process, !running.only_connection)];
    let mut at = 0;
    while let Some(&(process, is_taken)) = found.get(at) {
        at += 1;
        for child in children(process) {
            if !found.iter().any(|(id, _)| *id == child) {
                found.push((child, is_taken || processes.get(&child).is_some_and(|(_, name)| is_connection(name))));
            }
        }
    }
    found.into_iter().filter(|(_, is_taken)| *is_taken).map(|(id, _)| id).collect()
}

fn is_connection(name: &str) -> bool {
    let name = name.to_lowercase();
    name.starts_with("git-remote-") || matches!(name.as_str(), "ssh.exe" | "plink.exe" | "tortoiseplink.exe" | "git-upload-pack.exe")
}

/// Every process with its parent and its program's name.
#[cfg(windows)]
pub(crate) fn processes() -> HashMap<u32, (u32, String)> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    let mut processes = HashMap::new();
    // SAFETY: the entry says its size, and the snapshot is closed after.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return processes;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            processes.insert(entry.th32ProcessID, (entry.th32ParentProcessID, String::from_utf16_lossy(&entry.szExeFile[..end])));
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    processes
}

#[cfg(not(windows))]
pub(crate) fn processes() -> HashMap<u32, (u32, String)> {
    HashMap::new()
}

#[cfg(windows)]
fn end_process(process: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    // SAFETY: the handle is checked, and closed after.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, process);
        if handle.is_null() {
            return false;
        }
        let ended = TerminateProcess(handle, 1) != 0;
        CloseHandle(handle);
        ended
    }
}

#[cfg(not(windows))]
fn end_process(_: u32) -> bool {
    false
}
