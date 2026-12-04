//! Applies [`crate::presence`] to the bar window around one move of the auto-hide slide.

use super::log;
use crate::presence::{self, Presence};
use std::cell::Cell;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
use windows_core::BOOL;

/// Runs `place` (the move, which keeps the window visible), cloaking the bar after it left the
/// screen or uncloaking it before it comes into view. `cloaked` is the state DWM has now.
pub fn around_move(hwnd: HWND, cloaked: &Cell<bool>, next: Presence, place: impl FnOnce()) {
    let steps = presence::cloak_steps(cloaked.get(), next);
    if let Some(on) = steps.before {
        cloak(hwnd, on);
    }
    place();
    if let Some(on) = steps.after {
        cloak(hwnd, on);
    }
    cloaked.set(next.cloaked);
}

/// Cloaks or uncloaks the bar; DWM keeps composing it (its backdrop included) while cloaked.
pub fn cloak(hwnd: HWND, on: bool) {
    let value = BOOL::from(on);
    // SAFETY: DWMWA_CLOAK takes a BOOL, on our own top-level window.
    let set = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, (&raw const value).cast(), size_of::<BOOL>() as u32) };
    log::line(&format!("autohide: {} ({set:?})", if on { "cloaked" } else { "uncloaked" }));
}
