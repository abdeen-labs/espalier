// One Espalier at a time, as on the Mac: starting it again hands what it
// was asked to open to the one running, over a pipe only this user's
// programs on this computer can write to.

use std::io::Write;

use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, HANDLE};
use windows::Win32::Storage::FileSystem::{ReadFile, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

const LONGEST_REQUEST: usize = 64 * 1024;

/// The pipe of the Espalier that keeps its data in this folder.
fn pipe_name() -> String {
    let folder = crate::store::data_dir().unwrap_or_default().to_string_lossy().to_lowercase();
    // FNV-1a, which is the same in every build.
    let hash = folder.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3));
    format!(r"\\.\pipe\Espalier-{hash:016x}")
}

/// Hands `request` to the Espalier already running; false without one.
fn hand_over(name: &str, request: &str) -> bool {
    for _ in 0..40 {
        match std::fs::OpenOptions::new().write(true).open(name) {
            Ok(mut pipe) => {
                // Lets the other one come to the front.
                unsafe { _ = AllowSetForegroundWindow(ASFW_ANY) };
                return pipe.write_all(request.as_bytes()).is_ok();
            }
            // Every instance is busy with another start.
            Err(error) if error.raw_os_error() == Some(231) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(_) => return false,
        }
    }
    false
}

/// What later starts ask for, or None when the one already running took
/// `request`.
pub fn claim(request: &str) -> Option<async_channel::Receiver<String>> {
    claim_named(&pipe_name(), request)
}

fn claim_named(name: &str, request: &str) -> Option<async_channel::Receiver<String>> {
    if hand_over(name, request) {
        return None;
    }
    let (sender, receiver) = async_channel::unbounded();
    let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    let pipe = unsafe { CreateNamedPipeW(&HSTRING::from(name), PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE, mode, 1, 0, 4096, 0, None) };
    if pipe.is_invalid() {
        // Another one started at the same moment and has it.
        return if hand_over(name, request) { None } else { Some(receiver) };
    }
    let address = pipe.0 as isize;
    std::thread::spawn(move || serve(HANDLE(address as *mut _), &sender));
    Some(receiver)
}

fn serve(pipe: HANDLE, sender: &async_channel::Sender<String>) {
    loop {
        // One that connected before this can have written and left already;
        // what it wrote is still there.
        let connected = unsafe { ConnectNamedPipe(pipe, None).is_ok() || [ERROR_PIPE_CONNECTED, ERROR_NO_DATA].contains(&GetLastError()) };
        if connected {
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            let mut count = 0;
            while request.len() <= LONGEST_REQUEST && unsafe { ReadFile(pipe, Some(&mut buffer), Some(&mut count), None) }.is_ok() && count > 0 {
                request.extend_from_slice(&buffer[..count as usize]);
            }
            let text = String::from_utf8(request).ok().filter(|t| t.len() <= LONGEST_REQUEST);
            if text.is_some_and(|text| sender.send_blocking(text).is_err()) {
                break;
            }
        }
        if unsafe { DisconnectNamedPipe(pipe) }.is_err() {
            break;
        }
    }
    unsafe { _ = CloseHandle(pipe) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_hands_over_what_it_opens() {
        let name = format!(r"\\.\pipe\Espalier-test-{}", std::process::id());
        let first = claim_named(&name, "").expect("nothing else has the pipe");
        for request in ["C:\\code\\tides", "espalier://openRepo/https://github.com/a/caf\u{e9}", ""] {
            assert!(claim_named(&name, request).is_none());
            assert_eq!(first.recv_blocking().unwrap(), request);
        }
    }
}
