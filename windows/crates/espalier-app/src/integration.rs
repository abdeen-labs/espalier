// Espalier's place in Windows, for this user: the apps links open in
// (GitHubDesktopLinks.swift) and the command line tool
// (CommandLineToolInstaller.swift). Only the user turns either on. A test
// run writes to a key of its own.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use windows_registry::{Type, Value, CURRENT_USER};

use crate::links::DESKTOP_SCHEMES;

type Failure = String;

/// The part of the registry changes are made in.
#[derive(Clone, Debug)]
pub struct Place {
    root: String,
}

impl Place {
    pub fn current() -> Self {
        Self { root: if crate::is_test_run() { "Software\\Espalier-test\\".into() } else { String::new() } }
    }

    fn scheme(&self, scheme: &str) -> String {
        format!("{}Software\\Classes\\{scheme}", self.root)
    }

    fn environment(&self) -> String {
        format!("{}Environment", self.root)
    }

    fn handler(&self, scheme: &str) -> Option<String> {
        CURRENT_USER.open(format!("{}\\shell\\open\\command", self.scheme(scheme))).ok()?.get_string("").ok().filter(|c| !c.is_empty())
    }

    fn set_handler(&self, scheme: &str, command: &str) -> windows::core::Result<()> {
        let key = CURRENT_USER.create(self.scheme(scheme))?;
        key.set_string("", format!("URL:{scheme}"))?;
        key.set_string("URL Protocol", "")?;
        CURRENT_USER.create(format!("{}\\shell\\open\\command", self.scheme(scheme)))?.set_string("", command)
    }

    /// Gives GitHub Desktop's links to `program`, keeping in `previous` the
    /// commands that had them. Also takes them back: GitHub Desktop makes
    /// itself their app each time it starts.
    pub fn take_desktop_links(&self, program: &Path, previous: &mut BTreeMap<String, String>) -> Result<(), Failure> {
        let own = format!("\"{}\" \"%1\"", program.display());
        for scheme in DESKTOP_SCHEMES {
            let handler = self.handler(scheme);
            if handler.as_ref() == Some(&own) {
                continue;
            }
            self.set_handler(scheme, &own).map_err(|e| format!("Couldn't set Espalier to open GitHub Desktop links. {}", e.message()))?;
            // Another copy of Espalier isn't an app to go back to.
            if let Some(command) = handler.filter(|c| !is_espalier(c)) {
                previous.insert(scheme.into(), command);
            }
        }
        Ok(())
    }

    /// Gives the links back to the apps that had them.
    pub fn return_desktop_links(&self, previous: &mut BTreeMap<String, String>) -> Result<(), Failure> {
        for scheme in DESKTOP_SCHEMES {
            // Another app took them since.
            if self.handler(scheme).is_some_and(|c| is_espalier(&c)) {
                let returned = match previous.get(scheme) {
                    Some(command) => self.set_handler(scheme, command),
                    None => CURRENT_USER.remove_tree(self.scheme(scheme)),
                };
                returned.map_err(|e| format!("Couldn't set GitHub Desktop to open its links again. {}", e.message()))?;
            }
            previous.remove(scheme);
        }
        Ok(())
    }

    /// Adds `folder` to the user's Path, which new terminals use. Every
    /// other entry stays as it's written.
    pub fn add_to_path(&self, folder: &Path) -> Result<(), Failure> {
        let failed = |e: windows::core::Error| format!("Couldn't change your Path. {}", e.message());
        let key = CURRENT_USER.create(self.environment()).map_err(failed)?;
        let folder = folder.to_string_lossy();
        let (path, kind) = match key.get_value("Path") {
            Ok(value) => {
                let kind = value.ty();
                (String::try_from(value).map_err(failed)?, kind)
            }
            // Not there, rather than there and unreadable.
            Err(e) if e.code() == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.to_hresult() => (String::new(), Type::ExpandString),
            Err(e) => return Err(failed(e)),
        };
        if !matches!(kind, Type::String | Type::ExpandString) {
            return Err("Your Path isn't text, so Espalier left it as it is.".into());
        }
        let Some(path) = path_with(&path, &folder) else { return Ok(()) };
        let mut value = Value::from(path.as_str());
        value.set_ty(kind);
        key.set_value("Path", &value).map_err(failed)?;
        if self.root.is_empty() {
            announce_environment();
        }
        Ok(())
    }
}

fn is_espalier(command: &str) -> bool {
    let program = command.trim_start().strip_prefix('"').and_then(|rest| rest.split('"').next()).unwrap_or(command);
    Path::new(program).file_name().is_some_and(|name| name.to_string_lossy().to_lowercase().starts_with("espalier"))
}

/// Hands a link Espalier can't open to the app that had such links; false
/// when none did.
pub fn pass_on(link: &str, previous: &BTreeMap<String, String>) -> bool {
    let scheme = link.split("://").next().unwrap_or_default().to_lowercase();
    let Some(command) = previous.get(&scheme) else { return false };
    let mut words = words(command).into_iter();
    let Some(program) = words.next() else { return false };
    std::process::Command::new(program).args(words.map(|w| w.replace("%1", link))).spawn().is_ok()
}

/// A command's words, as its quotes group them.
fn words(command: &str) -> Vec<String> {
    let (mut words, mut quoted) = (vec![String::new()], false);
    for c in command.chars() {
        match c {
            '"' => quoted = !quoted,
            ' ' if !quoted => words.push(String::new()),
            c => words.last_mut().expect("starts with one").push(c),
        }
    }
    words.retain(|w| !w.is_empty());
    words
}

