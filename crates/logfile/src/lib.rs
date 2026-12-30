//! The append-only log files of every explorust crate (`%LOCALAPPDATA%\explorust\<name>.log`),
//! with a size cap: once a file passes `CAP` bytes, it becomes `<name>.old.log` (replacing the
//! previous one) and a new file starts, so one noisy component keeps at most about twice the cap
//! on disk. Pure std, no Windows dependency, tested on any OS.
//!
//! Several threads and processes write some logs (the shell, the taskbar thread, the guard), so
//! the length check, the roll over and the append run under an exclusive lock on `<name>.lock`
//! beside the log (`lock`). Logging never waits or sleeps on the caller's thread, which can be
//! the taskbar's message thread: a line that cannot take the lock right away is dropped, never
//! appended unlocked, and the count of dropped lines starts the next line written (`dropped`).
//!
//! When the roll over fails (a reader holds the log without delete sharing), the log is emptied
//! in place with a line saying so, so it never grows past the cap (`roll`); when even that fails,
//! lines are dropped and counted and the log is left alone for `BACKOFF` (`backoff`), then the
//! next write tries again.

mod backoff;
mod dropped;
mod lock;
mod roll;

use std::path::Path;
use std::time::Instant;

pub use backoff::BACKOFF;
pub use lock::lock_path;
pub use roll::old_path;

/// Size past which a log rolls over.
pub const CAP: u64 = 4 * 1024 * 1024;

/// Appends `text` to the log at `path`, rolling it over at `CAP`.
pub fn append(path: &Path, text: &[u8]) {
    append_capped(path, text, CAP);
}

/// `append` with an explicit cap. The file is opened per call (several processes write some
/// logs); the lock makes the size read, the roll over and the write one step.
pub fn append_capped(path: &Path, text: &[u8], cap: u64) {
    append_at(path, text, cap, Instant::now());
}

