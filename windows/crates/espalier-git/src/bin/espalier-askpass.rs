// The helper git and ssh run to ask for credentials (espalier-askpass):
// it hands the question to Espalier over a pipe, with the token its git was
// started with, and prints the answer. As `credential.helper` it's run with
// `--credential-helper get`, `store` or `erase`; as `SSH_ASKPASS`, with the
// prompt. As a hook of git's it's run with `--hook`, the hook's name, and
// its arguments: it runs the hook, hands on what it writes, and stops it
// when Espalier says so.

use std::io::{Read, Write};

#[path = "../credentials/wire.rs"]
mod wire;

#[path = "../hook_runner.rs"]
mod hook_runner;

fn main() {
    let mut arguments: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let is_credential = arguments.first().is_some_and(|a| a == wire::CREDENTIAL_ARGUMENT);
    if arguments.first().is_some_and(|a| a == wire::HOOK_ARGUMENT) {
        std::process::exit(hook_runner::run(&arguments[1..]));
    }
    if is_credential {
        arguments.remove(0);
    }
    let (Ok(pipe), Ok(token), Some(question)) = (std::env::var(wire::PIPE_VARIABLE), std::env::var(wire::TOKEN_VARIABLE), arguments.into_iter().next()) else {
        eprintln!("espalier-askpass is run by the git Espalier starts.");
        std::process::exit(1);
    };
    let mut input = Vec::new();
    if is_credential && std::io::stdin().take(wire::LONGEST as u64).read_to_end(&mut input).is_err() {
        std::process::exit(1);
    }
    let kind = if is_credential { wire::CREDENTIAL } else { wire::ASKPASS };
    let request = wire::encoded(&[token.as_bytes(), kind.as_bytes(), std::process::id().to_string().as_bytes(), question.as_bytes(), &input]);
    match answer(&pipe, &request) {
        Ok(answer) => {
            let _ = std::io::stdout().write_all(&answer);
        }
        Err(error) => {
            // Nothing of the question or the answer.
            eprintln!("espalier-askpass couldn't reach Espalier: {error}");
            std::process::exit(1);
        }
    }
}

fn answer(pipe: &str, request: &[u8]) -> std::io::Result<Vec<u8>> {
    // Every instance of the pipe can be taken for a moment.
    const PIPE_BUSY: i32 = 231;
    let mut tries = 0;
    let mut connection = loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(pipe) {
            Err(error) if error.raw_os_error() == Some(PIPE_BUSY) && tries < 200 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            opened => break opened?,
        }
    };
    connection.write_all(request)?;
    let mut answer = Vec::new();
    connection.read_to_end(&mut answer)?;
    Ok(answer)
}
