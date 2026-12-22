//! Wallpaper apps (frame-rust, Lively) put their window inside the desktop's `Progman`, and Windows
//! destroys it with that desktop, whoever owns it. An app that only moves its window back when
//! `TaskbarCreated` says a new desktop is there then draws into nothing until it is restarted.
//! Before a desktop is ended on purpose, those windows are hidden and taken out of it, so each app
//! still has its own to move. A desktop that crashes takes them along, as Explorer's does.

use crate::log;
use std::sync::mpsc;
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetWindowThreadProcessId, IsHungAppWindow, SW_HIDE, SetParent, ShowWindow,
};
use windows::core::{PCWSTR, PWSTR, w};

/// Both calls below wait for the app's own thread: one that hangs must not hold the switch.
const BUDGET: Duration = Duration::from_millis(500);

/// Wallpaper Engine makes itself a new window on the next desktop (checked across a live update):
/// its own recovery is left alone, and so are the programs beside it that draw web pages.
fn recovers_alone(image: &str) -> bool {
    let mut parts = image.rsplit(['\\', '/']);
    let own = |name: &str| ["wallpaper32.exe", "wallpaper64.exe"].iter().any(|own| name.eq_ignore_ascii_case(own));
    parts.next().is_some_and(own) || parts.any(|folder| folder.eq_ignore_ascii_case("wallpaper_engine"))
}

fn image(pid: u32) -> Option<String> {
    let mut path = vec![0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: the buffer has the stated size and the query handle is closed here.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let read = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        read.ok()?;
    }
    Some(String::from_utf16_lossy(&path[..len as usize]))
}

fn owner(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: reads the owner of a window; a stale handle leaves the pid at 0.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

fn children(parent: Option<HWND>, class: PCWSTR) -> Vec<HWND> {
    let mut found = Vec::new();
    let mut after = None;
    // SAFETY: window lookups; a stale handle ends the walk.
    while let Ok(window) = unsafe { FindWindowExW(parent, after, class, None) } {
        found.push(window);
        after = Some(window);
    }
    found
}

fn is_worker(window: HWND) -> bool {
    let mut name = [0u16; 16];
    // SAFETY: writes at most the buffer's length.
    let len = unsafe { GetClassNameW(window, &mut name) } as usize;
    String::from_utf16_lossy(&name[..len]) == "WorkerW"
}

/// Windows of other processes inside the desktop of `desktop`: in `Progman`, or in a `WorkerW`
/// (a child of `Progman` since Windows 11 24H2, a top-level window before).
fn guests(desktop: u32) -> Vec<(HWND, u32)> {
    let mut hosts: Vec<HWND> = [w!("Progman"), w!("WorkerW")]
        .into_iter()
        .flat_map(|class| children(None, class))
        .filter(|&window| owner(window) == desktop)
        .collect();
    let mut found = Vec::new();
    while let Some(host) = hosts.pop() {
        for window in children(Some(host), PCWSTR::null()) {
            match owner(window) {
                0 => {}
                pid if pid != desktop => found.push((window, pid)),
                _ if is_worker(window) => hosts.push(window),
                _ => {}
            }
        }
    }
    found
}

/// Call before ending the process that owns the desktop. Does nothing for one that owns none.
pub fn release(desktop: u32) {
    let windows: Vec<(isize, u32)> = guests(desktop)
        .into_iter()
        .filter(|&(_, pid)| !image(pid).is_some_and(|image| recovers_alone(&image)))
        .map(|(window, pid)| (window.0 as isize, pid))
        .collect();
    if windows.is_empty() {
        return;
    }
    let count = windows.len();
    let (done, wait) = mpsc::channel();
    let started = std::thread::Builder::new().name("wallpaper-release".into()).spawn(move || {
        for (window, pid) in windows {
            let window = HWND(window as *mut _);
            // SAFETY: plain calls on a window handle; a stale one only fails them. Hidden first: a
            // shown window without a parent would cover the screen.
            let result = unsafe {
                if IsHungAppWindow(window).as_bool() {
                    Err("it does not answer".to_string())
                } else {
                    let _ = ShowWindow(window, SW_HIDE);
                    SetParent(window, None).map(|_| ()).map_err(|e| e.to_string())
                }
            };
            log::line(&match result {
                Ok(()) => format!("desktop: kept the wallpaper window {:#x} of pid {pid} for the next desktop", window.0 as isize),
                Err(e) => format!("desktop: could not keep the wallpaper window {:#x} of pid {pid}: {e}", window.0 as isize),
            });
        }
        let _ = done.send(());
    });
    if started.is_err() || wait.recv_timeout(BUDGET).is_err() {
        log::line(&format!("desktop: {count} wallpaper window(s) not taken out in time"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_wallpaper_engine_keeps_its_own_recovery() {
        assert!(recovers_alone(r"C:\Program Files (x86)\Steam\steamapps\common\wallpaper_engine\wallpaper64.exe"));
        assert!(recovers_alone(r"C:\Steam\steamapps\common\wallpaper_engine\bin\webwallpaper64.exe"));
        assert!(recovers_alone("Wallpaper32.EXE"));
        assert!(!recovers_alone(r"C:\Users\me\AppData\Local\frame-rust\bin\frame-tools.exe"));
        assert!(!recovers_alone(r"C:\wallpaper64.exe\other.exe"));
    }
}
