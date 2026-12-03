//! Logs this process leaves alone after a roll over that could neither rename nor empty them,
//! until `BACKOFF` has passed (no retry loop, no wait on the caller's thread).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a log that could neither roll over nor be emptied is left alone.
pub const BACKOFF: Duration = Duration::from_secs(10);

static BLOCKED: Mutex<Option<HashMap<PathBuf, Instant>>> = Mutex::new(None);

/// Whether the log at `path` is still left alone at `now`.
pub fn blocked(path: &Path, now: Instant) -> bool {
    let Ok(mut map) = BLOCKED.lock() else {
        return false;
    };
    let Some(map) = map.as_mut() else {
        return false;
    };
    match map.get(path) {
        Some(until) if now < *until => true,
        Some(_) => {
            map.remove(path);
            false
        }
        None => false,
    }
}

/// Leaves the log at `path` alone from `now` for `BACKOFF`.
pub fn block(path: &Path, now: Instant) {
    if let Ok(mut map) = BLOCKED.lock() {
        map.get_or_insert_with(HashMap::new).insert(path.to_owned(), now + BACKOFF);
    }
}
