//! While Smooth runs in the bar's place, or is about to at sign-in: the bar goes out of sight as with auto-hide and stays
//! there, under the other windows, and keeps answering apps. It reserves the strip Smooth's bar
//! needs on each monitor, which nobody does without explorer.

use super::*;
use crate::appbar::Rect;
use crate::win::{own_icon, presence::monitors, workarea};

/// Windows' settings for the bar, set aside while Smooth has its place.
pub(super) fn settings(smooth: &Smooth) -> Settings {
    let s = settings::read();
    if smooth.has_place() { s.set_aside() } else { s }
}

/// The strip kept off the work area of `monitor`: the bar's own, or the one Smooth's bar needs.
pub(super) fn reserved(settings: &Settings, smooth: &Smooth, monitor: &RECT, h_px: i32, primary: bool) -> Rect {
    if settings.aside {
        return smooth.strip(to_rect(*monitor), monitor_dpi(monitor), primary);
    }
    Rect { top: monitor.bottom - settings.reserved_height(h_px), ..to_rect(*monitor) }
}

impl Bar {
    /// Smooth started, stopped or changed its settings: gives it the place, or takes it back.
    pub(super) fn smooth_changed(&mut self) {
        let hwnd = self.views[0].hwnd;
        if self.smooth.refresh(hwnd, WM_APP_SMOOTH) {
            self.place_changed();
        }
    }

    /// A Smooth that starts with the session had its time to come.
    pub(super) fn smooth_late(&mut self) {
        if self.smooth.give_up() {
            log::line("smooth: did not come, the bar takes its place back");
            self.place_changed();
        }
    }

    fn place_changed(&mut self) {
        let was = self.settings.aside;
        // SAFETY: a plain query.
        self.publish_keys(unsafe { GetForegroundWindow() });
        self.reload_settings();
        let back = was && !self.settings.aside;
        // Before `TakeTray` asks every app for its icon.
        own_icon::show(self.settings.aside);
        if back {
            for view in &self.views {
                // Smooth hides the taskbars it knows, and shows them again only when it can.
                // SAFETY: posted to our own window.
                let _ = unsafe { ShowWindowAsync(view.hwnd, SW_SHOWNA) };
            }
        }
        self.on_primary(|b| {
            b.push(Effect::Reposition);
            if back {
                // Smooth had the calls meanwhile: which icons are left is not known here.
                let (hwnd, monitor, scale) = b.ctx();
                let asks = b.side().forget_icons(&Ctx { hwnd, monitor, scale, theme: &b.theme });
                b.asks(asks);
                b.push(Effect::TakeTray);
            }
        });
    }

    /// Tells the keyboard hook which keys are Smooth's with `foreground` in front.
    pub(super) fn publish_keys(&self, foreground: HWND) {
        self.smooth.publish_keys(self.cmd, self.is_cover(foreground).then_some(foreground));
    }

    /// The strip of the bar that runs in this one's place, when it has one.
    pub(super) fn strip(&self) -> Option<RECT> {
        let strip = self.reserved_rect();
        (self.settings.aside && !strip.is_empty()).then(|| from_rect(strip))
    }

    /// The height Smooth's bar takes at the bottom of each monitor.
    pub(super) fn strip_heights(&self) -> Vec<(isize, i32)> {
        let primary = to_rect(primary_monitor());
        let height = |m: Rect| {
            let strip = self.smooth.strip(m, monitor_dpi(&from_rect(m)), m == primary);
            if strip.top > m.top { m.bottom - strip.top } else { 0 }
        };
        monitors().unwrap_or_default().into_iter().map(|m| (second::display_id(&from_rect(m)), height(m))).collect()
    }

    /// Reserves Smooth's strip on the monitors that have no bar of ours, and gives back those it
    /// needs no more.
    pub(super) fn lend_strips(&mut self) {
        let Some(all) = monitors() else { return };
        let before = std::mem::take(&mut self.lent_strips);
        for m in all {
            if self.views.iter().any(|v| to_rect(v.monitor) == m) {
                continue;
            }
            let bounds = from_rect(m);
            let strip = if self.settings.aside { self.smooth.strip(m, monitor_dpi(&bounds), false) } else { Rect::default() };
            if !strip.is_empty() {
                workarea::apply_on(bounds, from_rect(m.less(strip)));
                self.lent_strips.push(m);
            } else if before.contains(&m) {
                workarea::apply_on(bounds, bounds);
            }
        }
    }

    /// Gives back every strip `lend_strips` took.
    pub(super) fn return_strips(&mut self) {
        let now = monitors();
        for m in std::mem::take(&mut self.lent_strips).into_iter().filter(|m| now.as_ref().is_none_or(|now| now.contains(m))) {
            workarea::apply_on(from_rect(m), from_rect(m));
        }
    }
}
