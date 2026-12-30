//! Finds Smooth ([`crate::smooth`]) and tells the bar when it starts, stops or changes its
//! settings. It holds the taskbar's place while it has a `Shell_TrayWnd` of its own, a hidden one
//! that takes the tray icons, beside its window `SmoothShellHost`, titled with its data folder.

use super::{log, notification_state, tray_settings};
use crate::appbar::Rect;
use crate::smooth::{Config, is_game, left_to, still_expected};
use std::cell::Cell;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, SetEvent, WaitForMultipleObjects};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, PostMessageW};
use windows_core::{HSTRING, PCWSTR, PWSTR, w};

thread_local! {
    /// Its tray window, whose end the bar's window events tell.
    static TRAY: Cell<isize> = const { Cell::new(0) };
}

/// Set by the shell before the bar exists: Windows starts Smooth with this session.
static STARTS: AtomicBool = AtomicBool::new(false);
/// The place is kept for a Smooth whose bar is not up, as the shell asks.
static AWAITED: AtomicBool = AtomicBool::new(false);

/// How long the place stays empty for a Smooth that does not come. Its bar was up 4 to 6 s after
/// ours in the slowest sign-ins seen.
pub const EXPECT_MS: u32 = 20_000;

pub fn starts_with_session() {
    STARTS.store(true, Ordering::Release);
}

pub fn is_awaited() -> bool {
    STARTS.load(Ordering::Acquire) || AWAITED.load(Ordering::Acquire)
}

/// Whether `window` is the tray window of the Smooth that runs.
pub fn is_tray(window: HWND) -> bool {
    !window.is_invalid() && TRAY.get() == window.0 as isize
}

/// Whether `window`, just created, is the one Smooth has with or without the taskbar's place.
pub fn is_host(window: HWND) -> bool {
    let mut class = [0u16; 32];
    // SAFETY: reads a class name into a local.
    let n = unsafe { GetClassNameW(window, &mut class) }.max(0) as usize;
    // SAFETY: a literal.
    class[..n] == *unsafe { HOST.as_wide() }
}

/// The class of the window that tells its data folder.
const HOST: PCWSTR = w!("SmoothShellHost");

#[derive(Clone, Debug, PartialEq)]
struct Found {
    pid: u32,
    /// Its tray window, 0 when it leaves the taskbar in place.
    tray: isize,
    dir: PathBuf,
}

/// Every window of `class`, with its process.
fn windows_of(class: PCWSTR) -> Vec<(HWND, u32)> {
    let (mut out, mut after) = (Vec::new(), None);
    // SAFETY: plain lookups over top-level windows.
    while let Ok(window) = unsafe { FindWindowExW(None, after, class, None) } {
        let mut pid = 0;
        // SAFETY: a plain query.
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        out.push((window, pid));
        after = Some(window);
    }
    out
}

/// Whether `window` belongs to a Smooth, seen before its tray window too.
pub fn owns(window: HWND) -> bool {
    let mut pid = 0;
    // SAFETY: a plain query; a window that is gone leaves 0.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    windows_of(HOST).iter().any(|host| host.1 == pid)
}

/// The Smooth that runs: the one that has the taskbar's place, else any other.
fn find() -> Option<Found> {
    let trays = windows_of(w!("Shell_TrayWnd"));
    let hosts = windows_of(HOST).into_iter().map(|(host, pid)| {
        let mut title = [0u16; 1024];
        // SAFETY: Windows itself answers with the title of another process's window.
        let n = unsafe { GetWindowTextW(host, &mut title) }.max(0) as usize;
        let tray = trays.iter().find(|t| t.1 == pid).map_or(0, |t| t.0.0 as isize);
        Found { pid, tray, dir: String::from_utf16_lossy(&title[..n]).into() }
    });
    hosts.max_by_key(|f| f.tray != 0)
}