/// `path` with `folder` at its end, or None when it has it.
fn path_with(path: &str, folder: &str) -> Option<String> {
    let same = |entry: &str| entry.trim().trim_matches('"').trim_end_matches('\\').eq_ignore_ascii_case(folder.trim_end_matches('\\'));
    if path.split(';').any(same) {
        return None;
    }
    let separator = if path.is_empty() || path.ends_with(';') { "" } else { ";" };
    Some(format!("{path}{separator}{folder}"))
}

/// Tells running programs the environment changed, so terminals opened from
/// now on have it.
fn announce_environment() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendNotifyMessageW, HWND_BROADCAST, WM_SETTINGCHANGE};
    // Lives as long as the program: the message is read later.
    static NAME: std::sync::LazyLock<Vec<u16>> = std::sync::LazyLock::new(|| "Environment\0".encode_utf16().collect());
    unsafe { _ = SendNotifyMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(NAME.as_ptr() as isize)) };
}

/// The folder of the command line tool that comes with this copy.
pub fn tool_folder() -> Option<PathBuf> {
    let folder = std::env::current_exe().ok()?.parent()?.join("bin");
    folder.join("espalier.exe").is_file().then_some(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key only this test has, removed after it.
    struct Scratch(Place);

    impl Scratch {
        fn new(name: &str) -> Self {
            Self(Place { root: format!("Software\\Espalier-unit-tests\\{}-{name}\\", std::process::id()) })
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = CURRENT_USER.remove_tree(self.0.root.trim_end_matches('\\'));
        }
    }

    #[test]
    fn desktop_links_go_back_to_the_app_that_had_them() {
        let scratch = Scratch::new("links");
        let place = &scratch.0;
        let [first, second] = DESKTOP_SCHEMES;
        let desktop = "\"C:\\Desktop\\GitHubDesktop.exe\" --protocol-launcher \"%1\"";
        place.set_handler(first, desktop).unwrap();
        let mut previous = BTreeMap::new();
        let program = Path::new("C:\\Apps\\espalier.exe");

        place.take_desktop_links(program, &mut previous).unwrap();
        assert_eq!(place.handler(first).as_deref(), Some("\"C:\\Apps\\espalier.exe\" \"%1\""));
        // Again, as at the next start, and from another copy.
        place.take_desktop_links(program, &mut previous).unwrap();
        place.take_desktop_links(Path::new("D:\\espalier.exe"), &mut previous).unwrap();

        place.return_desktop_links(&mut previous).unwrap();
        assert_eq!(place.handler(first).as_deref(), Some(desktop));
        assert_eq!(place.handler(second), None);
        assert!(CURRENT_USER.open(place.scheme(second)).is_err());
        assert!(previous.is_empty());
    }

    #[test]
    fn a_commands_quotes_group_its_words() {
        let command = "\"C:\\Program Files\\Desktop.exe\"  --protocol-launcher \"%1\"";
        assert_eq!(words(command), ["C:\\Program Files\\Desktop.exe", "--protocol-launcher", "%1"]);
    }

    #[test]
    fn links_another_app_took_stay_with_it() {
        let scratch = Scratch::new("taken");
        let place = &scratch.0;
        let mut previous = BTreeMap::new();
        place.take_desktop_links(Path::new("C:\\Apps\\espalier.exe"), &mut previous).unwrap();
        place.set_handler(DESKTOP_SCHEMES[0], "\"C:\\Other.exe\" \"%1\"").unwrap();
        place.return_desktop_links(&mut previous).unwrap();
        assert_eq!(place.handler(DESKTOP_SCHEMES[0]).as_deref(), Some("\"C:\\Other.exe\" \"%1\""));
    }

    #[test]
    fn the_path_keeps_its_entries_and_its_type() {
        let scratch = Scratch::new("path");
        let place = &scratch.0;
        let folder = Path::new("C:\\Apps\\Espalier\\bin");
        let read = || {
            let value = CURRENT_USER.open(place.environment()).unwrap().get_value("Path").unwrap();
            (value.ty(), String::try_from(value).unwrap())
        };
        // Without a Path yet.
        place.add_to_path(folder).unwrap();
        assert_eq!(read(), (Type::ExpandString, "C:\\Apps\\Espalier\\bin".into()));

        for (kind, before, after) in [
            (Type::ExpandString, "%USERPROFILE%\\bin;C:\\caf\u{e9}", "%USERPROFILE%\\bin;C:\\caf\u{e9};C:\\Apps\\Espalier\\bin"),
            (Type::String, "C:\\one;;C:\\two;", "C:\\one;;C:\\two;C:\\Apps\\Espalier\\bin"),
            (Type::String, "c:\\apps\\espalier\\BIN\\;C:\\two", "c:\\apps\\espalier\\BIN\\;C:\\two"),
        ] {
            let mut value = Value::from(before);
            value.set_ty(kind);
            CURRENT_USER.create(place.environment()).unwrap().set_value("Path", &value).unwrap();
            place.add_to_path(folder).unwrap();
            assert_eq!(read(), (kind, after.into()), "{before}");
        }
    }

    #[test]
    fn a_path_that_isnt_text_is_left_alone() {
        let scratch = Scratch::new("binary");
        let place = &scratch.0;
        let mut value = Value::from("C:\\one");
        value.set_ty(Type::Bytes);
        CURRENT_USER.create(place.environment()).unwrap().set_value("Path", &value).unwrap();
        assert!(place.add_to_path(Path::new("C:\\bin")).is_err());
        assert_eq!(CURRENT_USER.open(place.environment()).unwrap().get_value("Path").unwrap().ty(), Type::Bytes);
    }
}
