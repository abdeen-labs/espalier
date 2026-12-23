// What the helper and Espalier say to each other: one request of
// length-prefixed fields (the token, the kind, the helper's process, the
// question, its input), answered with bytes until the pipe closes.

pub const PIPE_VARIABLE: &str = "ESPALIER_ASKPASS_PIPE";
pub const TOKEN_VARIABLE: &str = "ESPALIER_ASKPASS_TOKEN";
pub const CREDENTIAL_ARGUMENT: &str = "--credential-helper";
pub const ASKPASS: &str = "askpass";
pub const CREDENTIAL: &str = "credential";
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