/// The text of its settings, empty before it wrote any. None when the file could not be read now.
fn config_text(dir: &Path) -> Option<String> {
    match std::fs::read_to_string(dir.join("config.toml")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
        text => text.ok(),
    }
}

/// Where Smooth keeps its settings, known before it runs.
fn data_dir() -> Option<PathBuf> {
    std::env::var_os("SMOOTH_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|local| PathBuf::from(local).join("Smooth")))
}

/// The programs Windows has seen as games.
fn listed_games() -> Vec<String> {
    let mut out = Vec::new();
    let mut root = HKEY::default();
    // SAFETY: reads registry names into a local and closes the key it opened.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!(r"System\GameConfigStore\Children"), Some(0), KEY_READ, &mut root).is_err() {
            return out;
        }
        for i in 0.. {
            let mut name = [0u16; 64];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(root, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            out.extend(tray_settings::string(root, PCWSTR(name.as_ptr()), w!("MatchedExeFullPath")));
        }
        let _ = RegCloseKey(root);
    }
    out
}

/// Whether the fullscreen `window` is a game to Smooth.
fn game(window: HWND) -> bool {
    let mut pid = 0;
    // SAFETY: a plain query; a window that is gone leaves 0.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    notification_state::directdraw_exclusive()
        || shelldata::items::process_path(pid).is_some_and(|exe| is_game(&exe, listed_games().into_iter()))
}

#[derive(Default)]
pub struct Smooth {
    found: Option<Found>,
    config: Config,
    watch: Option<Watch>,
    /// What was published last, none after a start: an open Settings has still to hear it.
    keys: Cell<Option<u32>>,
    /// It starts with this session and its bar is not up yet.
    expected: bool,
}

impl Smooth {
    /// The first look, for a bar that is being created.
    pub fn at_start(bar: HWND, msg: u32) -> Smooth {
        let mut smooth = Smooth::default();
        smooth.refresh(bar, msg);
        // Without its file it never ran: it asks first whether to take the place.
        let settings = || data_dir().and_then(|dir| config_text(&dir)).filter(|text| !text.is_empty());
        if STARTS.swap(false, Ordering::AcqRel)
            && !smooth.in_place()
            && let Some(config) = settings().map(|text| Config::parse(&text)).filter(|config| config.replace_taskbar)
        {
            smooth.config = config;
            smooth.expect(true);
            log::line(&format!("smooth: starts with the session, its place is kept for {} s at most", EXPECT_MS / 1000));
        }
        smooth
    }

    /// Looks for it again; `bar` hears `msg` at its next change. True when something changed.
    pub fn refresh(&mut self, bar: HWND, msg: u32) -> bool {
        let found = find();
        let text = match &found {
            Some(f) => config_text(&f.dir),
            // Its settings are known before it runs.
            None if self.expected => None,
            None => Some(String::new()),
        };
        let config = text.as_deref().map_or(self.config, Config::parse);
        let now = found.as_ref().map(|f| f.tray != 0);
        let expected = still_expected(self.expected, self.found.is_some(), now, &config);
        if found == self.found && config == self.config && expected == self.expected {
            return false;
        }
        self.expect(expected);
        let watched = |f: &Option<Found>| f.as_ref().map(|f| (f.pid, f.dir.clone()));
        if watched(&found) != watched(&self.found) {
            self.watch = found.as_ref().and_then(|f| Watch::start(bar, msg, f, text.unwrap_or_default()));
        }
        TRAY.set(found.as_ref().map_or(0, |f| f.tray));
        (self.found, self.config) = (found, config);
        match &self.found {
            Some(f) => log::line(&format!("smooth: process {}, tray {:#x}, {:?}", f.pid, f.tray, self.config)),
            None => log::line("smooth: gone"),
        }
        true
    }

    /// Its bar runs in the taskbar's place.
    pub fn in_place(&self) -> bool {
        self.found.as_ref().is_some_and(|f| f.tray != 0)
    }

