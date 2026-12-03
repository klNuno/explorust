//! The sidecar lock `<name>.lock` that makes one writer at a time check, roll over and append a
//! log, across threads and processes (`File::try_lock`: `LockFileEx` with
//! `LOCKFILE_FAIL_IMMEDIATELY` on Windows, `flock` with `LOCK_NB` elsewhere; the system drops it
//! when the handle closes or the writer dies). Never waited for: the caller can be a message
//! thread, so a busy lock means the line is dropped.

use std::fs::{File, OpenOptions};
use std::path::Path;

/// The lock file of a log: `name.log` is locked through `name.lock`.
pub fn lock_path(path: &Path) -> std::path::PathBuf {
    path.with_extension("lock")
}

/// The held lock, released when dropped.
pub struct Held(#[allow(dead_code)] File);

/// Takes the log's lock if it is free right now; `None` when another writer holds it or the
/// sidecar cannot be opened.
pub fn try_take(path: &Path) -> Option<Held> {
    let f = OpenOptions::new().create(true).truncate(false).write(true).open(lock_path(path)).ok()?;
    f.try_lock().ok()?;
    Some(Held(f))
}
