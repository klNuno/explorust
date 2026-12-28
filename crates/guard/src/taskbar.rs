//! Who owns the session's taskbar (`Shell_TrayWnd`) and whether it answers. The guard's taskbar
//! watchdog asks explorust's; the fallback and the uninstall wait for explorer's before they say
//! Windows is back.

use crate::app_host::WINDOWS_HOST;
use crate::policy::{ANSWER_WITHIN, Probe};
use crate::proc::Child;
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, FindWindowExW, GWL_STYLE, GetClassNameW, GetShellWindow, GetWindowLongW, GetWindowThreadProcessId, IsWindowVisible,
    SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_NULL, WS_VISIBLE,
};
use windows::core::{BOOL, PCWSTR, PWSTR, w};

/// Every `Shell_TrayWnd` with its process id.
fn trays() -> Vec<(HWND, u32)> {
    windows_of(w!("Shell_TrayWnd"))
}

/// Every top-level window of `class` with its process id.
fn windows_of(class: PCWSTR) -> Vec<(HWND, u32)> {
    let mut out = Vec::new();
    let mut after: Option<HWND> = None;
    // SAFETY: window lookups; a stale handle only fails them.
    unsafe {
        while let Ok(h) = FindWindowExW(None, after, class, None) {
            if h.is_invalid() {
                break;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            out.push((h, pid));
            after = Some(h);
        }
    }
    out
}

pub fn answers(h: HWND, within: Duration) -> bool {
    let mut out = 0usize;
    // SAFETY: a bounded send of a message every window accepts.
    let r = unsafe { SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, within.as_millis() as u32, Some(&mut out)) };
    r.0 != 0
}

pub fn image_path(pid: u32) -> Option<String> {
    // SAFETY: the query handle is closed after it is used.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let image = process_image_path(handle);
    let _ = unsafe { CloseHandle(handle) };
    image
}

pub(crate) fn process_image_path(handle: HANDLE) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: the caller holds the process handle, and the buffer has the stated size.
    unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

/// Asks explorust's (`pid`) taskbar window for an answer.
pub fn probe(pid: u32) -> Probe {
    match trays().into_iter().find(|(_, p)| *p == pid) {
        None => Probe::Missing,
        Some((h, _)) if answers(h, ANSWER_WITHIN) => Probe::Answered,
        Some(_) => Probe::NoAnswer,
    }
}

/// The pid of an explorer.exe whose taskbar answers, if any.
pub fn explorer() -> Option<u32> {
    explorer_except(None)
}

pub fn explorer_except(retiring: Option<u32>) -> Option<u32> {
    trays()
        .into_iter()
        .find(|(h, pid)| {
            retiring != Some(*pid)
                && image_path(*pid).is_some_and(|path| path.rsplit('\\').next().is_some_and(|name| name.eq_ignore_ascii_case("explorer.exe")))
                && answers(*h, Duration::from_secs(2))
        })
        .map(|(_, pid)| pid)
}

pub fn explorer_window() -> Option<(HWND, u32)> {
    explorer_window_except(None)
}

pub fn explorer_window_except(excluded: Option<u32>) -> Option<(HWND, u32)> {
    trays().into_iter().find(|(_, pid)| Some(*pid) != excluded && is_explorer(*pid))
}

pub fn explorer_window_for(pid: u32) -> Option<HWND> {
    tray_for(pid).filter(|_| is_explorer(pid))
}

pub fn is_explorer(pid: u32) -> bool {
    image_path(pid).is_some_and(|path| path.eq_ignore_ascii_case(&crate::supervise::explorer_path().to_string_lossy()))
}

/// The installed shell's taskbar owner. A dev shell launched elsewhere would reload its own exe.
pub fn explorust(exe: &Path) -> Option<u32> {
    let expected = exe.to_string_lossy();
    trays().into_iter().find_map(|(_, pid)| {
        image_path(pid).filter(|path| path.eq_ignore_ascii_case(&expected)).map(|_| pid)
    })
}

