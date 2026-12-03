//! The append-only log files of every explorust crate (`%LOCALAPPDATA%\explorust\<name>.log`),
//! with a size cap: once a file passes `CAP` bytes, it becomes `<name>.old.log` (replacing the
//! previous one) and a new file starts, so one noisy component keeps at most about twice the cap
//! on disk. Pure std, no Windows dependency, tested on any OS.
//!
//! Several threads and processes write some logs (the shell, the taskbar thread, the guard), so
//! the length check, the roll over and the append run under an exclusive lock on `<name>.lock`
//! beside the log (`File::try_lock`: `LockFileEx` on Windows, `flock` elsewhere; the system drops
//! it when a writer dies). Each line goes out in one write while the lock is held. A writer waits
//! at most `LOCK_WAIT` for it, then appends without rolling over.
//!
//! When the roll over fails (a reader holds the log without delete sharing), the log is emptied
//! in place with a line saying so, so it never grows past the cap; when even that fails, lines
//! are dropped and the log is not touched again for `BACKOFF` (no retry loop and no wait on the
//! caller's thread, which can be the taskbar's message thread), then the next write tries again.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Size past which a log rolls over.
pub const CAP: u64 = 4 * 1024 * 1024;

/// How long a log that could neither roll over nor be emptied is left alone.
pub const BACKOFF: Duration = Duration::from_secs(10);

/// The longest wait for another writer to finish its line.
pub const LOCK_WAIT: Duration = Duration::from_millis(50);

/// Logs this process left alone after a failed roll over, until the instant given.
static BLOCKED: Mutex<Option<HashMap<PathBuf, Instant>>> = Mutex::new(None);

/// Appends `text` to the log at `path`, rolling it over at `CAP`.
pub fn append(path: &Path, text: &[u8]) {
    append_capped(path, text, CAP);
}

/// `name.log` becomes `name.old.log`; any other name gets `.old` before its extension.
pub fn old_path(path: &Path) -> PathBuf {
    with_suffix(path, "old")
}

/// The lock file of a log: `name.log` is locked through `name.lock`.
pub fn lock_path(path: &Path) -> PathBuf {
    path.with_extension("lock")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = match path.extension() {
        Some(ext) => format!("{stem}.{suffix}.{}", ext.to_string_lossy()),
        None => format!("{stem}.{suffix}"),
    };
    path.with_file_name(name)
}

