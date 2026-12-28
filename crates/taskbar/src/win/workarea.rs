//! The work area of the primary monitor: explorer reserves the bar's strip, and without explorer
//! nobody does. Set on start, put back on drop (shutdown, panic unwinding).

use super::log;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETWORKAREA, SPI_SETWORKAREA, SPIF_SENDCHANGE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

pub struct WorkArea {
    /// What to put back: the work area found at start, or the whole monitor when that was
    /// already our strip (a previous bar killed before it could restore it).
    old: RECT,
}

fn get() -> RECT {
    let mut r = RECT::default();
    // SAFETY: writes a RECT into a local.
    let _ = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    r
}

pub fn set(r: RECT) {
    let mut r = r;
    // SAFETY: passes a RECT for the call. The 1 has Windows fit the maximized windows, SPIF_SENDCHANGE
    // only tells them.
    let res = unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 1, Some(&mut r as *mut _ as _), SPIF_SENDCHANGE) };
    log::line(&format!("work area {},{} {}x{}: {}", r.left, r.top, r.right - r.left, r.bottom - r.top, if res.is_ok() { "set" } else { "refused" }));
}

/// Sets the work area to `want` unless it already is.
pub fn apply_rect(want: RECT) {
    let cur = get();
    if (cur.left, cur.top, cur.right, cur.bottom) != (want.left, want.top, want.right, want.bottom) {
        set(want);
    }
}

impl WorkArea {
    /// Leaves `want` of `monitor` to the windows.
    pub fn reserve(monitor: RECT, want: RECT) -> WorkArea {
        let found = get();
        apply_rect(want);
        WorkArea { old: if found == want { monitor } else { found } }
    }
}

impl Drop for WorkArea {
    fn drop(&mut self) {
        log::line("restoring the work area");
        set(self.old);
    }
}

/// Sets the work area of the monitor at `monitor` (any one) to `want` unless it already is.
/// SPI_SETWORKAREA applies to the monitor that holds the rect.
pub fn apply_on(monitor: RECT, want: RECT) {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: reads a monitor's work area into a local.
    let read = unsafe { GetMonitorInfoW(super::fullscreen::monitor_at(&monitor), &mut mi) }.as_bool();
    if read && mi.rcWork != want {
        set(want);
    }
}
