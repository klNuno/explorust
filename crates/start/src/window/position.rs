//! Positions the cloaked window on the destination monitor before drawing.

use super::{redraw, with};
use crate::{layout as L, log};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, GetDpiForWindow,
    MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetWindowRect, PostMessageW, SWP_NOACTIVATE, SWP_NOZORDER,
    SetWindowPos, WM_APP,
};
use windows_core::w;

pub(super) const WM_RESCALE: u32 = WM_APP + 5;

pub(super) fn enter_dpi_context() -> DPI_AWARENESS_CONTEXT {
    // SAFETY: this changes the current thread and the windows subsequently created on it.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
}

pub(super) fn restore_dpi_context(previous: DPI_AWARENESS_CONTEXT) {
    if !previous.0.is_null() {
        // SAFETY: restores the context returned on this thread after our windows are destroyed.
        let _ = unsafe { SetThreadDpiAwarenessContext(previous) };
    }
}

pub(super) fn window_scale(hwnd: HWND, current: f32) -> f32 {
    // SAFETY: reads the DPI of our per-monitor-aware window.
    L::scale_for_dpi(unsafe { GetDpiForWindow(hwnd) }, current)
}

fn monitor_info(monitor: HMONITOR) -> Option<MONITORINFO> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: reads the monitor bounds into the sized local structure.
    unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then_some(info)
}

fn bounds(info: MONITORINFO, scale: f32) -> L::Placement {
    let work = info.rcWork;
    // A visible bottom taskbar already shrinks `rcWork.bottom`; only auto-hide needs the bar rect.
    let bar = (work.bottom >= info.rcMonitor.bottom).then(|| taskbar_height(info.rcMonitor)).flatten();
    let bottom = L::start_bottom(work.bottom, info.rcMonitor.bottom, bar);
    let pins = with(|s| s.pinned().len()).unwrap_or(0);
    L::fit_work_area(work.left, work.top, work.right, bottom, scale, L::rows_for(pins))
}

/// The height of the taskbar on `monitor`, shown or auto-hidden (the hidden bar waits just below
/// the monitor's bottom edge), None when that monitor has no bar.
fn taskbar_height(monitor: RECT) -> Option<i32> {
    let of = |h: HWND| {
        let mut bar = RECT::default();
        // SAFETY: a rect read on a taskbar window.
        unsafe { GetWindowRect(h, &mut bar) }.ok()?;
        L::bar_height((bar.left, bar.top, bar.right, bar.bottom), (monitor.left, monitor.top, monitor.right, monitor.bottom))
    };
    // SAFETY: a plain window lookup.
    if let Some(height) = unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.ok().and_then(of) {
        return Some(height);
    }
    let mut last = None;
    // SAFETY: as above, from the top-level window found just before.
    while let Ok(h) = unsafe { FindWindowExW(None, last, w!("Shell_SecondaryTrayWnd"), None) } {
        if let Some(height) = of(h) {
            return Some(height);
        }
        last = Some(h);
    }
    None
}

fn monitor_scale(monitor: HMONITOR, fallback: f32) -> f32 {
    let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
    // SAFETY: queries the effective DPI of `monitor` without creating a probe window.
    if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.is_ok() {
        L::scale_for_dpi(dpi_x, fallback)
    } else {
        fallback
    }
}

/// Where the window waits, cloaked, before the first opening.
pub(super) fn initial(hwnd: HWND, scale: f32) -> Option<L::Placement> {
    // SAFETY: reads work-area geometry for our own window.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    Some(bounds(monitor_info(monitor)?, monitor_scale(monitor, scale)))
}

/// Where to open: on `asked`, the monitor of the Start button that was clicked, else on the
/// primary one, where Windows opens it from the keyboard whatever the pointer or the focus.
pub(super) fn prepare_open(hwnd: HWND, asked: isize) -> Option<L::Placement> {
    let asked_mon = (asked != 0).then_some(HMONITOR(asked as _));
    let asked_info = asked_mon.and_then(|m| monitor_info(m).map(|info| (m, info)));
    let (monitor, info) = match asked_info {
        Some(pair) => pair,
        None => {
            // SAFETY: a plain query; the primary monitor holds the origin.
            let primary = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
            (primary, monitor_info(primary)?)
        }
    };
    let current_scale = with(|s| s.scale)?;
    Some(bounds(info, monitor_scale(monitor, window_scale(hwnd, current_scale))))
}

pub(super) fn queue_rescale(hwnd: HWND) {
    // SAFETY: the deferred message runs after Windows completes the window's DPI transition.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_RESCALE, WPARAM(0), LPARAM(0)) };
}

pub(super) fn rescale(hwnd: HWND) {
    // SAFETY: queries the monitor that now contains this window.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let Some(info) = monitor_info(monitor) else { return };
    let Some(current_scale) = with(|s| s.shown.then_some(s.scale)).flatten() else { return };
    let next = bounds(info, monitor_scale(monitor, window_scale(hwnd, current_scale)));
    let (x, y, w, h) = next.pixels;
    let mut current = RECT::default();
    // SAFETY: reads our window's screen coordinates.
    let at_bounds = unsafe { GetWindowRect(hwnd, &mut current) }.is_ok()
        && (current.left, current.top, current.right, current.bottom) == (x, y, x + w, y + h);
    // The choices open were placed for the old size.
    super::flyout::close();
    let Some(scale_changed) = with(|s| {
        if at_bounds && next.scale == s.scale && next.geometry == s.geometry {
            return None;
        }
        if let Err(e) = s.resize_surface(w as u32, h as u32) {
            log::line(&format!("start DPI resize: {e}"));
            return None;
        }
        let scale_changed = next.scale != s.scale;
        s.resized(next.scale, next.geometry);
        s.settle();
        Some(scale_changed)
    }).flatten() else { return };
    super::end_opening();
    // SAFETY: resizes and anchors our borderless, already visible window.
    if !at_bounds {
        let _ = unsafe { SetWindowPos(hwnd, None, x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER) };
    }
    redraw();
    if scale_changed {
        super::data::request();
    }
}
