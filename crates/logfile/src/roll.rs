//! One locked write: the size check, the roll over to `<name>.old.log` and the append. Called
//! only with the log's lock held.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

/// `name.log` becomes `name.old.log`; any other name gets `.old` before its extension.
pub fn old_path(path: &Path) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = match path.extension() {
        Some(ext) => format!("{stem}.old.{}", ext.to_string_lossy()),
        None => format!("{stem}.old"),
    };
    path.with_file_name(name)
}

/// Appends `line` in one write, first rolling the log over when `line` would take it past `cap`.
/// A log that cannot be renamed (a reader holds it without delete sharing) is emptied in place
/// with a line saying so; an error means the line was not written.
pub fn write(path: &Path, line: &[u8], cap: u64) -> std::io::Result<()> {
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut out = Vec::new();
    if len > 0 && len + line.len() as u64 > cap {
        #[cfg(test)]
        crate::tests::pause_before_roll();
        if let Err(e) = std::fs::rename(path, old_path(path)) {
            empty(path)?;
            out.extend_from_slice(format!("[log] could not roll over to {}: {e}; emptied instead\r\n", old_path(path).display()).as_bytes());
        }
    }
    out.extend_from_slice(line);
    OpenOptions::new().create(true).append(true).open(path)?.write_all(&out)
}

/// Empties the log through a handle with write-data access: an append-only handle lacks
/// `FILE_WRITE_DATA`, which `SetFileInformationByHandle(FileEndOfFileInfo)` needs on Windows.
fn empty(path: &Path) -> std::io::Result<()> {
    OpenOptions::new().write(true).open(path)?.set_len(0)
}
