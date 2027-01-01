// Whether "Open with Default App" opens a file or shows it in Explorer
// (DefaultFileAction.swift): a file in a repository can be anything, so
// one that opening would run is only shown.

use std::os::windows::process::CommandExt;
use std::path::Path;

use windows::core::{HSTRING, PWSTR};
use windows::Win32::UI::Shell::{AssocIsDangerous, AssocQueryStringW, ASSOCF_INIT_IGNOREUNKNOWN, ASSOCF_NOTRUNCATE, ASSOCSTR, ASSOCSTR_COMMAND, ASSOCSTR_EXECUTABLE};

/// Kinds that run something, open what they point to, change settings, or
/// mount a disk, whichever app opens them. Windows' own list, which is
/// asked too, lacks some.
const RUNNING: &str = "appinstaller application appref-ms appx appxbundle bat cab chm cmd com contact cpl desktop desktopthemepack diagcab diagcfg diagpkg exe gadget hlp hta img \
    inf ins iso isp jar jnlp job jse lnk mht mhtml msc msi msix msixbundle msp mst pif prf rdp reg scf scr search-ms searchconnector-ms settingcontent-ms sct shb shs \
    theme themepack udl url vbe vbs vhd vhdx vsix wcx website ws wsc wsf wsh xbap xll xnk library-ms accde ade adp application";

/// Scripts, which open only in an app known to edit them.
const SCRIPTS: &str = "ahk au3 bash cjs csx fish groovy js jl kts ksh lua mjs php phps pl pm ps1 ps1xml ps2 psc1 psc2 psd1 psm1 py pyc pyo pyw pyz pyzw r rb rbw sh tcl ts vb zsh";

const EDITORS: &str = "atom code code-insiders cursor devenv emacsclientw gvim idea64 kate nvim-qt notepad notepad++ notepad++64 phpstorm64 powershell_ise pycharm64 rider64 rubymine64 \
    runemacs rustrover64 sublime_text textpad vscodium webstorm64 windsurf wordpad zed";

/// Programs that run what they're given.
const RUNNERS: &str = "autohotkey autohotkeyu64 bash cmd conhost cscript deno bun dfsvc git-bash hh irb java javaw jp2launcher lua mintty mmc mshta msiexec node openconsole perl \
    php powershell pwsh py python python3 pythonw pyw pyw3 regedit regsvr32 rscript rterm ruby rubyw sh wish wperl wscript wsl wt zsh";

fn lists(list: &str, name: &str) -> bool {
    list.split_whitespace().any(|l| l == name)
}

/// Whether opening a file runs something: by its extension, what Windows
/// thinks of that, and the program and command its default app has.
fn runs_when_opened(extension: &str, is_dangerous: bool, program: Option<&str>, command: Option<&str>) -> bool {
    let extension = extension.to_lowercase();
    let program = program
        .map(|p| p.rsplit(['\\', '/']).next().unwrap_or(p).to_lowercase())
        .map(|p| p.strip_suffix(".exe").map(String::from).unwrap_or(p));
    // Visual Studio Code's insiders build has a space in its name.
    let program = program.map(|p| p.replace(" - ", "-"));
    let runs_itself = command.is_some_and(|c| c.trim_start().trim_start_matches('"').starts_with('%'));
    if lists(RUNNING, &extension) || runs_itself || program.as_deref().is_some_and(|p| lists(RUNNERS, p)) {
        return true;
    }
    // Windows calls scripts dangerous too, whatever opens them.
    (is_dangerous || lists(SCRIPTS, &extension)) && !program.as_deref().is_some_and(|p| lists(EDITORS, p))
}

/// What Windows knows of the default app for `.extension`.
fn association(extension: &str, what: ASSOCSTR) -> Option<String> {
    let kind = HSTRING::from(format!(".{extension}"));
    let mut buffer = vec![0u16; 2048];
    let mut length = buffer.len() as u32;
    let flags = ASSOCF_INIT_IGNOREUNKNOWN | ASSOCF_NOTRUNCATE;
    // SAFETY: the buffer is as long as is said, and outlives the call.
    unsafe { AssocQueryStringW(flags, what, &kind, windows::core::w!("open"), Some(PWSTR(buffer.as_mut_ptr())), &mut length) }.ok().ok()?;
    Some(String::from_utf16_lossy(&buffer[..(length as usize).saturating_sub(1).min(buffer.len())]))
}

/// Whether "Open with Default App" only shows the file at `path`. None when
/// it can't be read.
fn is_only_shown(path: &Path) -> Option<bool> {
    // What a link leads to, by the name Windows opens it with.
    let target = path.canonicalize().ok()?;
    if !target.is_file() {
        return Some(true);
    }
    let Some(extension) = target.extension() else { return Some(false) };
    let extension = extension.to_str().map(str::to_lowercase);
    let Some(extension) = extension else { return Some(true) };
    // SAFETY: the string outlives the call.
    let is_dangerous = unsafe { AssocIsDangerous(&HSTRING::from(format!(".{extension}"))) }.as_bool();
    let (program, command) = (association(&extension, ASSOCSTR_EXECUTABLE), association(&extension, ASSOCSTR_COMMAND));
    Some(runs_when_opened(&extension, is_dangerous, program.as_deref(), command.as_deref()))
}

pub fn open_or_reveal(path: &Path) {
    let Some(is_only_shown) = is_only_shown(path) else { return };
    // Explorer takes a comma outside quotes for the end of the path; a
    // file's name can't have a quote.
    let quoted = format!("\"{}\"", path.display());
    let argument = if is_only_shown { format!("/select,{quoted}") } else { quoted };
    if let Err(error) = std::process::Command::new("explorer.exe").raw_arg(argument).spawn() {
        log::error!("Explorer didn't start: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_would_run_is_only_shown() {
        let photos = Some(r"C:\Windows\System32\mspaint.exe");
        let code = Some(r"C:\Program Files\Microsoft VS Code\Code.exe");
        let python = Some(r"C:\Python\python.exe");
        let own = Some("\"%1\" %*");
        let cases = [
            ("an image", "png", false, photos, None, false),
            ("text with no app", "txt", false, None, None, false),
            ("a program", "EXE", true, None, own, true),
            ("a kind that runs itself", "foo", false, None, own, true),
            ("a kind an interpreter has", "foo", false, python, None, true),
            ("a shortcut an editor has", "lnk", true, code, None, true),
            ("a script Python has", "py", false, python, None, true),
            ("a script an editor has", "py", false, code, None, false),
            ("a script no app has", "ps1", true, None, None, true),
            ("a script an unknown app has", "sh", false, Some("C:\\x\\thing.exe"), None, true),
            ("one Windows calls dangerous", "foo", true, photos, None, true),
        ];
        for (case, extension, is_dangerous, program, command, runs) in cases {
            assert_eq!(runs_when_opened(extension, is_dangerous, program, command), runs, "{case}");
        }
    }

    #[test]
    fn files_are_judged_by_what_windows_would_open() {
        let dir = tempfile::tempdir().unwrap();
        for (name, is_shown) in [("run.bat", true), ("RUN.Cmd", true), ("notes.txt", false), ("LICENSE", false)] {
            std::fs::write(dir.path().join(name), "x").unwrap();
            assert_eq!(is_only_shown(&dir.path().join(name)), Some(is_shown), "{name}");
        }
        // Windows drops the dot at the end.
        assert_eq!(is_only_shown(&dir.path().join("run.bat.")), Some(true));
        assert_eq!(is_only_shown(dir.path()), Some(true));
        assert_eq!(is_only_shown(&dir.path().join("gone.txt")), None);
    }
}
