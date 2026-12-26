//! The bars of the other monitors (`Shell_SecondaryTrayWnd`): opened, moved and closed as the
//! displays and `MMTaskbarEnabled` change, the windows each shows, and their right side, the
//! clock and the show desktop corner.

use super::*;
use crate::displays::{self, Display};
use crate::settings::MultiMode;
use crate::win::{appbars::to_rect, presence::monitors, workarea};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};

const CLASS: PCWSTR = w!("Shell_SecondaryTrayWnd");

thread_local! {
    /// Their windows, known also while the bar is lent.
    static HWNDS: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn is_second(hwnd: HWND) -> bool {
    HWNDS.with(|h| h.borrow().contains(&(hwnd.0 as isize)))
}

/// The messages a secondary bar takes; every other one is the primary bar's alone.
pub(super) fn takes(msg: u32) -> bool {
    matches!(msg, WM_MOUSEACTIVATE | WM_MOUSEFIRST..=WM_MBUTTONDBLCLK | WM_MOUSELEAVE | WM_CANCELMODE | WM_CAPTURECHANGED
        | WM_TIMER | WM_PAINT | WM_SIZE | WM_DPICHANGED | WM_CLOSE)
}

/// The monitor a window is on, or was before it was minimized.
pub(super) fn monitor_of(h: HWND) -> isize {
    // SAFETY: a plain query on a window handle.
    unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) }.0 as isize
}

pub(super) fn display_id(monitor: &RECT) -> isize {
    fullscreen::monitor_at(monitor).0 as isize
}

fn open(d: &Display, theme: &Theme, settings: &Settings) -> windows_core::Result<View> {
    let b = d.bounds;
    let monitor = RECT { left: b.left, top: b.top, right: b.right, bottom: b.bottom };
    let hwnd = new_window(CLASS, monitor)?;
    style_bar(hwnd);
    crate::win::drops::register(hwnd, hwnd);
    let top = |h_px| if settings.autohide { S::slide_top(monitor.bottom, h_px, 0.0) } else { monitor.bottom - h_px };
    match place(hwnd, monitor, theme, top) {
        Ok((h_px, scene)) => {
            let (window, settled) = first_show(hwnd, monitor, h_px, settings.autohide);
            log::line(&format!("secondary bar {:?} on {b:?}: {h_px} px", hwnd.0));
            Ok(View::new(hwnd, monitor, h_px, scene, settings.autohide, window, settled))
        }
        Err(e) => {
            crate::win::drops::revoke(hwnd);
            // SAFETY: the window made above.
            let _ = unsafe { DestroyWindow(hwnd) };
            Err(e)
        }
    }
}

/// Closes a secondary bar and gives its strip back to the monitor, when that one is still there.
pub(super) fn close(view: View) {
    let (hwnd, monitor) = (view.hwnd, view.monitor);
    drop(view);
    crate::win::drops::revoke(hwnd);
    // SAFETY: a window of this thread.
    let _ = unsafe { DestroyWindow(hwnd) };
    if monitors().is_some_and(|all| all.contains(&to_rect(monitor))) {
        workarea::apply_on(monitor, monitor);
    }
    HWNDS.with(|h| h.borrow_mut().retain(|x| *x != hwnd.0 as isize));
    log::line(&format!("secondary bar {:?} closed", hwnd.0));
}

impl Bar {
    /// Opens, hands over and closes the secondary bars for the monitors there are now. Each kept
    /// bar is placed by the reposition that follows.
    pub(super) fn sync_displays(&mut self) {
        let Some(all) = monitors() else { return };
        let all: Vec<Display> = all.into_iter().map(|bounds| {
            let id = display_id(&RECT { left: bounds.left, top: bounds.top, right: bounds.right, bottom: bounds.bottom });
            Display { id, bounds }
        }).collect();
        let wanted = displays::secondary(to_rect(primary_monitor()), &all, self.settings.all_displays);
        let mut old: Vec<Option<View>> = self.views.drain(1..).map(Some).collect();
        let bars: Vec<Display> = old.iter().flatten().map(|v| Display { id: v.display, bounds: to_rect(v.monitor) }).collect();
        for (d, slot) in wanted.iter().zip(displays::assign(&bars, &wanted)) {
            let view = match slot.and_then(|i| old[i].take()) {
                Some(view) => Ok(view),
                None => open(d, &self.theme, &self.settings),
            };
            match view {
                Ok(mut view) => {
                    let b = d.bounds;
                    view.monitor = RECT { left: b.left, top: b.top, right: b.right, bottom: b.bottom };
                    view.display = d.id;
                    self.views.push(view);
                }
                Err(e) => log::line(&format!("secondary bar on {:?} failed: {e}", d.bounds)),
            }
        }
        HWNDS.with(|h| *h.borrow_mut() = self.views[1..].iter().map(|v| v.hwnd.0 as isize).collect());
        old.into_iter().flatten().for_each(close);
        self.views[0].display = display_id(&primary_monitor());
        self.refresh_homes();
        self.sync_reveal_timer();
    }

