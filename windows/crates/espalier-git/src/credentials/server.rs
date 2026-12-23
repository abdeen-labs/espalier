// The pipe the helper asks through. It takes connections from this user on
// this computer only, and answers the ones with a running git's token.

use std::sync::{Arc, Weak};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES};

use super::{wire, Host};

/// One end of a connection, closed when dropped.
struct Pipe(HANDLE);

// SAFETY: a pipe's handle can be used from any thread.
unsafe impl Send for Pipe {}

impl Drop for Pipe {
    fn drop(&mut self) {
        // Closing is what the other end reads as the end.
        // SAFETY: the handle is this value's own.
        unsafe { CloseHandle(self.0) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// A new instance of the pipe that only its owner, this user, can open.
fn instance(name: &str, is_first: bool) -> std::io::Result<Pipe> {
    let (name, access) = (wide(name), wide("D:P(A;;GA;;;OW)(A;;GA;;;SY)"));
    let first = if is_first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
    // SAFETY: the strings end in zeros and outlive the calls, and the
    // descriptor is freed after its last use.
    unsafe {
        let mut descriptor = std::ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(access.as_ptr(), 1, &mut descriptor, std::ptr::null_mut()) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: descriptor, bInheritHandle: 0 };
        let pipe = CreateNamedPipeW(name.as_ptr(), PIPE_ACCESS_DUPLEX | first, PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES, 4096, 4096, 0, &attributes);
        let error = std::io::Error::last_os_error();
        LocalFree(descriptor);
        if pipe == INVALID_HANDLE_VALUE { Err(error) } else { Ok(Pipe(pipe)) }
    }
}

/// Answers the helper for as long as `host` is there.
pub fn start(name: String, host: Weak<Host>) -> std::io::Result<()> {
    let mut next = instance(&name, true)?;
    std::thread::Builder::new().name("askpass".into()).spawn(move || {
        loop {
            // SAFETY: the handle is open.
            let connected = unsafe { ConnectNamedPipe(next.0, std::ptr::null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED };
            let Some(host) = host.upgrade() else { return };
            let Ok(following) = instance(&name, false) else {
                log::error!("The credential pipe can't take more connections");
                return;
            };
            let pipe = std::mem::replace(&mut next, following);
            if connected {
                // A question can wait on the user, and others mustn't.
                std::thread::spawn(move || converse(&pipe, &host));
            }
        }
    })?;
    Ok(())
}

fn converse(pipe: &Pipe, host: &Arc<Host>) {
    let (mut request, mut buffer) = (Vec::new(), [0u8; 4096]);
    let fields = loop {
        let mut count = 0;
        // SAFETY: the buffer is as long as is said.
        let read = unsafe { ReadFile(pipe.0, buffer.as_mut_ptr(), buffer.len() as u32, &mut count, std::ptr::null_mut()) };
        if read == 0 || count == 0 || request.len() > wire::LONGEST {
            return;
        }
        request.extend_from_slice(&buffer[..count as usize]);
        if let Some(fields) = wire::decoded(&request) {
            break fields;
        }
    };
    let answer = host.answer(&fields).unwrap_or_default();
    let mut sent = 0;
    while sent < answer.len() {
        let mut count = 0;
        // SAFETY: the rest of the answer is as long as is said.
        let wrote = unsafe { WriteFile(pipe.0, answer[sent..].as_ptr(), (answer.len() - sent) as u32, &mut count, std::ptr::null_mut()) };
        if wrote == 0 {
            return;
        }
        sent += count as usize;
    }
    // Waits until the helper read it all.
    unsafe { FlushFileBuffers(pipe.0) };
}

/// The ssh that `process`, a helper, was started for, so that a second
/// question from the same one is known; 0 when there's none.
pub fn asking_ssh(process: u32) -> u32 {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    let mut processes = std::collections::HashMap::new();
    // SAFETY: the entry says its size, and the snapshot is closed after.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return 0;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            processes.insert(entry.th32ProcessID, (entry.th32ParentProcessID, String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase()));
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    // ssh starts the helper from a copy of itself, so the farthest one in
    // the line is the ssh that asks.
    let (mut found, mut current) = (0, process);
    for _ in 0..8 {
        let Some((parent, _)) = processes.get(&current) else { break };
        let is_ssh = processes.get(parent).is_some_and(|(_, name)| name == "ssh.exe");
        if is_ssh {
            found = *parent;
        } else if found != 0 {
            break;
        }
        current = *parent;
    }
    found
}