    pub fn expected(&self) -> bool {
        self.expected
    }

    fn expect(&mut self, yes: bool) {
        self.expected = yes;
        AWAITED.store(yes, Ordering::Release);
    }

    /// The taskbar's place is its own, or kept for it.
    pub fn has_place(&self) -> bool {
        self.in_place() || self.expected
    }

    /// It did not come in time. True when it was still expected.
    pub fn give_up(&mut self) -> bool {
        let was = self.expected;
        self.expect(false);
        was
    }

    pub fn strip(&self, monitor: Rect, dpi: u32, primary: bool) -> Rect {
        self.config.strip(monitor, dpi, primary)
    }

    /// Tells the keyboard hook which keys are Smooth's, and Settings whether the bar is aside.
    /// `cover`: the fullscreen window in front.
    pub fn publish_keys(&self, cmd: HWND, cover: Option<HWND>) {
        let keys = if self.found.is_some() { left_to(&self.config, self.in_place(), cover.is_some_and(game)) } else { 0 };
        if self.keys.replace(Some(keys)) != Some(keys) {
            bus::yielded::publish(cmd, keys);
        }
    }
}

/// A thread that waits for the end of its process and for changes of its settings, and tells the
/// bar. Dropped, it ends.
struct Watch {
    stop: Arc<OwnedHandle>,
}

impl Watch {
    /// `settings`: the text of its settings as the bar read them.
    fn start(bar: HWND, msg: u32, found: &Found, settings: String) -> Option<Watch> {
        // SAFETY: an unnamed event, closed with its last owner.
        let stop = Arc::new(unsafe { OwnedHandle::from_raw_handle(CreateEventW(None, true, false, None).ok()?.0) });
        let (bar, pid, dir, ends) = (bar.0 as usize, found.pid, found.dir.clone(), stop.clone());
        let thread = std::thread::Builder::new().name("smooth".into()).spawn(move || {
            // SAFETY: posts to the bar's window; a window that is gone only makes it fail.
            let tell = || drop(unsafe { PostMessageW(Some(HWND(bar as _)), msg, WPARAM(0), LPARAM(0)) });
            wait(HANDLE(ends.as_raw_handle()), pid, &dir, settings, tell);
        });
        thread.ok().map(|_| Watch { stop })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: signals an event this holds.
        let _ = unsafe { SetEvent(HANDLE(self.stop.as_raw_handle())) };
    }
}

fn wait(stop: HANDLE, pid: u32, dir: &Path, mut settings: String, tell: impl Fn()) {
    // SAFETY: handles this call opens and closes, waited on by this thread alone.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid);
        let changes = FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), false, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE);
        for e in [process.as_ref().err(), changes.as_ref().err()].into_iter().flatten() {
            log::line(&format!("smooth: not watched in full: {e}"));
        }
        let check = |settings: &mut String| match config_text(dir) {
            // Its notes and lists live in the same folder.
            Some(now) if now != *settings => {
                *settings = now;
                tell();
            }
            _ => {}
        };
        // It may have written them between the bar's reading and the watch.
        check(&mut settings);
        let handles: Vec<HANDLE> = [Some(stop), changes.as_ref().ok().copied(), process.as_ref().ok().copied()].into_iter().flatten().collect();
        loop {
            let i = WaitForMultipleObjects(&handles, false, INFINITE).0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            match handles.get(i) {
                Some(h) if Ok(*h) == changes => {
                    // Asked for the next change first: one made during the reading is told too.
                    let next = FindNextChangeNotification(*h);
                    check(&mut settings);
                    if next.is_err() {
                        break;
                    }
                }
                Some(h) if Ok(*h) == process => {
                    tell();
                    break;
                }
                _ => break,
            }
        }
        if let Ok(h) = process {
            let _ = CloseHandle(h);
        }
        if let Ok(h) = changes {
            let _ = FindCloseChangeNotification(h);
        }
    }
}
