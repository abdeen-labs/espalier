// The log for bug reports: what Espalier and its git calls did, by name,
// in a file that starts over at a megabyte with the one before it kept
// (RollingLogFile). It holds no file contents, messages, paths or tokens.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const LONGEST: u64 = 1024 * 1024;

struct FileLog {
    path: PathBuf,
    file: Mutex<Option<std::fs::File>>,
}

pub fn path() -> Option<PathBuf> {
    crate::store::data_dir().map(|d| d.join("logs").join("espalier.log"))
}

impl FileLog {
    fn write(&self, line: &str) {
        let Ok(mut file) = self.file.lock() else { return };
        if file.as_ref().and_then(|f| f.metadata().ok()).is_some_and(|m| m.len() > LONGEST) {
            // Closed first: Windows won't move an open file.
            *file = None;
            let _ = std::fs::rename(&self.path, self.path.with_extension("old.log"));
        }
        if file.is_none() {
            *file = std::fs::OpenOptions::new().create(true).append(true).open(&self.path).ok();
        }
        if let Some(file) = file.as_mut() {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

impl log::Log for FileLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target().starts_with("espalier") && metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            let now = jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S%.3fZ");
            self.write(&format!("{now} {} [{}] {}\r\n", record.level(), record.target(), record.args()));
        }
    }

    fn flush(&self) {}
}

/// Starts the log.
pub fn start() {
    let Some(path) = path() else { return };
    let Some(folder) = path.parent() else { return };
    if std::fs::create_dir_all(folder).is_err() {
        return;
    }
    if log::set_boxed_logger(Box::new(FileLog { path, file: Mutex::new(None) })).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
        log::info!("Espalier {} started on Windows ({})", env!("CARGO_PKG_VERSION"), std::env::consts::ARCH);
    }
    // A crash is logged by its place in the code; its message could name a
    // file or a branch.
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(at) = info.location() {
            log::error!("Crashed at {}:{}", at.file(), at.line());
            log::logger().flush();
        }
        default(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_log_starts_over_and_keeps_the_last_one() {
        let dir = tempfile::tempdir().unwrap();
        let log = FileLog { path: dir.path().join("espalier.log"), file: Mutex::new(None) };
        log.write(&"a".repeat(LONGEST as usize + 1));
        log.write("b");
        assert_eq!(std::fs::read_to_string(&log.path).unwrap(), "b");
        assert_eq!(std::fs::metadata(dir.path().join("espalier.old.log")).unwrap().len(), LONGEST + 1);
    }
}