fn append_at(path: &Path, text: &[u8], cap: u64, now: Instant) {
    if backoff::blocked(path, now) {
        dropped::add(path, 1);
        return;
    }
    let Some(_held) = lock::try_take(path) else {
        dropped::add(path, 1);
        return;
    };
    // Another writer may have left the log alone while this one waited to run.
    if backoff::blocked(path, now) {
        dropped::add(path, 1);
        return;
    }
    let lost = dropped::take(path);
    let written = if lost == 0 {
        roll::write(path, text, cap)
    } else {
        let report = dropped::report(lost);
        let mut line = Vec::with_capacity(report.len() + text.len());
        line.extend_from_slice(report.as_bytes());
        line.extend_from_slice(text);
        roll::write(path, &line, cap)
    };
    if written.is_err() {
        backoff::block(path, now);
        dropped::add(path, lost + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs::OpenOptions;
    use std::path::PathBuf;
    use std::time::Duration;

    // Tests hold a writer between its size check and its roll over, to overlap another one there.
    thread_local! {
        static PAUSE_BEFORE_ROLL: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    pub(crate) fn pause_before_roll() {
        std::thread::sleep(Duration::from_millis(PAUSE_BEFORE_ROLL.get()));
    }

    /// Spawning a child process briefly shares an open lock file with it until the child's exec
    /// closes it (Unix), so a parallel test could see the lock busy and drop a line: the tests
    /// that count lines exactly run one at a time with the one that spawns processes.
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn scratch(name: &str) -> (Option<std::sync::MutexGuard<'static, ()>>, PathBuf) {
        // The thread test tolerates dropped lines.
        let guard = if name == "threads" { None } else { Some(SERIAL.lock().unwrap_or_else(|e| e.into_inner())) };
        let dir = std::env::temp_dir().join(format!("logfile-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (guard, dir)
    }

    fn logs(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "log")).count()
    }

    fn text(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn old_name_keeps_the_extension() {
        assert_eq!(old_path(Path::new("a/taskbar.log")), Path::new("a/taskbar.old.log"));
        assert_eq!(old_path(Path::new("a/notes")), Path::new("a/notes.old"));
        assert_eq!(lock_path(Path::new("a/taskbar.log")), Path::new("a/taskbar.lock"));
    }

    #[test]
    fn rolls_over_past_the_cap_and_keeps_one_old_file() {
        let (_serial, dir) = scratch("roll");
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
        let (_serial, dir) = scratch("long");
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

    /// The history the lock guarantees: both logs within the cap, every line whole (a numbered
    /// line or a `[log]` report), and each writer's lines in order.
    fn check_history(dir: &Path, name: &str, cap: u64) {
        let old = text(&dir.join(format!("{name}.old.log")));
        let cur = text(&dir.join(format!("{name}.log")));
        assert!(old.len() as u64 <= cap && !old.is_empty(), "old log {} bytes", old.len());
        assert!(cur.len() as u64 <= cap && !cur.is_empty(), "current log {} bytes", cur.len());
        let mut last: HashMap<String, usize> = HashMap::new();
        for s in old.split_inclusive('\n').chain(cur.split_inclusive('\n')) {
            if s.starts_with("[log] ") && s.ends_with("\r\n") {
                continue;
            }
            assert!(s.len() == 32 && s.ends_with(".\n") && s.starts_with('w'), "broken line {s:?}");
            let n: usize = s[5..10].parse().unwrap();
            let prev = last.insert(s[..3].to_owned(), n);
            assert!(prev.is_none_or(|p| p < n), "{} out of order: {prev:?} then {n}", &s[..3]);
        }
        assert_eq!(logs(dir), 2);
    }

    #[test]
    fn overlapping_threads_at_the_boundary_keep_the_history_and_whole_lines() {
        let (_serial, dir) = scratch("threads");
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
        let (_serial, dir) = scratch("held");
        let log = dir.join("start.log");
        let cap = 32 * 4;
        for n in 0..4 {
            append_capped(&log, &numbered(0, n), cap);
        }
        std::thread::scope(|s| {
            // Writer 1 finds the log full, then stalls before its roll over; writer 2 comes in,
            // finds the lock busy and drops its line rather than wait.
            s.spawn(|| {
                PAUSE_BEFORE_ROLL.set(30);
                append_capped(&log, &numbered(1, 0), cap);
            });
            std::thread::sleep(Duration::from_millis(10));
            append_capped(&log, &numbered(2, 0), cap);
        });
        append_capped(&log, &numbered(2, 1), cap);
        check_history(&dir, "start", cap);
        let w1 = String::from_utf8(numbered(1, 0)).unwrap();
        let w2 = String::from_utf8(numbered(2, 1)).unwrap();
        assert_eq!(text(&log), format!("{w1}{}{w2}", dropped::report(1)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A writer stuck holding the lock: the others neither wait nor append unlocked, so a full
    /// log stays at the cap, and the next line written says how many were lost.
    #[test]
    fn a_held_lock_drops_lines_at_once_and_keeps_a_full_log_bounded() {
        let (_serial, dir) = scratch("stuck");
        let log = dir.join("taskbar.log");
        let cap = 32 * 4;
        for n in 0..4 {
            append_capped(&log, &numbered(0, n), cap);
        }
        let full = text(&log);
        let holder = OpenOptions::new().create(true).truncate(false).write(true).open(lock_path(&log)).unwrap();
        holder.lock().unwrap();
        let start = Instant::now();
        for n in 0..10 {
            append_capped(&log, &numbered(1, n), cap);
        }
        let took = start.elapsed();
        assert!(took < Duration::from_millis(40), "10 busy writes took {took:?}");
        assert_eq!(text(&log), full);
        assert!(!dir.join("taskbar.old.log").exists());
        drop(holder);
        append_capped(&log, &numbered(1, 10), cap);
        assert_eq!(text(&dir.join("taskbar.old.log")), full);
        assert_eq!(text(&log), format!("{}{}", dropped::report(10), String::from_utf8(numbered(1, 10)).unwrap()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A lock file that cannot be opened (here a folder in its place) is no licence to append
    /// unlocked: lines are dropped and counted until it can be taken again.
    #[test]
    fn an_inaccessible_lock_drops_lines_instead_of_appending_unlocked() {
        let (_serial, dir) = scratch("nolock");
        let log = dir.join("taskbar.log");
        let cap = 32 * 4;
        for n in 0..4 {
            append_capped(&log, &numbered(0, n), cap);
        }
        let full = text(&log);
        std::fs::remove_file(lock_path(&log)).unwrap();
        std::fs::create_dir_all(lock_path(&log).join("busy")).unwrap();
        for n in 0..10 {
            append_capped(&log, &numbered(1, n), cap);
        }
        assert_eq!(text(&log), full);
        assert!(!dir.join("taskbar.old.log").exists());
        std::fs::remove_dir_all(lock_path(&log)).unwrap();
        append_capped(&log, &numbered(1, 10), cap);
        assert!(text(&log).starts_with(&dropped::report(10)), "{:?}", text(&log));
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
        let (_serial, dir) = scratch("procs");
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
        let (_serial, dir) = scratch("obstructed");
        let log = dir.join("taskbar.log");
        // A folder in place of the old log: the rename fails on every OS.
        std::fs::create_dir_all(dir.join("taskbar.old.log").join("busy")).unwrap();
        for n in 0..50 {
            append_capped(&log, &numbered(0, n), 200);
        }
        let text = text(&log);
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

    /// The roll over fails and so does the emptying (a read-only log): the line is dropped, the
    /// log is left alone for BACKOFF, and once writable again it is emptied with both reports
    /// and the newest line.
    #[cfg(unix)]
    #[test]
    fn a_log_that_cannot_be_emptied_is_left_alone_then_tried_again() {
        use std::os::unix::fs::PermissionsExt;
        let (_serial, dir) = scratch("readonly");
        let log = dir.join("taskbar.log");
        let cap = 32 * 4;
        for n in 0..4 {
            append_capped(&log, &numbered(0, n), cap);
        }
        let full = text(&log);
        std::fs::create_dir_all(dir.join("taskbar.old.log").join("busy")).unwrap();
        std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o444)).unwrap();
        let t0 = Instant::now();
        append_at(&log, &numbered(1, 0), cap, t0);
        assert!(backoff::blocked(&log, t0), "a log that could not be emptied is left alone");
        std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o644)).unwrap();
        append_at(&log, &numbered(1, 1), cap, t0 + Duration::from_secs(1));
        append_at(&log, &numbered(1, 2), cap, t0 + Duration::from_secs(2));
        assert_eq!(text(&log), full, "untouched during the backoff");
        append_at(&log, &numbered(1, 3), cap, t0 + BACKOFF);
        let now = text(&log);
        assert!(now.starts_with("[log] could not roll over"), "{now:?}");
        assert!(now.contains(&dropped::report(3)), "{now:?}");
        assert!(now.ends_with(&String::from_utf8(numbered(1, 3)).unwrap()), "{now:?}");
        assert!(now.len() as u64 <= 2 * cap);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_backoff_ends_after_its_time() {
        let path = Path::new("/explorust-test/never.log");
        let now = Instant::now();
        backoff::block(path, now);
        assert!(backoff::blocked(path, now));
        assert!(!backoff::blocked(path, now + BACKOFF));
        assert!(!backoff::blocked(path, now));
    }

    /// A reader that denies delete sharing, as a Windows log viewer can: the rename fails, the
    /// log is emptied in place (through a handle with write-data access) and keeps logging.
    #[cfg(windows)]
    #[test]
    fn a_reader_denying_delete_sharing_does_not_defeat_the_cap() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_serial, dir) = scratch("sharing");
        let log = dir.join("taskbar.log");
        append_capped(&log, &numbered(0, 0), 200);
        // FILE_SHARE_READ | FILE_SHARE_WRITE, no FILE_SHARE_DELETE.
        let reader = OpenOptions::new().read(true).share_mode(0x1 | 0x2).open(&log).unwrap();
        for n in 1..50 {
            append_capped(&log, &numbered(0, n), 200);
        }
        let now = text(&log);
        assert!(now.len() <= 400, "log grew to {} bytes", now.len());
        assert!(now.contains("[log] could not roll over"), "{now:?}");
        assert!(now.ends_with(&String::from_utf8(numbered(0, 49)).unwrap()), "{now:?}");
        assert!(!backoff::blocked(&log, Instant::now()));
        drop(reader);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
