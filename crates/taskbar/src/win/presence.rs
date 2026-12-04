//! Applies [`crate::presence`] to the bar window: whether a spot touches a monitor now, and the
//! native calls of a move and of a reveal.

use super::appbars::to_rect;
use super::log;
use crate::appbar::Rect;
use crate::presence::{self, Native, Presence};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos,
};
use windows_core::BOOL;

/// The bar's left and right on `monitor` for `h_px` rows ([`crate::geom::bar_span`]).
pub fn bar_span(monitor: RECT, h_px: i32) -> (i32, i32) {
    crate::geom::bar_span(to_rect(monitor), monitor.bottom - h_px, monitors().as_deref().unwrap_or_default())
}

/// True when the bar `h_px` tall, parked right under `monitor`, touches no monitor now.
pub fn park_clear(monitor: RECT, h_px: i32) -> bool {
    presence::clear(Rect::new(monitor.left, monitor.bottom, monitor.right, monitor.bottom + h_px), monitors().as_deref())
}

/// Every monitor's rect, or `None` when they could not be listed.
pub fn monitors() -> Option<Vec<Rect>> {
    let mut all: Vec<Rect> = Vec::new();
    // SAFETY: the callback only runs during this call, with `all` alive.
    let listed = unsafe { EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut all as isize)) };
    listed.as_bool().then_some(all)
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

/// A reveal's first step: the cloak comes off where the bar waits, out of sight, a slide step
/// before it moves into view ([`presence::uncloak`]).
pub fn uncloak(hwnd: HWND, now: Presence) -> Presence {
    if !now.cloaked {
        return now;
    }
    let after = presence::uncloak(now, &mut Win { hwnd, left: 0, top: 0, moved: false });
    log::line(&format!("autohide: reveal, the bar is {after:?}"));
    after
}

struct Win {
    hwnd: HWND,
    left: i32,
    top: i32,
    moved: bool,
}

impl Native for Win {
    fn clear(&mut self) -> bool {
        let mut wr = RECT::default();
        // SAFETY: reads our own window's rect.
        let read = unsafe { GetWindowRect(self.hwnd, &mut wr) }.is_ok();
        let clear = read && presence::clear(to_rect(wr), monitors().as_deref());
        log::line(&format!("autohide: the bar at {:?} is clear {clear} (read {read})", to_rect(wr)));
        clear
    }

    fn cloak(&mut self, on: bool) -> bool {
        let value = BOOL::from(on);
        // SAFETY: DWMWA_CLOAK takes a BOOL, on our own top-level window.
        let set = unsafe { DwmSetWindowAttribute(self.hwnd, DWMWA_CLOAK, (&raw const value).cast(), size_of::<BOOL>() as u32) };
        log::line(&format!("autohide: {} ({set:?})", if on { "cloaked" } else { "uncloaked" }));
        set.is_ok()
    }

    fn place(&mut self, show: bool) -> bool {
        let shows = if show { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
        // SAFETY: moves our own window.
        let moved = unsafe { SetWindowPos(self.hwnd, None, self.left, self.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | shows) };
        if let Err(e) = &moved {
            log::line(&format!("autohide: move to {},{} failed: {e}", self.left, self.top));
        }
        self.moved = moved.is_ok();
        self.moved
    }

    fn hide(&mut self) -> bool {
        // SAFETY: hides our own window.
        let hidden = unsafe { SetWindowPos(self.hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW) };
        log::line(&format!("autohide: hidden ({hidden:?})"));
        hidden.is_ok()
    }
}
