//! Command menus on the taskbar use the same renderer as the shell view's menus.

use super::actions;
use windows::Win32::Foundation::{HWND, POINT};

pub use ::menu::CommandItem as Node;

pub fn french() -> bool {
    crate::winx::is_french(render::lang::ui_language())
}

pub fn track(owner: HWND, x: i32, y: i32, nodes: &[Node], centered: bool) -> u32 {
    actions::activate(owner);
    ::menu::track_commands(owner, POINT { x, y }, nodes, centered).unwrap_or(0)
}

/// `track` for a menu the keyboard asked for: its access keys show underlined.
pub fn track_from_keyboard(owner: HWND, x: i32, y: i32, nodes: &[Node], centered: bool) -> u32 {
    actions::activate(owner);
    ::menu::track_commands_from_keyboard(owner, POINT { x, y }, nodes, centered).unwrap_or(0)
}
