//! Gives the keyboard back when a panel of Windows closes, and lets it open an app. Explorer's bar
//! takes the foreground on the click, so Windows returns there; explorust's bars never take it, and
//! the foreground stayed on the closed panel (keys went nowhere, and an auto-hidden bar kept
//! believing a panel was open) or went to a UWP window the user had left. A UWP app a panel opens is
//! shown by twinui in this process, which has no right to the foreground: its window only flashed.

use super::{actions, log, side, tasks};
use crate::surfaces;
use shelldata::items;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::PtInRect;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, GetWindowRect, IsIconic, IsWindowVisible};

/// How long an app opened from a panel may take to show its window.
const OPENING: Duration = Duration::from_secs(3);

/// The bar has just closed the notification center.
static DISMISSED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The last window in front that is no shell panel.
    static BEFORE: Cell<isize> = const { Cell::new(0) };
    /// The last panel of Windows in front, and when another window took its place.
    static PANEL: Cell<(isize, Option<Instant>)> = const { Cell::new((0, None)) };
    /// The app opened from that panel, until the panel is out of its way.
    static APP: Cell<isize> = const { Cell::new(0) };
}

/// The bar closed the notification center (a second click on the clock).
pub fn dismissed() {
    DISMISSED.store(true, Ordering::Relaxed);
}

/// `hwnd` came to the front, or was there at the start. True for a shell panel.
pub fn came(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    if tasks::holds_bar(hwnd) {
        if !tasks::is_start(hwnd) {
            escaped();
            DISMISSED.store(false, Ordering::Relaxed);
            APP.set(0);
            PANEL.set((hwnd.0 as isize, None));
        }
        return true;
    }
    let (panel, left) = PANEL.get();
    let before = HWND(BEFORE.replace(hwnd.0 as isize) as _);
    if panel == 0 || left.is_some() {
        return false;
    }
    PANEL.set((panel, Some(Instant::now())));
    let (panel, app) = (HWND(panel as _), HWND(APP.take() as _));
    let closed = DISMISSED.load(Ordering::Relaxed) || escaped();
    let back = if shown(app) {
        app
    } else if surfaces::handed_over(tasks::is_uwp(hwnd), closed, shown(panel), pointer_on(panel)) {
        before
    } else {
        return false;
    };
    if back != hwnd && shown(back) {
        BEFORE.set(back.0 as isize);
        log::line(&format!("panel closed over {:#x}: {:#x} {}", hwnd.0 as isize, back.0 as isize, actions::bring_forward(back)));
    }
    false
}

/// `hwnd` was hidden or cloaked: when it is a panel still in front, the window before it, else the
/// top one, else the desktop, comes back.
pub fn went(hwnd: HWND) {
    // SAFETY: a plain query.
    let front = unsafe { GetForegroundWindow() };
    if front != hwnd || shown(hwnd) || !tasks::holds_bar(hwnd) {
        return;
    }
    let top = tasks::top_level().into_iter().filter(|h| tasks::candidate(*h).is_some());
    let Some(back) = surfaces::back_to(HWND(BEFORE.get() as _), top, bus::desktop(), shown) else { return };
    log::line(&format!("panel closed: {:#x} {}", back.0 as isize, actions::bring_forward(back)));
}

/// True when `hwnd`, which asks for attention, is the UWP app the user has just opened with a click
/// in a panel.
pub fn opened(hwnd: HWND) -> bool {
    let (panel, left) = PANEL.get();
    panel != 0 && left.is_none_or(|t| t.elapsed() < OPENING) && tasks::is_uwp(hwnd) && pointer_on(HWND(panel as _))
}

/// Brings that app forward. Quick settings keep the front whoever asks for it, and Explorer closes
/// them first: so does this, once, and `came` does the rest.
pub fn open(hwnd: HWND) {
    // SAFETY: a plain query.
    if !tasks::is_quick(unsafe { GetForegroundWindow() }) {
        log::line(&format!("opened from a panel: {:#x} {}", hwnd.0 as isize, actions::bring_forward(hwnd)));
    } else if APP.replace(hwnd.0 as isize) == 0 {
        side::quick_settings();
    }
}

fn pointer_on(h: HWND) -> bool {
    let (mut p, mut r) = (POINT::default(), RECT::default());
    // SAFETY: queries into locals; a stale handle fails.
    unsafe { GetCursorPos(&mut p).is_ok() && GetWindowRect(h, &mut r).is_ok() && PtInRect(&r, p).as_bool() }
}

/// Whether Escape was pressed since the last call, and no click is under way.
fn escaped() -> bool {
    // SAFETY: reads the state of two keys.
    unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) != 0 && GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0 }
}

fn shown(h: HWND) -> bool {
    // SAFETY: state reads on a window handle; a stale one reads hidden.
    !h.is_invalid() && unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() } && !items::is_cloaked(h)
}
