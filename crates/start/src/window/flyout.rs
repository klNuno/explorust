//! Opens choices over the page, and runs what follows the one that is picked.

use super::{data, menu_hwnd, redraw, with};
use crate::layout::flyout::At;
use crate::scene::{Choice, Start};
use std::cell::RefCell;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_APPS, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_SPACE, VK_TAB, VK_UP,
};

type Then = Box<dyn FnOnce(u32)>;

thread_local! {
    /// What to do with the picked choice's id. Dropped when the choices close without one.
    static THEN: RefCell<Option<Then>> = const { RefCell::new(None) };
}

/// Shows `choices`; `then` gets the id of the one picked.
pub(super) fn open(at: At, choices: Vec<Choice>, keyboard: bool, then: impl FnOnce(u32) + 'static) {
    let shown = with(|s| {
        if s.shown {
            s.open_flyout(at, choices, keyboard);
        }
        s.shown
    });
    if shown == Some(true) {
        forget(THEN.replace(Some(Box::new(then))));
        redraw();
    }
}

/// A closure may hold a menu of the shell: it goes once [`THEN`] is free again.
fn forget(then: Option<Then>) {
    drop(then);
}

pub(super) fn is_open() -> bool {
    with(|s| s.flyout_open()) == Some(true)
}

/// Closes them without a choice; false when none were showing.
pub(super) fn close() -> bool {
    let closed = with(Start::close_flyout) == Some(true);
    forget(THEN.take());
    if closed {
        // The page follows the pointer again, and takes the apps loaded meanwhile.
        with(|s| s.point_again());
        data::apply_later(menu_hwnd());
        redraw();
    }
    closed
}

/// Start goes away: they close with it.
pub(super) fn cancel() {
    with(Start::close_flyout);
    forget(THEN.take());
}

/// Choice `i` was clicked, or Enter pressed on it.
pub(super) fn choose(i: usize) {
    let Some(id) = with(|s| s.choice(i)).flatten() else { return };
    let then = THEN.take();
    close();
    if let Some(then) = then {
        then(id);
    }
}

/// A press at a point: beside the choices it closes them, and nothing under it is pressed.
pub(super) fn dismissed_by_press(x: f32, y: f32) -> bool {
    let beside = with(|s| s.flyout_open() && !s.flyout_covers(x, y)) == Some(true);
    beside && close()
}

/// Keys go to the choices while they show.
pub(super) fn key(vk: u16, repeat: bool) -> bool {
    if !is_open() {
        return false;
    }
    match VIRTUAL_KEY(vk) {
        VK_ESCAPE | VK_LEFT | VK_APPS => {
            close();
            return true;
        }
        VK_RETURN | VK_SPACE => {
            if !repeat && let Some(i) = with(|s| s.flyout_current()).flatten() {
                choose(i);
            }
            return true;
        }
        VK_UP => with(|s| s.flyout_step(-1)),
        VK_DOWN => with(|s| s.flyout_step(1)),
        VK_TAB => with(|s| s.flyout_step(if super::shift_down() { -1 } else { 1 })),
        VK_HOME => with(|s| s.flyout_edge(false)),
        VK_END => with(|s| s.flyout_edge(true)),
        _ => None,
    };
    redraw();
    true
}