/// A registered desktop can have an owner before its taskbar appears.
fn desktop_window_owner() -> Option<u32> {
    let mut pid = 0;
    // SAFETY: only query the PID of the desktop window Windows currently publishes.
    unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

pub fn tray_for(pid: u32) -> Option<HWND> {
    trays().into_iter().find_map(|(window, owner)| (owner == pid).then_some(window))
}

pub fn owns_tray(pid: u32) -> bool {
    tray_for(pid).is_some()
}

/// True when some taskbar window exists, whoever owns it.
pub fn any() -> bool {
    !trays().is_empty()
}

/// Which process holds the desktop: the owner of its window, or of a taskbar while there is none.
/// Windows' app host registers that window for the explorust that started it, whose taskbar tells.
pub fn desktop_owner() -> Option<u32> {
    let window = desktop_window_owner();
    owner_of(window, window.is_some_and(is_app_runtime), || {
        let pids = |class| windows_of(class).into_iter().map(|(_, pid)| pid).collect::<Vec<_>>();
        shell_among(&pids(w!("Shell_TrayWnd")), &pids(w!("SmoothShellHost")))
    })
}

/// The first of the taskbars' processes that is a shell. Smooth (`bars`) has a taskbar's window,
/// and no desktop to give.
fn shell_among(trays: &[u32], bars: &[u32]) -> Option<u32> {
    trays.iter().copied().find(|pid| !bars.contains(pid))
}

fn owner_of(window: Option<u32>, runtime: bool, tray: impl FnOnce() -> Option<u32>) -> Option<u32> {
    match window {
        Some(pid) if !runtime => Some(pid),
        _ => tray().or(window),
    }
}

/// Whether `pid` is Windows' `ShellAppRuntime.exe`.
fn is_app_runtime(pid: u32) -> bool {
    use windows::Win32::UI::Shell::FOLDERID_System;
    let Some(host) = crate::install::known(&FOLDERID_System).map(|dir| dir.join(WINDOWS_HOST)) else { return false };
    image_path(pid).is_some_and(|path| path.eq_ignore_ascii_case(&host.to_string_lossy()))
}

/// Waits for a `ShellAppRuntime.exe` that is ending with its explorust to give the desktop window
/// back: an Explorer started before that opens a folder instead of the desktop. False when it
/// still holds it after `limit`.
pub fn wait_app_runtime_gone(limit: Duration) -> bool {
    let started = Instant::now();
    while desktop_window_owner().is_some_and(is_app_runtime) {
        if started.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

/// True while Explorer runs a file operation the switch or the uninstall must wait for
/// (`policy::file_operation_blocks`). When each hidden window was first seen is shared by every
/// explorust process of the user (`operations.txt`), so the switch worker, its watcher and the
/// guard agree on its age. Each window is logged once when seen and once when it stops counting.
pub fn explorer_file_operations() -> bool {
    static LOGGED: std::sync::Mutex<Vec<(usize, bool)>> = std::sync::Mutex::new(Vec::new());
    let now = unix_ms();
    let path = crate::log::dir().join("operations.txt");
    // One process at a time reads, observes and writes, or one could restore an age another cleared.
    // Without the lock nothing is written and every Explorer window counts, hidden or not.
    let lock = crate::install::operations_lock();
    let windows = operation_windows();
    let before = std::fs::read_to_string(&path).map(|text| hidden_parse(&text)).unwrap_or_default();
    let mut hidden: Vec<(usize, u32, u64)> = Vec::new();
    let mut logged = LOGGED.lock().unwrap_or_else(|e| e.into_inner());
    logged.retain(|&(h, _)| windows.iter().any(|&(w, ..)| w == h));
    let mut blocks = false;
    for (hwnd, pid, visible) in windows {
        let explorer = is_explorer(pid);
        let since = if visible {
            now
        } else {
            let since = before.iter().find(|&&(h, p, _)| h == hwnd && p == pid).map_or(now, |&(.., t)| t);
            hidden.push((hwnd, pid, since));
            since
        };
        let counts = if lock.is_some() { crate::policy::file_operation_blocks(explorer, visible, Duration::from_millis(now.saturating_sub(since))) } else { explorer };
        match logged.iter_mut().find(|(h, _)| *h == hwnd) {
            None => {
                crate::log::line(&format!("file operation window {hwnd:#x}: pid {pid}, explorer {explorer}, visible {visible}, waited for {counts}"));
                logged.push((hwnd, counts));
            }
            Some((_, last)) if *last && !counts && explorer => {
                crate::log::line(&format!("file operation window {hwnd:#x}: hidden too long, not waited for"));
                *last = counts;
            }
            Some((_, last)) => *last = counts,
        }
        blocks |= counts;
    }
    if lock.is_some() && hidden != before {
        let text: String = hidden.iter().map(|(h, p, t)| format!("{h} {p} {t}\n")).collect();
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::write(&temp, text).is_ok() && std::fs::rename(&temp, &path).is_err() {
            let _ = std::fs::remove_file(&temp);
        }
    }
    blocks
}

/// `operations.txt`: one hidden progress window per line, `hwnd pid first_seen_unix_ms`.
fn hidden_parse(text: &str) -> Vec<(usize, u32, u64)> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split(' ');
            Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
        })
        .collect()
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Every window of this desktop that shows a file operation: handle, owner pid, shown. Copies and
/// deletions have a class of their own; "Compress to" has a plain dialog with a progress bar.
fn operation_windows() -> Vec<(usize, u32, bool)> {
    let mut out = Vec::new();
    for (class, dialog) in [(w!("OperationStatusWindow"), false), (w!("#32770"), true)] {
        let mut after: Option<HWND> = None;
        // SAFETY: window lookups; a stale handle only fails them.
        unsafe {
            while let Ok(h) = FindWindowExW(None, after, class, None) {
                if h.is_invalid() {
                    break;
                }
                after = Some(h);
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let visible = IsWindowVisible(h).as_bool();
                if !dialog || (is_explorer(pid) && has_progress_bar(h)) {
                    out.push((h.0 as usize, pid, visible));
                }
            }
        }
    }
    out
}

fn has_progress_bar(dialog: HWND) -> bool {
    unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
        let mut class = [0u16; 32];
        // SAFETY: writes at most the buffer's length; `found` is the bool below, alive for the
        // whole enumeration.
        unsafe {
            let len = GetClassNameW(window, &mut class) as usize;
            // Its own style: the dialog itself comes on screen a second after the zip is begun.
            let shown = GetWindowLongW(window, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0;
            let bar = shown && String::from_utf16_lossy(&class[..len]) == "msctls_progress32";
            *(found.0 as *mut bool) = bar;
            (!bar).into()
        }
    }
    let mut found = false;
    // SAFETY: as above.
    unsafe {
        let _ = EnumChildWindows(Some(dialog), Some(look), LPARAM(&raw mut found as isize));
    }
    found
}

pub enum Start {
    /// explorer's taskbar answers; the pid owns it (usually the child, sometimes an explorer that
    /// was already running and claimed the shell).
    Up(u32),
    /// The child ended and no explorer taskbar came within a few seconds.
    Exited(u32),
    /// Still no explorer taskbar after `limit`.
    Timeout,
}

/// Waits for a freshly started explorer to own an answering taskbar.
pub fn wait_explorer(child: &Child, limit: Duration) -> Start {
    let t0 = Instant::now();
    let mut ended: Option<Instant> = None;
    loop {
        if let Some(pid) = explorer() {
            return Start::Up(pid);
        }
        if ended.is_none() && child.ended() {
            ended = Some(Instant::now());
        }
        if let Some(at) = ended
            && at.elapsed() >= Duration::from_secs(5)
        {
            return Start::Exited(child.exit_code());
        }
        if t0.elapsed() >= limit {
            return Start::Timeout;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::{owner_of, shell_among};

    #[test]
    fn a_bar_alone_does_not_hold_the_desktop() {
        assert_eq!(shell_among(&[7], &[7]), None, "Explorer must be started");
        assert_eq!(shell_among(&[7, 20], &[7]), Some(20));
        assert_eq!(shell_among(&[20], &[]), Some(20));
    }

    #[test]
    fn windows_app_host_holds_the_desktop_for_the_shell_whose_taskbar_shows() {
        let tray = || Some(20);
        assert_eq!(owner_of(Some(10), false, tray), Some(10));
        assert_eq!(owner_of(Some(10), true, tray), Some(20));
        assert_eq!(owner_of(None, false, tray), Some(20));
        // Left alone while it ends: the desktop is still taken.
        assert_eq!(owner_of(Some(10), true, || None), Some(10));
        assert_eq!(owner_of(None, false, || None), None);
    }
}
