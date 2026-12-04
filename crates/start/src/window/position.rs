//! Positions the cloaked window on the destination monitor before drawing.

use super::{redraw, with};
use crate::{layout as L, log};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
    SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, FindWindowW, GetCursorPos, GetWindowRect, PostMessageW, SWP_NOACTIVATE, SWP_NOZORDER,
    SetWindowPos, WINDOW_EX_STYLE, WM_APP, WS_POPUP,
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
    let bottom = L::start_bottom(work.bottom, info.rcMonitor.bottom, taskbar_height(info.rcMonitor));
    L::fit_work_area(work.left, work.top, work.right, bottom, scale)
}

/// The height of the taskbar on `monitor`, shown or auto-hidden (the hidden bar waits just below
/// the monitor's bottom edge), None when the primary taskbar is elsewhere.
fn taskbar_height(monitor: RECT) -> Option<i32> {
    let mut bar = RECT::default();
    // SAFETY: plain lookups and a rect read on the taskbar window.
    unsafe {
        let h = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
        GetWindowRect(h, &mut bar).ok()?;
    }
    let height = bar.bottom - bar.top;
    let on_monitor = bar.left < monitor.right && bar.right > monitor.left && bar.top >= monitor.top && bar.top <= monitor.bottom;
    (height > 0 && on_monitor).then_some(height)
}

fn monitor_scale(rect: RECT, fallback: f32) -> f32 {
    let x = rect.left + (rect.right - rect.left) / 2;
    let y = rect.top + (rect.bottom - rect.top) / 2;
    // The resident HWND can retain its old DPI after a display scale change. A new, invisible
    // per-monitor-aware HWND takes the effective DPI of its monitor at creation.
    // SAFETY: creates and destroys a private window on the Start thread.
    unsafe {
        let Ok(probe) = CreateWindowExW(
            WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, x, y, 1, 1,
            None, None, None, None,
        ) else { return fallback };
        let scale = window_scale(probe, fallback);
        let _ = DestroyWindow(probe);
        scale
    }
}

pub(super) fn initial(hwnd: HWND, scale: f32) -> Option<L::Placement> {
    // SAFETY: reads work-area geometry for our own window.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    Some(bounds(monitor_info(monitor)?, scale))
}

pub(super) fn prepare_open(hwnd: HWND) -> Option<L::Placement> {
    // SAFETY: queries monitor geometry and the current pointer position.
    unsafe {
        let current = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut pt = POINT::default();
        let target = if GetCursorPos(&mut pt).is_ok() {
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        } else {
            current
        };
        let info = monitor_info(target)?;
        let current_scale = with(|s| s.scale)?;
        Some(bounds(info, monitor_scale(info.rcMonitor, window_scale(hwnd, current_scale))))
    }
}

pub(super) fn queue_rescale(hwnd: HWND) {
    // SAFETY: the deferred message runs after Windows completes the window's DPI transition.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_RESCALE, WPARAM(0), LPARAM(0)) };
}

pub(super) fn rescale(hwnd: HWND) {
    // SAFETY: queries the monitor that now contains this window.
    let Some(info) = monitor_info(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }) else { return };
    let Some(current_scale) = with(|s| s.shown.then_some(s.scale)).flatten() else { return };
    let next = bounds(info, monitor_scale(info.rcMonitor, window_scale(hwnd, current_scale)));
    let (x, y, w, h) = next.pixels;
    let mut current = RECT::default();
    // SAFETY: reads our window's screen coordinates.
    let at_bounds = unsafe { GetWindowRect(hwnd, &mut current) }.is_ok()
        && (current.left, current.top, current.right, current.bottom) == (x, y, x + w, y + h);
    let Some(scale_changed) = with(|s| {
        if at_bounds && next.scale == s.scale && next.geometry == s.geometry {
            return None;
        }
        if let Err(e) = s.resize_surface(w as u32, h as u32) {
            log::line(&format!("start DPI resize: {e}"));
            return None;
        }
        let scale_changed = next.scale != s.scale;
        s.scale = next.scale;
        let old = s.geometry.per_page();
        s.geometry = next.geometry;
        s.reconcile_pages(old);
        s.scroll = s.scroll.min(s.max_scroll());
        s.dirty = true;
        Some(scale_changed)
    }).flatten() else { return };
    // SAFETY: resizes and anchors our borderless, already visible window.
    if !at_bounds {
        let _ = unsafe { SetWindowPos(hwnd, None, x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER) };
    }
    redraw();
    if scale_changed {
        super::data::request();
    }
}
