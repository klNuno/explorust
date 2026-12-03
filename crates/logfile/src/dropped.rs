//! Lines dropped per log (lock busy, log left alone, write failed), reported at the start of the
//! next line that gets written, so a gap in a log always says how many lines it lost.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static DROPPED: Mutex<Option<HashMap<PathBuf, u64>>> = Mutex::new(None);

/// Counts `n` more lines dropped from the log at `path`.
pub fn add(path: &Path, n: u64) {
    if let Ok(mut map) = DROPPED.lock() {
        *map.get_or_insert_with(HashMap::new).entry(path.to_owned()).or_default() += n;
    }
}

/// Takes the count of lines dropped from the log at `path` since the last line written.
pub fn take(path: &Path) -> u64 {
    DROPPED.lock().ok().and_then(|mut m| m.as_mut().and_then(|m| m.remove(path))).unwrap_or(0)
}

/// The line written before the next one when lines were dropped.
pub fn report(n: u64) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("[log] {n} line{s} dropped: the log was busy or could not be written\r\n")
}