/// `append` with an explicit cap. The file is opened per call (several processes write some
/// logs); the lock makes the size read, the roll over and the write one step.
pub fn append_capped(path: &Path, text: &[u8], cap: u64) {
    if blocked(path, Instant::now()) {
        return;
    }
    let lock = OpenOptions::new().create(true).truncate(false).write(true).open(lock_path(path)).ok();
    let held = lock.as_ref().is_some_and(take_lock);
    let open = || OpenOptions::new().create(true).append(true).open(path);
    let Ok(mut f) = open() else {
        return;
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut line = Vec::new();
    // Without the lock (a read-only folder, or a writer stuck holding it), the line is appended
    // but the log is not rolled over: that takes the lock.
    if held && len > 0 && len + text.len() as u64 > cap {
        drop(f);
        #[cfg(test)]
        std::thread::sleep(Duration::from_millis(PAUSE_BEFORE_ROLL.get()));
        match std::fs::rename(path, old_path(path)) {
            Ok(()) => {
                let Ok(reopened) = open() else {
                    return;
                };
                f = reopened;
            }
            Err(e) => {
                // Rule: a log that cannot roll over starts again empty, saying why; one that
                // cannot be emptied either is left alone for BACKOFF and the line is dropped.
                let Ok(reopened) = open() else {
                    block(path);
                    return;
                };
                f = reopened;
                if f.set_len(0).is_err() {
                    block(path);
                    return;
                }
                line.extend_from_slice(format!("[log] could not roll over to {}: {e}; emptied instead\r\n", old_path(path).display()).as_bytes());
            }
        }
    }
    line.extend_from_slice(text);
    let _ = f.write_all(&line);
}

/// The log's lock, waited for at most `LOCK_WAIT`: writers hold it for one size check and one
/// write, so a longer wait means a stuck process, and the caller can be a message thread.
fn take_lock(f: &std::fs::File) -> bool {
    let start = Instant::now();
    loop {
        match f.try_lock() {
            Ok(()) => return true,
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < LOCK_WAIT => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return false,
        }
    }
}

fn blocked(path: &Path, now: Instant) -> bool {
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

fn block(path: &Path) {
    if let Ok(mut map) = BLOCKED.lock() {
        map.get_or_insert_with(HashMap::new).insert(path.to_owned(), Instant::now() + BACKOFF);
    }
}

// Tests hold a writer between its size check and its roll over, to overlap another one there.
#[cfg(test)]
thread_local! {
    static PAUSE_BEFORE_ROLL: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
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

    fn logs(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "log")).count()
    }

    #[test]
    fn old_name_keeps_the_extension() {
        assert_eq!(old_path(Path::new("a/taskbar.log")), Path::new("a/taskbar.old.log"));
        assert_eq!(old_path(Path::new("a/notes")), Path::new("a/notes.old"));
        assert_eq!(lock_path(Path::new("a/taskbar.log")), Path::new("a/taskbar.lock"));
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
        assert_eq!(logs(&dir), 2);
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

    /// 32-byte lines naming their writer and sequence number.
    fn numbered(writer: usize, n: usize) -> Vec<u8> {
        let mut s = format!("w{writer:02} n{n:05} ");
        while s.len() < 31 {
            s.push('.');
        }
        s.push('\n');
        s.into_bytes()
    }

    /// The history the lock guarantees: the old log is exactly full (the cap holds 4 lines),
    /// the current one at most full, every line whole, and each writer's lines in order.
    fn check_history(dir: &Path, name: &str, cap: u64) {
        let log = dir.join(format!("{name}.log"));
        let old = std::fs::read(dir.join(format!("{name}.old.log"))).unwrap();
        let cur = std::fs::read(&log).unwrap();
        assert_eq!(old.len() as u64, cap, "old log {} bytes", old.len());
        assert!(cur.len() as u64 <= cap && !cur.is_empty(), "current log {} bytes", cur.len());
        let mut last: HashMap<String, usize> = HashMap::new();
        for chunk in old.chunks(32).chain(cur.chunks(32)) {
            let s = std::str::from_utf8(chunk).unwrap();
            assert!(chunk.len() == 32 && s.ends_with(".\n") && s.starts_with('w'), "broken line {s:?}");
            let n: usize = s[5..10].parse().unwrap();
            let prev = last.insert(s[..3].to_owned(), n);
            assert!(prev.is_none_or(|p| p < n), "{} out of order: {prev:?} then {n}", &s[..3]);
        }
        assert_eq!(logs(dir), 2);
    }

    #[test]
    fn overlapping_threads_at_the_boundary_keep_the_history_and_whole_lines() {
        let dir = scratch("threads");
        let log = dir.join("taskbar.log");
        let cap = 32 * 4;
        std::thread::scope(|s| {
            for w in 0..16 {
                let log = &log;
                s.spawn(move || {
                    for n in 0..1000 {
                        append_capped(log, &numbered(w, n), cap);
                    }
                });
            }
        });
        check_history(&dir, "taskbar", cap);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_writer_held_at_the_boundary_does_not_roll_over_the_new_log() {
        let dir = scratch("held");
        let log = dir.join("start.log");
        let cap = 32 * 4;
        for n in 0..4 {
            append_capped(&log, &numbered(0, n), cap);
        }
        std::thread::scope(|s| {
            // Writer 1 finds the log full, then stalls before its roll over (less than LOCK_WAIT);
            // writer 2 comes in.
            s.spawn(|| {
                PAUSE_BEFORE_ROLL.set(30);
                append_capped(&log, &numbered(1, 0), cap);
            });
            std::thread::sleep(Duration::from_millis(10));
            append_capped(&log, &numbered(2, 0), cap);
        });
        check_history(&dir, "start", cap);
        let cur = std::fs::read_to_string(&log).unwrap();
        assert_eq!(cur.len(), 64, "{cur:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Run by `overlapping_processes_at_the_boundary_keep_the_history`, once per child process.
    #[test]
    fn child_writer() {
        let (Some(path), Some(w)) = (std::env::var_os("LOGFILE_CHILD_LOG"), std::env::var_os("LOGFILE_CHILD_ID")) else {
            return;
        };
        let w: usize = w.to_string_lossy().parse().unwrap();
        for n in 0..1000 {
            append_capped(Path::new(&path), &numbered(w, n), 32 * 4);
        }
    }

    #[test]
    fn overlapping_processes_at_the_boundary_keep_the_history() {
        let dir = scratch("procs");
        let log = dir.join("guard.log");
        let exe = std::env::current_exe().unwrap();
        let children: Vec<_> = (0..8)
            .map(|w| {
                std::process::Command::new(&exe)
                    .args(["--exact", "tests::child_writer", "--test-threads=1"])
                    .env("LOGFILE_CHILD_LOG", &log)
                    .env("LOGFILE_CHILD_ID", w.to_string())
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .unwrap()
            })
            .collect();
        for mut c in children {
            assert!(c.wait().unwrap().success());
        }
        check_history(&dir, "guard", 32 * 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_obstructed_roll_over_empties_the_log_instead_of_growing_it() {
        let dir = scratch("obstructed");
        let log = dir.join("taskbar.log");
        // A folder in place of the old log: the rename fails on every OS.
        std::fs::create_dir_all(dir.join("taskbar.old.log").join("busy")).unwrap();
        for n in 0..50 {
            append_capped(&log, &numbered(0, n), 200);
        }
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.len() <= 200 + 200, "log grew to {} bytes", text.len());
        assert!(text.starts_with("[log] could not roll over"), "{text:?}");
        assert!(text.ends_with(&String::from_utf8(numbered(0, 49)).unwrap()));
        // The obstruction goes: the next roll over renames as usual.
        std::fs::remove_dir_all(dir.join("taskbar.old.log")).unwrap();
        for n in 50..60 {
            append_capped(&log, &numbered(0, n), 200);
        }
        assert!(std::fs::metadata(dir.join("taskbar.old.log")).unwrap().is_file());
        assert!(std::fs::metadata(&log).unwrap().len() <= 200);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_log_that_cannot_be_emptied_is_left_alone_then_tried_again() {
        let path = Path::new("/explorust-test/never.log");
        block(path);
        assert!(blocked(path, Instant::now()));
        assert!(!blocked(path, Instant::now() + BACKOFF));
        assert!(!blocked(path, Instant::now()));
    }

    /// A reader that denies delete sharing, as a Windows log viewer can: the rename fails, the
    /// log is emptied in place instead of growing.
    #[cfg(windows)]
    #[test]
    fn a_reader_denying_delete_sharing_does_not_defeat_the_cap() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = scratch("sharing");
        let log = dir.join("taskbar.log");
        append_capped(&log, &numbered(0, 0), 200);
        // FILE_SHARE_READ | FILE_SHARE_WRITE, no FILE_SHARE_DELETE.
        let _reader = OpenOptions::new().read(true).share_mode(0x1 | 0x2).open(&log).unwrap();
        for n in 1..50 {
            append_capped(&log, &numbered(0, n), 200);
        }
        assert!(std::fs::metadata(&log).unwrap().len() <= 400);
        drop(_reader);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
