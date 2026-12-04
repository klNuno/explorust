//! Moves a new Files window to the center of the work area of the monitor Windows picks for it:
//! the foreground window's, else the cursor's, read when the window is asked for.

use crate::placement::{self, Rect};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetWindowRect, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
};

fn rect(r: RECT) -> Rect {
    Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

/// The monitor a window asked for now opens on, as a handle value carried with the request.
pub fn launch_monitor() -> isize {
    target_monitor(HWND::default()).0 as isize
}

fn target_monitor(hwnd: HWND) -> HMONITOR {
    unsafe {
        let foreground = GetForegroundWindow();
        if !foreground.is_invalid() && foreground != hwnd {
            let monitor = MonitorFromWindow(foreground, MONITOR_DEFAULTTONULL);
            if !monitor.is_invalid() {
                return monitor;
            }
        }
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY)
    }
}

fn work_area(monitor: HMONITOR) -> Option<Rect> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then(|| rect(info.rcWork))
}

fn window_rect(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok().map(|()| rect(r))
}

/// Centers `hwnd`, still hidden, at its current size on the work area of `launch` (the monitor
/// of the request), or of the monitor Windows picks now when there is none or it is gone. A move
/// to a monitor of another scale makes Windows resize it (WM_DPICHANGED), so the second pass
/// centers the resized window.
pub fn center(hwnd: HWND, launch: Option<isize>) -> Option<Rect> {
    let work = placement::launch_work_area(launch, |&m| work_area(HMONITOR(m as _)), || target_monitor(hwnd).0 as isize)?;
    let mut placed = None;
    for _ in 0..2 {
        let now = window_rect(hwnd)?;
        let to = placement::centered(work, (now.width(), now.height()));
        if to == now {
            break;
        }
        unsafe {
            SetWindowPos(hwnd, None, to.left, to.top, to.width(), to.height(), SWP_NOZORDER | SWP_NOACTIVATE).ok()?;
        }
        placed = Some(to);
    }
    placed.or_else(|| window_rect(hwnd))
}
