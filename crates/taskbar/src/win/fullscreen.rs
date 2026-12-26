//! Monitors covered by a fullscreen application. Shell surfaces and maximized framed windows leave
//! AppBars and notification delivery enabled.

use super::appbars::to_rect;
use crate::appbar::Rect;
use crate::settings::{fullscreen_cover, maximized_framed};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MonitorFromRect, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::BOOL;

const SHELL_HOSTS: [&str; 6] = [
    "searchhost.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "shellhost.exe",
    "textinputhost.exe",
    "lockapp.exe",
];

/// Files' windows, the only ones of our own that can be an app over the whole monitor (F11).
const FILES: &str = "explorust.FilesWindow";

pub fn monitor_at(bounds: &RECT) -> HMONITOR {
    // SAFETY: reads the supplied screen coordinates.
    unsafe { MonitorFromRect(bounds, MONITOR_DEFAULTTONULL) }
}

/// The monitor `front` is on, None for the desktop or nothing.
pub fn monitor_of(front: HWND) -> Option<HMONITOR> {
    let desktop = front.is_invalid() || matches!(super::tasks::class_name(front).as_str(), "Progman" | "WorkerW");
    // SAFETY: a plain query.
    (!desktop).then(|| unsafe { MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST) })
}

/// The monitors a window covers and that window, now that `front` is in front on `on`
/// (`displays::covers`). `look`: also at the top window of each monitor.
pub fn covers(before: &[(HMONITOR, isize)], front: HWND, on: Option<HMONITOR>, look: bool) -> Vec<(HMONITOR, isize)> {
    let still = |m, w: isize| {
        let w = HWND(w as _);
        !shelldata::items::is_cloaked(w) && covered_monitors(w).contains(&m)
    };
    let top = if look { tops() } else { Vec::new() };
    crate::displays::covers(before, front.0 as isize, &covered_monitors(front), on, still, &top)
}

/// The monitors whose top app covers them, with its window.
fn tops() -> Vec<(HMONITOR, isize)> {
    let (mut seen, mut out) = (Vec::new(), Vec::new());
    // SAFETY: a plain query.
    let monitors = unsafe { GetSystemMetrics(SM_CMONITORS) }.max(1) as usize;
    for w in super::tasks::top_level() {
        if seen.len() >= monitors {
            break;
        }
        // SAFETY: plain queries; a window that is gone is on no monitor.
        let on = unsafe { if IsIconic(w).as_bool() { continue } else { MonitorFromWindow(w, MONITOR_DEFAULTTONULL) } };
        if on.is_invalid() || super::tasks::candidate(w).is_none() {
            continue;
        }
        for m in covered_monitors(w) {
            if !seen.contains(&m) {
                seen.push(m);
                out.push((m, w.0 as isize));
            }
        }
        if !seen.contains(&on) {
            seen.push(on);
        }
    }
    out
}

pub fn covered_monitors(fg: HWND) -> Vec<HMONITOR> {
    let mut monitors = Vec::new();
    if fg.is_invalid()
        || matches!(
            super::tasks::class_name(fg).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "explorust.taskbar.popup"
        )
    {
        return monitors;
    }
    let mut bounds = RECT::default();
    // SAFETY: reads the state and bounds of a window into locals.
    unsafe {
        if !IsWindowVisible(fg).as_bool()
            || IsIconic(fg).as_bool()
            || GetWindowRect(fg, &mut bounds).is_err()
        {
            return monitors;
        }
        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        if maximized_framed(
            IsZoomed(fg).as_bool(),
            style & WS_CAPTION.0 == WS_CAPTION.0,
            style & WS_THICKFRAME.0 != 0,
        ) {
            return monitors;
        }
        let mut query = Coverage {
            window: to_rect(bounds),
            monitors: &mut monitors,
        };
        // Pass no clip rectangle so the callback sees each monitor's full desktop bounds.
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_covered),
            LPARAM(&mut query as *mut Coverage<'_> as isize),
        );
    }
    if !monitors.is_empty() && !is_application(fg) {
        monitors.clear();
    }
    monitors
}

struct Coverage<'a> {
    window: Rect,
    monitors: &'a mut Vec<HMONITOR>,
}

unsafe extern "system" fn collect_covered(
    monitor: HMONITOR,
    _: HDC,
    bounds: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // SAFETY: EnumDisplayMonitors passes a monitor rect and the live context from covered_monitors.
    let query = unsafe { &mut *(data.0 as *mut Coverage<'_>) };
    if fullscreen_cover(query.window, to_rect(unsafe { *bounds }), false) {
        query.monitors.push(monitor);
    }
    BOOL(1)
}

fn is_application(fg: HWND) -> bool {
    let mut pid = 0;
    // SAFETY: reads the owner PID into a local.
    unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return super::tasks::class_name(fg) == FILES;
    }
    let exe = shelldata::items::process_path(pid).unwrap_or_default();
    let file = exe
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(&exe)
        .to_lowercase();
    !SHELL_HOSTS.contains(&file.as_str())
}
