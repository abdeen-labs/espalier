// The editors and shells found on this computer, and opening a repository
// or a file in them.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

/// Stands for the path to open in a custom tool's arguments.
pub const TARGET_PATH: &str = "%TARGET_PATH%";

/// An editor or shell the user configured.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomTool {
    pub path: String,
    pub arguments: String,
}

impl CustomTool {
    pub fn is_path_valid(&self) -> bool {
        let path = Path::new(&self.path);
        let is_program = path.extension().is_some_and(|e| ["exe", "com", "bat", "cmd"].iter().any(|k| e.eq_ignore_ascii_case(k)));
        // An app alias such as wt.exe is a link `is_file` can't follow.
        is_program && path.is_absolute() && path.symlink_metadata().is_ok_and(|m| !m.is_dir())
    }

    pub fn has_target(&self) -> bool {
        split_arguments(&self.arguments).iter().any(|a| a.contains(TARGET_PATH))
    }

    pub fn is_valid(&self) -> bool {
        self.is_path_valid() && self.has_target()
    }

    /// Its program's name, without the extension.
    pub fn name(&self) -> String {
        Path::new(&self.path).file_stem().unwrap_or_default().to_string_lossy().into_owned()
    }
}

/// Splits a command line at the spaces outside quotes. Backslashes are
/// Windows' path separators, so they escape nothing.
fn split_arguments(text: &str) -> Vec<String> {
    let mut arguments = Vec::new();
    let (mut current, mut quote) = (None::<String>, None);
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                current.get_or_insert_default();
            }
            None if c.is_whitespace() => arguments.extend(current.take()),
            _ => current.get_or_insert_default().push(c),
        }
    }
    arguments.extend(current);
    arguments
}

/// An editor or shell: its name, and its program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    pub name: String,
    pub program: PathBuf,
    /// A custom one's, with the target path's placeholder.
    pub arguments: Option<Vec<String>>,
}

impl Tool {
    pub fn custom(tool: &CustomTool) -> Self {
        Self { name: tool.name(), program: (&tool.path).into(), arguments: Some(split_arguments(&tool.arguments)) }
    }

    /// The command that opens `target` in a custom tool.
    fn custom_command(&self, target: &Path) -> Option<Command> {
        let target = target.to_string_lossy();
        let mut command = Command::new(&self.program);
        command.args(self.arguments.as_ref()?.iter().map(|a| a.replace(TARGET_PATH, &target)));
        Some(command)
    }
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
        .filter_map(|(name, paths)| paths.iter().filter_map(|p| expand(p)).find(is_there).map(|program| Tool { name: name.to_string(), program, arguments: None }))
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
    let ix = tools.iter().position(|t| Some(t.name.as_str()) == name).unwrap_or(0);
    tools.into_iter().nth(ix)
}

pub fn open_in_editor(editor: &Tool, path: &Path) -> std::io::Result<()> {
    let mut command = editor.custom_command(path).unwrap_or_else(|| {
        let mut command = Command::new(&editor.program);
        command.arg(path);
        command
    });
    command.spawn().map(|_| ())
}

/// Opens the shell in a window of its own, in `folder`.
pub fn open_in_shell(shell: &Tool, folder: &Path) -> std::io::Result<()> {
    if let Some(mut command) = shell.custom_command(folder) {
        return command.current_dir(folder).spawn().map(|_| ());
    }
    let mut command = Command::new(&shell.program);
    command.current_dir(folder);
    match shell.name.as_str() {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_with_spaces_stays_one_argument() {
        let tool = Tool::custom(&CustomTool { path: "C:\\Tools\\ed.exe".into(), arguments: "--new \"--dir=%TARGET_PATH%\" '%TARGET_PATH%' \"\"".into() });
        let command = tool.custom_command(Path::new("C:\\My Work\\it's")).unwrap();
        let arguments: Vec<_> = command.get_args().collect();
        assert_eq!(arguments, ["--new", "--dir=C:\\My Work\\it's", "C:\\My Work\\it's", ""]);
    }

    #[test]
    fn only_a_program_with_a_target_is_valid() {
        let me = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let tool = |path: &str, arguments: &str| CustomTool { path: path.into(), arguments: arguments.into() }.is_valid();
        assert!(tool(&me, TARGET_PATH));
        assert!(!tool(&me, "--wait"));
        assert!(!tool(&std::env::temp_dir().to_string_lossy(), TARGET_PATH));
        assert!(!tool("notepad.exe", TARGET_PATH));
    }
}
