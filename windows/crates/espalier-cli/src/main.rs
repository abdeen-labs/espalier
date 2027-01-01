// Espalier's command line tool (Espalier/espalier.sh):
//
//   espalier                            Open the current folder in Espalier
//   espalier open [path]                Open a folder in Espalier
//   espalier clone [-b branch] <url>    Clone a repository by URL or
//                                       owner/name, optionally checking out
//                                       a branch
//
// It starts the app beside its own folder, which hands the folder or link
// to the Espalier already running. Options go anywhere; `--` ends them.

use std::path::Path;
use std::process::{Command, ExitCode};

const USAGE: &str = "Usage:
  espalier                            Open the current folder in Espalier
  espalier open [path]                Open a folder in Espalier
  espalier clone [-b branch] <url>    Clone a repository by URL or owner/name
                                      (for example torvalds/linux), optionally
                                      checking out a branch";

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Help,
    Open(String),
    Clone(String),
    /// How it was called was wrong; the message says what about it.
    Wrong(Option<String>),
}

fn action(arguments: &[String]) -> Action {
    let mut words = Vec::new();
    let (mut branch, mut help) = (None, false);
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        match argument.as_str() {
            "-h" | "--help" => help = true,
            "-b" | "--branch" => match rest.next() {
                Some(name) => branch = Some(name.clone()),
                None => return Action::Wrong(None),
            },
            "--" => {
                words.extend(rest.by_ref().cloned());
            }
            option if option.starts_with("--branch=") => branch = Some(option["--branch=".len()..].into()),
            option if option.starts_with("-b") => branch = Some(option[2..].into()),
            option if option.len() > 1 && option.starts_with('-') => return Action::Wrong(Some(format!("espalier: unknown option {option}"))),
            word => words.push(word.into()),
        }
    }
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        _ if help => Action::Help,
        ["help"] => Action::Help,
        ["clone", url] => Action::Clone(link(url, branch.as_deref())),
        ["clone", ..] => Action::Wrong(None),
        [] | ["open"] => Action::Open(".".into()),
        ["open", folder] | [folder] => Action::Open((*folder).into()),
        _ => Action::Wrong(None),
    }
}

/// The link that opens a repository, or offers to clone it.
fn link(url: &str, branch: Option<&str>) -> String {
    let is_name = !url.contains(':') && url.split('/').count() == 2 && url.split('/').all(|part| !part.is_empty());
    let url = if is_name { format!("https://github.com/{url}") } else { url.into() };
    let query = branch.filter(|b| !b.is_empty()).map(|b| format!("?branch={}", encoded(b))).unwrap_or_default();
    format!("espalier://openRepo/{url}{query}")
}

fn encoded(value: &str) -> String {
    value.bytes().map(|b| if b.is_ascii_alphanumeric() || b"._~-".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let target = match action(&arguments) {
        Action::Help => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Action::Wrong(message) => {
            if let Some(message) = message {
                eprintln!("{message}");
            }
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
        Action::Open(folder) if !Path::new(&folder).is_dir() => {
            eprintln!("espalier: {folder} is not a folder");
            return ExitCode::FAILURE;
        }
        Action::Open(folder) => std::path::absolute(&folder).map_or(folder, |p| p.to_string_lossy().into_owned()),
        Action::Clone(link) => link,
    };
    let app = std::env::current_exe().ok().and_then(|tool| Some(tool.parent()?.parent()?.join("espalier.exe"))).filter(|app| app.is_file());
    let Some(app) = app else {
        eprintln!("espalier: Espalier isn't where this tool was installed from");
        return ExitCode::FAILURE;
    };
    match Command::new(app).arg(target).spawn() {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("espalier: couldn't start Espalier: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_go_anywhere() {
        let open = |folder: &str| Action::Open(folder.into());
        let clone = |link: &str| Action::Clone(format!("espalier://openRepo/{link}"));
        for (line, expected) in [
            ("", open(".")),
            ("open", open(".")),
            ("open src", open("src")),
            ("src", open("src")),
            ("clone torvalds/linux", clone("https://github.com/torvalds/linux")),
            ("clone -b fix/a+b git@host.xz:a/b.git", clone("git@host.xz:a/b.git?branch=fix%2Fa%2Bb")),
            ("clone https://host.xz/a --branch=x", clone("https://host.xz/a?branch=x")),
            ("-bx clone a/b", clone("https://github.com/a/b?branch=x")),
            ("open -- -b", open("-b")),
            ("clone a/b --help", Action::Help),
            ("help", Action::Help),
            ("clone", Action::Wrong(None)),
            ("clone a/b c/d", Action::Wrong(None)),
            ("one two", Action::Wrong(None)),
            ("clone a/b -b", Action::Wrong(None)),
            ("-x", Action::Wrong(Some("espalier: unknown option -x".into()))),
        ] {
            let words: Vec<String> = line.split_whitespace().map(Into::into).collect();
            assert_eq!(action(&words), expected, "{line}");
        }
    }
}