    /// Each display that has a bar, with the bar's height.
    pub(super) fn bar_heights(&self) -> Vec<(isize, i32)> {
        self.views.iter().map(|v| (display_id(&v.monitor), v.h_px)).collect()
    }

    /// Whether each bar's buttons depend on the monitors the windows are on.
    fn by_monitor(&self) -> bool {
        self.views.len() > 1 && self.settings.multi_mode != MultiMode::All
    }

    pub(super) fn refresh_homes(&mut self) {
        self.homes.clear();
        if self.by_monitor() {
            let windows = self.model.groups().into_iter().flat_map(|g| g.wins);
            self.homes = windows.map(|h| (h, monitor_of(HWND(h as _)))).collect();
        }
    }

    /// A window with a button is on another monitor than at the last rebuild.
    pub(super) fn left_home(&self, h: HWND) -> bool {
        self.homes.get(&(h.0 as isize)).is_some_and(|&home| home != monitor_of(h))
    }

    /// The buttons of the current bar (`MMTaskbarMode`).
    pub(super) fn visible_groups(&self) -> Vec<Group> {
        if !self.by_monitor() {
            return self.model.groups();
        }
        let (mode, primary, here) = (self.settings.multi_mode, self.is_primary(), self.display);
        let mut groups = self.model.groups_of(|h| displays::shows(mode, primary, here, self.homes.get(&h).copied().unwrap_or(here)));
        groups.retain(|g| !g.wins.is_empty() || displays::shows_idle_pins(mode, primary));
        groups
    }

    /// A fullscreen app covers the current bar's monitor.
    pub(super) fn covered(&self) -> bool {
        if self.is_primary() { self.side().proto.get().appbars.fullscreen } else { self.fullscreen }
    }

    /// Start, search or a panel in front holds the bar of its own monitor, or the primary one
    /// when that monitor has none.
    pub(super) fn surface_here(&self, h: HWND) -> bool {
        let at = monitor_of(h);
        at == self.display || (self.is_primary() && !self.views.iter().any(|v| v.display == at))
    }

    /// Cancels the drag of whichever bar has one.
    pub(super) fn cancel_drags(&mut self) -> bool {
        let mut any = false;
        self.each_view(|b| any |= b.cancel_drag());
        any
    }

    /// A button press on a secondary bar's right side; false when it is elsewhere.
    pub(super) fn second_down(&mut self, hit: Option<Hit>) -> bool {
        if self.is_primary() {
            return false;
        }
        // Also drops a press whose capture was lost: its release never came.
        self.right_pressed = hit;
        if hit.is_none() {
            return false;
        }
        self.side().mute_tip(hit);
        self.close_thumbs();
        self.push(Effect::Capture(true));
        self.paint();
        true
    }

    /// The release of such a press: the clock opens the notifications (its menu with the right
    /// button), the corner shows the desktop. False without a press.
    pub(super) fn second_up(&mut self, hit: Option<Hit>, right: bool, x: i32) -> bool {
        let Some(pressed) = self.right_pressed.take() else { return false };
        self.push(Effect::Capture(false));
        let corner = self.settings.show_desktop;
        let menu = |b: &mut Bar, kind| {
            let r = b.shown_rect();
            b.push(Effect::Context(kind, r.left + x, r.top));
        };
        match (pressed, right) {
            _ if hit != Some(pressed) => {}
            (Hit::Clock, false) => self.push(Effect::Post(bus::Command::NotificationCenter)),
            (Hit::ShowDesktop, false) if corner => self.push(Effect::Post(bus::Command::ShowDesktop)),
            (Hit::Clock, true) => menu(self, context::Kind::Clock),
            (Hit::ShowDesktop, true) => menu(self, context::Kind::ShowDesktop),
            _ => {}
        }
        self.paint();
        true
    }
}
