//! Applies [`crate::presence`] to the bar window: its park spot among the monitors and the
//! native calls of one move.

use super::appbars::to_rect;
use super::log;
use crate::appbar::Rect;
use crate::presence::{self, Native, Park, Presence};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::UI::WindowsAndMessaging::{
    SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos,
};
use windows_core::BOOL;

/// Where the bar `h_px` tall waits out of sight of `monitor`, given every monitor now.
pub fn park(monitor: RECT, h_px: i32) -> Park {
    let below = Rect::new(monitor.left, monitor.bottom, monitor.right, monitor.bottom + h_px);
    presence::park(below, &monitors())
}

fn monitors() -> Vec<Rect> {
    let mut all: Vec<Rect> = Vec::new();
    // SAFETY: the callback only runs during this call, with `all` alive.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut all as isize));
    }
    all
}

unsafe extern "system" fn collect(_: HMONITOR, _: HDC, bounds: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: EnumDisplayMonitors passes each monitor rect and the Vec from `monitors`.
    unsafe { (*(data.0 as *mut Vec<Rect>)).push(to_rect(*bounds)) };
    BOOL(1)
}

/// Moves the bar to (`left`, `top`) from `now` towards `next`: the state it has after, and
/// whether it moved.
pub fn move_to(hwnd: HWND, left: i32, top: i32, now: Presence, next: Presence) -> (Presence, bool) {
    let mut win = Win { hwnd, left, top, moved: false };
    let after = presence::step(now, next, &mut win);
    if after != next {
        log::line(&format!("autohide: wanted {next:?}, the bar is {after:?} (moved {})", win.moved));
    }
    (after, win.moved)
}

struct Win {
    hwnd: HWND,
    left: i32,
    top: i32,
    moved: bool,
}

impl Native for Win {
    fn cloak(&mut self, on: bool) -> bool {
        let value = BOOL::from(on);
        // SAFETY: DWMWA_CLOAK takes a BOOL, on our own top-level window.
        let set = unsafe { DwmSetWindowAttribute(self.hwnd, DWMWA_CLOAK, (&raw const value).cast(), size_of::<BOOL>() as u32) };
        log::line(&format!("autohide: {} ({set:?})", if on { "cloaked" } else { "uncloaked" }));
        set.is_ok()
    }

    fn place(&mut self, show: bool) -> bool {
        let shows = if show { SWP_SHOWWINDOW } else { Default::default() };
        // SAFETY: moves our own window.
        let moved = unsafe { SetWindowPos(self.hwnd, None, self.left, self.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | shows) };
        if let Err(e) = &moved {
            log::line(&format!("autohide: move to {},{} failed: {e}", self.left, self.top));
        }
        self.moved = moved.is_ok();
        self.moved
    }

    fn hide(&mut self) -> bool {
        log::line("autohide: the bar could not be cloaked out of sight, hidden instead");
        // SAFETY: hides our own window.
        unsafe { SetWindowPos(self.hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW) }.is_ok()
    }
}
