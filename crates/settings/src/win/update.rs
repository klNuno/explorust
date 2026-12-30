//! The guard's update, asked for and followed from threads of their own: the window never waits.
//! Nothing here runs while no update does.

use super::*;
use settings::update::{Found, Step as Work, found, progress, status};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::Mutex;
use std::time::Duration;
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};

const LOOK: Duration = Duration::from_millis(150);
/// An installation that writes nothing for this long, with no guard at work, is over.
const QUIET: Duration = Duration::from_secs(60);
/// The same once the guard's process has ended.
const LAST_WORD: Duration = Duration::from_secs(5);

static NEWS: Mutex<Option<Update>> = Mutex::new(None);

/// What [`WM_UPDATE`] announced.
pub(super) fn take() -> Option<Update> {
    NEWS.lock().ok()?.take()
}

fn tell(to: isize, update: Update) {
    if let Ok(mut news) = NEWS.lock() {
        *news = Some(update);
    }
    // SAFETY: a message without a payload to a window handle.
    let _ = unsafe { PostMessageW(Some(HWND(to as _)), WM_UPDATE, WPARAM(0), LPARAM(0)) };
}

/// Where explorust keeps its files.
pub(super) fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("explorust"))
}

/// Where the guard writes how far it is.
fn state() -> Option<PathBuf> {
    Some(folder()?.join("update.json"))
}

/// The version this window asked for: the installer may close the window before the end.
fn asked() -> Option<PathBuf> {
    Some(folder()?.join("update-to.txt"))
}

fn forget() {
    for file in [state(), asked()].into_iter().flatten() {
        let _ = std::fs::remove_file(file);
    }
}

fn thread(work: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name("settings-update".into()).spawn(work);
}

fn guard(path: &Path) -> Command {
    let mut command = Command::new(path);
    command.creation_flags(CREATE_NO_WINDOW.0).stdin(Stdio::null()).stderr(Stdio::null());
    command
}

/// Where the updates are as the window opens: the one just installed, the one going on, or a check.
pub(super) fn opened(hwnd: HWND, exe: &Path) -> Update {
    let text = |path: Option<PathBuf>| std::fs::read_to_string(path?).ok();
    let marker = text(asked());
    let file = if marker.is_some() && !(quiet(QUIET) && idle()) { text(state()) } else { None };
    match found(marker.as_deref(), env!("CARGO_PKG_VERSION"), file.as_deref()) {
        Found::Updated(version) => {
            forget();
            Update::Updated(version)
        }
        Found::Working(version) => {
            let (to, wanted) = (hwnd.0 as isize, version.clone());
            thread(move || follow(to, wanted, None));
            Update::Working { version, step: Work::Downloading, done: 0.0 }
        }
        Found::Nothing => {
            if marker.is_some() {
                forget();
            }
            check(hwnd, exe.with_file_name("explorust-guard.exe"));
            Update::Checking
        }
    }
}

/// Asks the guard for the latest version.
pub(super) fn check(hwnd: HWND, path: PathBuf) {
    let to = hwnd.0 as isize;
    thread(move || tell(to, answer(&path).map_or(Update::Failed(None), |text| status(&text))));
}

/// What it prints. It gives up on the network by itself, after ten seconds.
fn answer(path: &Path) -> Option<String> {
    let mut child = guard(path).arg("--update-status").stdout(Stdio::piped()).spawn().ok()?;
    let mut text = String::new();
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    Some(text)
}

/// Has the guard install `version`, and follows it.
pub(super) fn install(hwnd: HWND, path: PathBuf, version: String) {
    let to = hwnd.0 as isize;
    thread(move || {
        // What the last one left must not pass for this one.
        forget();
        if let Some(marker) = asked() {
            let _ = std::fs::write(marker, &version);
        }
        match guard(&path).args(["--update-install", &version]).stdout(Stdio::null()).spawn() {
            Ok(child) => follow(to, version, Some(child)),
            Err(e) => tell(to, Update::Failed(Some(e.to_string()))),
        }
    });
}

/// No guard holds its update lock. It keeps it while the administrator prompt or the installer is
/// up, for as long as they take, and writes nothing meanwhile.
fn idle() -> bool {
    // SAFETY: opened by name and closed at once; only whether it exists matters.
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, w!(r"Local\explorust-update")) } {
        Ok(lock) => {
            let _ = unsafe { CloseHandle(lock) };
            false
        }
        Err(_) => true,
    }
}

/// Nothing was written for this long.
fn quiet(long: Duration) -> bool {
    let written = state().and_then(|path| std::fs::metadata(path).ok()?.modified().ok()?.elapsed().ok());
    written.is_none_or(|ago| ago > long)
}

/// Reads the guard's file until it says how it ended, or nobody writes it any more.
fn follow(to: isize, version: String, mut child: Option<Child>) {
    let mut told = None;
    loop {
        // Asked first: what the guard wrote before it ended is still read.
        let ended = match &mut child {
            Some(child) => !matches!(child.try_wait(), Ok(None)) && quiet(LAST_WORD),
            None => quiet(QUIET) && idle(),
        };
        let now = state().and_then(|path| std::fs::read_to_string(path).ok()).and_then(|text| progress(&text, &version));
        match now {
            Some(news @ (Update::Updated(_) | Update::Failed(_) | Update::Cancelled(_))) => {
                // Kept after a success: the next window says it once.
                if !matches!(news, Update::Updated(_)) {
                    forget();
                }
                return tell(to, news);
            }
            _ if ended => {
                forget();
                return tell(to, Update::Failed(Some(String::new())));
            }
            Some(news) if told.as_ref() != Some(&news) => {
                tell(to, news.clone());
                told = Some(news);
            }
            _ => {}
        }
        std::thread::sleep(LOOK);
    }
}
