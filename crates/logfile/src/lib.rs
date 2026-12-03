//! The append-only log files of every explorust crate (`%LOCALAPPDATA%\explorust\<name>.log`),
//! with a size cap: once a file passes `CAP` bytes, it becomes `<name>.old.log` (replacing the
//! previous one) and a new file starts, so one noisy component keeps at most about twice the cap
//! on disk. Pure std, no Windows dependency, tested on any OS.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Size past which a log rolls over.
pub const CAP: u64 = 4 * 1024 * 1024;

/// Appends `text` to the log at `path`, rolling it over at `CAP`.
pub fn append(path: &Path, text: &[u8]) {
    append_capped(path, text, CAP);
}

/// `name.log` becomes `name.old.log`; any other name gets `.old` before its extension.
pub fn old_path(path: &Path) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = match path.extension() {
        Some(ext) => format!("{stem}.old.{}", ext.to_string_lossy()),
        None => format!("{stem}.old"),
    };
    path.with_file_name(name)
}

/// `append` with an explicit cap. The file is opened per call (several processes write some
/// logs), and the size read on the open handle decides the roll before the write.
pub fn append_capped(path: &Path, text: &[u8], cap: u64) {
    let open = || std::fs::OpenOptions::new().create(true).append(true).open(path);
    let Ok(mut f) = open() else {
        return;
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len > 0 && len + text.len() as u64 > cap {
        drop(f);
        // A rename that fails (another writer holds the file without delete sharing) keeps
        // appending to the current file rather than losing the line.
        let _ = std::fs::rename(path, old_path(path));
        let Ok(reopened) = open() else {
            return;
        };
        f = reopened;
    }
    let _ = f.write_all(text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("logfile-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn old_name_keeps_the_extension() {
        assert_eq!(old_path(Path::new("a/taskbar.log")), Path::new("a/taskbar.old.log"));
        assert_eq!(old_path(Path::new("a/notes")), Path::new("a/notes.old"));
    }

    #[test]
    fn rolls_over_past_the_cap_and_keeps_one_old_file() {
        let dir = scratch("roll");
        let log = dir.join("taskbar.log");
        let line = [b'x'; 40];
        for _ in 0..10 {
            append_capped(&log, &line, 100);
        }
        let len = std::fs::metadata(&log).unwrap().len();
        let old = std::fs::metadata(dir.join("taskbar.old.log")).unwrap().len();
        assert!(len <= 100, "current log {len} bytes");
        assert!(old <= 100, "old log {old} bytes");
        assert_eq!(len % 40, 0);
        let files = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(files, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_line_longer_than_the_cap_still_lands() {
        let dir = scratch("long");
        let log = dir.join("shell.log");
        append_capped(&log, &[b'y'; 300], 100);
        assert_eq!(std::fs::metadata(&log).unwrap().len(), 300);
        append_capped(&log, b"z", 100);
        assert_eq!(std::fs::metadata(&log).unwrap().len(), 1);
        assert_eq!(std::fs::metadata(dir.join("shell.old.log")).unwrap().len(), 300);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
