//! Auto-hide: the slide, what reveals and what holds the bar, and fullscreen apps.

use super::*;

impl Bar {
    /// Auto-hide: starts sliding the bar in or out.
    pub(super) fn slide_to(&mut self, show: bool) {
        if show && self.settings.aside || !presence::rearms(self.settings.autohide, self.want_shown, show, self.settled.get()) {
            return;
        }
        self.want_shown = show;
        self.slide_at = Instant::now();
        log::line(&format!("autohide: {}", if show { "show" } else { "hide" }));
        if show {
            self.window.set(crate::win::presence::uncloak(self.hwnd, self.window.get()));
        }
        // SAFETY: timers on our own window.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_HIDE);
            SetTimer(Some(self.hwnd), TIMER_SLIDE, 8, None);
        }
        self.sync_reveal_timer();
    }

    pub(super) fn sync_reveal_timer(&self) {
        // One timer watches the edges of every hidden bar.
        let bar = self.views[0].hwnd;
        let due = self.views.iter().any(|v| presence::reveal_due(v.want_shown, v.settled.get()));
        // SAFETY: these timers belong to the bar on this thread.
        unsafe {
            if self.settings.autohide && !self.settings.aside && due {
                SetTimer(Some(bar), TIMER_REVEAL, REVEAL_CHECK_MS, None);
            } else {
                let _ = KillTimer(Some(bar), TIMER_REVEAL);
            }
        }
    }

    pub(super) fn fullscreen_changed(&mut self, foreground: HWND) {
        self.read_fullscreen(foreground, false);
    }

    /// `moved`: only the place of a window changed (`AppBarHost::front_changed`).
    pub(super) fn read_fullscreen(&mut self, foreground: HWND, moved: bool) {
        self.on_primary(|b| {
            let (hwnd, monitor, scale) = b.ctx();
            let asks = b.side().on_foreground(foreground, moved, &Ctx { hwnd, monitor, scale, theme: &b.theme });
            b.asks(asks);
        });
        self.each_view(|b| {
            if !b.is_primary() {
                let on = b.side().proto.get().appbars.covers(&b.monitor);
                if std::mem::replace(&mut b.fullscreen, on) != on {
                    b.push(Effect::Topmost(!on));
                }
            }
            if b.covered() {
                b.slide_to(false);
            }
        });
        self.publish_keys(foreground);
    }

    /// Whether `h` is a fullscreen app that covers a monitor.
    pub(super) fn is_cover(&self, h: HWND) -> bool {
        self.side.try_get().is_ok_and(|s| s.proto.try_get().is_ok_and(|p| p.appbars.is_cover(h)))
    }

    pub(super) fn maybe_reveal(&mut self) {
        if !self.settings.autohide || !presence::reveal_due(self.want_shown, self.settled.get()) {
            return;
        }
        let mut pt = POINT::default();
        // SAFETY: takes a screen-coordinate snapshot, independent of window hit testing.
        if unsafe { GetCursorPos(&mut pt) }.is_err()
            || !S::at_reveal_edge(crate::win::appbars::to_rect(self.monitor), pt.x, pt.y)
        {
            return;
        }
        // The foreground can enter or leave borderless mode without changing windows.
        self.read_fullscreen(unsafe { GetForegroundWindow() }, true);
        if !self.covered() {
            self.push(Effect::Topmost(true));
            self.slide_to(true);
        }
    }

    /// Auto-hide: Start, search, quick settings or the notification center came to the front, so
    /// the bar slides in and stays while it is there, as on Windows 11.
    /// `event` is the window a foreground event named: quick settings can take the foreground
    /// while `GetForegroundWindow` still reads null, so that window counts too. A null foreground
    /// gets one more look shortly after.
    pub(super) fn surface_reveal(&mut self, event: Option<HWND>) {
        self.each_view(|b| b.surface_reveal_view(event));
    }

    fn surface_reveal_view(&mut self, event: Option<HWND>) {
        // SAFETY: a plain query.
        let current = unsafe { GetForegroundWindow() };
        let shown = !presence::reveal_due(self.want_shown, self.settled.get());
        let (autohide, cached) = (self.settings.autohide, self.covered());
        if !autohide || shown {
            return;
        }
        // Only a foreground event arms the second look, so a lasting null foreground polls once.
        let from_event = event.is_some();
        // SAFETY: a visibility read on a window handle (a stale one reads false).
        let event = event.filter(|h| !h.is_invalid() && unsafe { IsWindowVisible(*h) }.as_bool());
        let surface = crate::surfaces::surface_window(event, (!current.is_invalid()).then_some(current), |h| tasks::holds_bar(h) && self.surface_here(h));
        let (fg, holds) = (surface.unwrap_or(current), surface.is_some());
        if !holds && from_event && current.is_invalid() {
            log::line(&format!("autohide: foreground reads null (event {:?}), looking again", event.map(|h| h.0)));
            // SAFETY: a timer on our own window.
            unsafe { SetTimer(Some(self.views[0].hwnd), TIMER_SURFACE, 150, None) };
        }
        // Start over a fullscreen app: the cached state is the app's, so read the surface's own.
        let refresh = || {
            self.fullscreen_changed(fg);
            self.covered()
        };
        if !crate::surfaces::reveal(autohide, shown, holds, cached, refresh) {
            return;
        }
        log::line("autohide: a shell surface holds the bar");
        self.push(Effect::Topmost(true));
        self.slide_to(true);
    }

    /// One slide frame; false once it arrived.
    pub(super) fn slide_step(&mut self) -> bool {
        let dt = self.slide_at.elapsed().as_secs_f32() * 1000.0;
        self.slide_at = Instant::now();
        let (target, ms) = if self.want_shown { (1.0, S::SHOW_MS) } else { (0.0, S::HIDE_MS) };
        // Linear progress through the slide, eased on placement.
        let step = dt / ms;
        self.shown = if target > self.shown { (self.shown + step).min(1.0) } else { (self.shown - step).max(0.0) };
        self.place_slide();
        if self.shown != target {
            return true;
        }
        if self.settled.get() {
            log::line(&format!("autohide: {} at {:?}", if self.want_shown { "shown" } else { "hidden" }, self.window_rect()));
        }
        // The edge stays watched while the bar is out of sight or its reveal did not settle.
        self.sync_reveal_timer();
        false
    }

    /// Where the slide has the bar, `h_px` tall: right under its monitor out of sight, on the
    /// slide or in place.
    pub(super) fn slide_top(&self, h_px: i32) -> i32 {
        // Auto-hide just turned off still slides the bar back in.
        if !self.settings.autohide && self.shown >= 1.0 {
            return self.monitor.bottom - h_px;
        }
        let k = if self.want_shown { S::ease_out(self.shown) } else { 1.0 - S::ease_out(1.0 - self.shown) };
        S::slide_top(self.monitor.bottom, h_px, k)
    }

    /// The window state the slide wants now; out of sight, cloaked only on a park clear of every
    /// monitor at this moment.
    pub(super) fn wanted(&self) -> Presence {
        presence::presence(self.settings.autohide, self.want_shown, self.shown, || crate::win::presence::park_clear(self.monitor, self.h_px))
    }

    /// Moves the bar to its slide spot, noting whether the window is now as the slide wants it.
    pub(super) fn place_slide(&self) {
        let next = self.wanted();
        // The left `place` gave it, 1 px in from a neighbour monitor's edge (`geom::bar_span`).
        let left = self.window_rect().left;
        let (now, moved) = crate::win::presence::move_to(self.hwnd, left, self.slide_top(self.h_px), self.window.get(), next);
        self.window.set(now);
        self.settled.set(presence::settled(now, next, moved));
    }

    /// Auto-hide: the pointer left; hide unless a flyout or the keyboard keeps the bar.
    pub(super) fn maybe_hide(&mut self) {
        if !self.settings.autohide {
            return;
        }
        let mut pt = POINT::default();
        // SAFETY: reads the cursor position.
        let cursor_read = unsafe { GetCursorPos(&mut pt) }.is_ok();
        // SAFETY: reads the foreground window.
        let fg = unsafe { GetForegroundWindow() };
        let held_open = self.thumbs.is_some() || self.side().flyout.is_some() || fg == self.hwnd || (tasks::holds_bar(fg) && self.surface_here(fg));
        let bar = S::hold_rect(crate::win::appbars::to_rect(self.monitor), crate::win::appbars::to_rect(self.window_rect()));
        if !cursor_read || !S::should_hide(bar, pt.x, pt.y, held_open) {
            // SAFETY: a timer on our own window.
            unsafe { SetTimer(Some(self.hwnd), TIMER_HIDE, S::HIDE_DELAY_MS, None) };
            return;
        }
        self.slide_to(false);
    }
}
