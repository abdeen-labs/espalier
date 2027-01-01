// What the helper and Espalier say to each other: one request of
// length-prefixed fields (the token, the kind, the helper's process, the
// question, its input), answered with bytes until the pipe closes.

pub const PIPE_VARIABLE: &str = "ESPALIER_ASKPASS_PIPE";
pub const TOKEN_VARIABLE: &str = "ESPALIER_ASKPASS_TOKEN";
/// The same for a hook. Its token is good only for telling of the hook, and
/// the helper takes both out before the hook runs.
pub const HOOK_PIPE_VARIABLE: &str = "ESPALIER_HOOK_PIPE";
pub const HOOK_TOKEN_VARIABLE: &str = "ESPALIER_HOOK_TOKEN";
pub const CREDENTIAL_ARGUMENT: &str = "--credential-helper";
pub const ASKPASS: &str = "askpass";
pub const CREDENTIAL: &str = "credential";
/// How the helper is run for a hook, and what it's told of it: the hook's
/// file, a script that runs a command, and that command.
pub const HOOK_ARGUMENT: &str = "--hook";
pub const HOOK_VARIABLE: &str = "ESPALIER_HOOK";
pub const HOOK_RUNNER_VARIABLE: &str = "ESPALIER_HOOK_RUNNER";
#[allow(dead_code)]
pub const HOOK_COMMAND_VARIABLE: &str = "ESPALIER_HOOK_COMMAND";
/// A hook's requests: it started; it wrote something; it ended with an exit
/// code, answered with whether to ignore that; and is it to stop, answered
/// when it ended or is.
pub const HOOK_STARTED: &str = "hook-started";
pub const HOOK_WROTE: &str = "hook-wrote";
pub const HOOK_ENDED: &str = "hook-ended";
pub const HOOK_STOP: &str = "hook-stop";
/// More than any question or credential.
pub const LONGEST: usize = 256 * 1024;

#[allow(dead_code)]
pub fn encoded(fields: &[&[u8]]) -> Vec<u8> {
    let mut out = (fields.len() as u32).to_le_bytes().to_vec();
    for field in fields {
        out.extend((field.len() as u32).to_le_bytes());
        out.extend(*field);
    }
    out
}

/// The fields of a request, None while more is to come.
#[allow(dead_code)]
pub fn decoded(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize);
    let (count, mut at) = (number(0)?, 4);
    let mut fields = Vec::new();
    for _ in 0..count.min(16) {
        let length = number(at)?;
        at += 4;
        fields.push(bytes.get(at..at.checked_add(length)?)?.to_vec());
        at += length;
    }
    Some(fields)
}
