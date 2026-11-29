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
    GetCursorPos, PostMessageW, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, WM_APP,
};

pub(super) const WM_RESCALE: u32 = WM_APP + 5;

pub(super) struct Bounds {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub scale: f32,
}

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

fn monitor_rect(monitor: HMONITOR) -> Option<RECT> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: reads the monitor bounds into the sized local structure.
    unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then_some(info.rcMonitor)
}

fn bounds(monitor: RECT, scale: f32) -> Bounds {
    let (x, y, w, h) = L::place(monitor.left, monitor.right, monitor.bottom, scale);
    Bounds { x, y, w, h, scale }
}

pub(super) fn prepare_open(hwnd: HWND) -> Option<Bounds> {
    // SAFETY: queries monitor geometry and moves our still-cloaked window.
    unsafe {
        let current = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut pt = POINT::default();
        let target = if GetCursorPos(&mut pt).is_ok() {
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        } else {
            current
        };
        let rect = monitor_rect(target)?;
        if target != current {
            // A point at the centre is wholly on the destination, even when the old window
            // would overlap another monitor. Windows updates this HWND's DPI synchronously.
            let mid_x = rect.left + (rect.right - rect.left) / 2;
            let mid_y = rect.top + (rect.bottom - rect.top) / 2;
            SetWindowPos(hwnd, None, mid_x, mid_y, 1, 1, SWP_NOACTIVATE | SWP_NOZORDER)
                .map_err(|e| log::line(&format!("start move to monitor: {e}"))).ok()?;
        }
        let current_scale = with(|s| s.scale)?;
        Some(bounds(rect, window_scale(hwnd, current_scale)))
    }
}

pub(super) fn queue_rescale(hwnd: HWND) {
    // SAFETY: the deferred message runs after Windows completes the window's DPI transition.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_RESCALE, WPARAM(0), LPARAM(0)) };
}

pub(super) fn rescale(hwnd: HWND) {
    // SAFETY: queries the monitor that now contains this window.
    let Some(rect) = monitor_rect(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }) else { return };
    let Some(new) = with(|s| {
        let scale = window_scale(hwnd, s.scale);
        if !s.shown || scale == s.scale {
            return None;
        }
        let new = bounds(rect, scale);
        if let Err(e) = s.resize_surface(new.w as u32, new.h as u32) {
            log::line(&format!("start DPI resize: {e}"));
            return None;
        }
        s.scale = scale;
        s.dirty = true;
        Some(new)
    }).flatten() else { return };
    // SAFETY: resizes and anchors our borderless, already visible window.
    let _ = unsafe { SetWindowPos(hwnd, None, new.x, new.y, new.w, new.h, SWP_NOACTIVATE | SWP_NOZORDER) };
    redraw();
    super::data::request();
}
