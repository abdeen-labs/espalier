// The editors and shells found on this computer, and opening a repository
// or a file in them.

use std::path::{Path, PathBuf};
use std::process::Command;

/// An editor or shell: its name, and its program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    pub name: &'static str,
    pub program: PathBuf,
}

/// Editors, each with where its installer puts it.
const EDITORS: [(&str, &[&str]); 12] = [
    ("Visual Studio Code", &["%LOCALAPPDATA%\\Programs\\Microsoft VS Code\\Code.exe", "%ProgramFiles%\\Microsoft VS Code\\Code.exe"]),
    (
        "Visual Studio Code (Insiders)",
        &["%LOCALAPPDATA%\\Programs\\Microsoft VS Code Insiders\\Code - Insiders.exe", "%ProgramFiles%\\Microsoft VS Code Insiders\\Code - Insiders.exe"],
    ),
    ("VSCodium", &["%LOCALAPPDATA%\\Programs\\VSCodium\\VSCodium.exe", "%ProgramFiles%\\VSCodium\\VSCodium.exe"]),
    ("Cursor", &["%LOCALAPPDATA%\\Programs\\cursor\\Cursor.exe", "%ProgramFiles%\\cursor\\Cursor.exe"]),
    ("Windsurf", &["%LOCALAPPDATA%\\Programs\\Windsurf\\Windsurf.exe"]),
    ("Zed", &["%LOCALAPPDATA%\\Programs\\Zed\\Zed.exe"]),
    ("Sublime Text", &["%ProgramFiles%\\Sublime Text\\sublime_text.exe", "%ProgramFiles%\\Sublime Text 3\\sublime_text.exe"]),
    ("Notepad++", &["%ProgramFiles%\\Notepad++\\notepad++.exe", "%ProgramFiles(x86)%\\Notepad++\\notepad++.exe"]),
    ("IntelliJ IDEA", &["%LOCALAPPDATA%\\Programs\\IntelliJ IDEA Ultimate\\bin\\idea64.exe", "%LOCALAPPDATA%\\Programs\\IntelliJ IDEA Community Edition\\bin\\idea64.exe"]),
    ("RustRover", &["%LOCALAPPDATA%\\Programs\\RustRover\\bin\\rustrover64.exe"]),
    ("PyCharm", &["%LOCALAPPDATA%\\Programs\\PyCharm\\bin\\pycharm64.exe", "%LOCALAPPDATA%\\Programs\\PyCharm Community\\bin\\pycharm64.exe"]),
    ("WebStorm", &["%LOCALAPPDATA%\\Programs\\WebStorm\\bin\\webstorm64.exe"]),
];

const SHELLS: [(&str, &[&str]); 5] = [
    ("Windows Terminal", &["%LOCALAPPDATA%\\Microsoft\\WindowsApps\\wt.exe"]),
    ("PowerShell 7", &["%ProgramFiles%\\PowerShell\\7\\pwsh.exe"]),
    ("PowerShell", &["%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"]),
    ("Command Prompt", &["%SystemRoot%\\System32\\cmd.exe"]),
    ("Git Bash", &["%ProgramFiles%\\Git\\git-bash.exe", "%LOCALAPPDATA%\\Programs\\Git\\git-bash.exe"]),
];

/// `%NAME%\rest` with the variable's value in place.
fn expand(path: &str) -> Option<PathBuf> {
    let (name, rest) = path.strip_prefix('%')?.split_once('%')?;
    Some(PathBuf::from(std::env::var_os(name)?).join(rest.trim_start_matches('\\')))
}

fn installed(tools: &[(&'static str, &[&str])]) -> Vec<Tool> {
    // An app alias such as wt.exe is a link `exists` can't follow.
    let is_there = |path: &PathBuf| path.symlink_metadata().is_ok();
    tools
        .iter()
        .filter_map(|(name, paths)| paths.iter().filter_map(|p| expand(p)).find(is_there).map(|program| Tool { name, program }))
        .collect()
}

pub fn editors() -> Vec<Tool> {
    installed(&EDITORS)
}

pub fn shells() -> Vec<Tool> {
    installed(&SHELLS)
}

/// The tool picked in Settings, or the first there is.
pub fn chosen(tools: Vec<Tool>, name: Option<&str>) -> Option<Tool> {
    let ix = tools.iter().position(|t| Some(t.name) == name).unwrap_or(0);
    tools.into_iter().nth(ix)
}

pub fn open_in_editor(editor: &Tool, path: &Path) -> std::io::Result<()> {
    Command::new(&editor.program).arg(path).spawn().map(|_| ())
}

/// Opens the shell in a window of its own, in `folder`.
pub fn open_in_shell(shell: &Tool, folder: &Path) -> std::io::Result<()> {
    let mut command = Command::new(&shell.program);
    command.current_dir(folder);
    match shell.name {
        "Windows Terminal" => {
            command.arg("-d").arg(folder);
        }
        "Git Bash" => {}
        _ => {
            #[cfg(windows)]
            {
                const CREATE_NEW_CONSOLE: u32 = 0x10;
                std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NEW_CONSOLE);
            }
        }
    }
    command.spawn().map(|_| ())
}
