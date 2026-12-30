//! The thumbnail flyout of the bar: hover, open, close, its mouse.

use super::*;

/// How long the pointer rests before something opens under it.
pub(in crate::win) fn hover_ms() -> u32 {
    let mut ms = 400u32;
    // SAFETY: fills a local.
    let _ = unsafe { SystemParametersInfoW(SPI_GETMOUSEHOVERTIME, 0, Some(&mut ms as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    ms.max(1)
}

impl Bar {
    pub(super) fn close_thumbs(&mut self) {
        if let Some(mut f) = self.thumbs.take() {
            f.park();
            self.parked_thumbs = Some(f);
        }
        self.thumb_want = None;
        // SAFETY: our own timers.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_OPEN);
            let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_CLOSE);
            let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_PEEK);
        }
    }

    pub(super) fn finish_thumb_close(&mut self) {
        // SAFETY: stops our timer and checks the current pointer after queued leave messages.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_THUMB_CLOSE) };
        let Some(flyout) = &self.thumbs else { return };
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
            let window = unsafe { WindowFromPoint(cursor) };
            let button_x = (cursor.x - self.window_rect().left) as f32 / self.scale();
            if window == flyout.hwnd || (window == self.hwnd && self.row().at(button_x) == Some(flyout.slot)) {
                return;
            }
        }
        log::line("thumbnails closed");
        self.close_thumbs();
    }

    /// The pointer is over `slot` (None: elsewhere): starts, switches or ends the thumbnails.
    pub(super) fn thumb_hover(&mut self, slot: Option<usize>) {
        use crate::thumbs::HoverStep;
        let windows = slot.is_some_and(|i| i > 0 && self.groups.get(i - 1).is_some_and(|g| !g.wins.is_empty()));
        let open = self.thumbs.as_ref().map(|f| f.slot);
        let (want, menu_up) = (self.thumb_want, self.menu_up);
        // SAFETY: timers on our own window.
        unsafe {
            match self.thumb_gate.step(open, want, slot, windows, menu_up) {
                HoverStep::Keep => {}
                HoverStep::Stay => {
                    let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_CLOSE);
                }
                HoverStep::Switch(i) => self.open_thumbs(i),
                HoverStep::CloseSoon => {
                    SetTimer(Some(self.hwnd), TIMER_THUMB_CLOSE, THUMB_CLOSE_MS, None);
                }
                HoverStep::Arm(i) => {
                    self.thumb_want = Some(i);
                    SetTimer(Some(self.hwnd), TIMER_THUMB_OPEN, hover_ms(), None);
                }
                HoverStep::Disarm => {
                    self.thumb_want = None;
                    let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_OPEN);
                }
                HoverStep::Close => self.close_thumbs(),
            }
        }
    }

    /// The thumbnails follow the keyboard (Win+T): after the hover delay on the first button, at
    /// once from a button to the next.
    pub(super) fn focus_thumbs(&mut self) {
        let slot = self.focus_slot().filter(|&i| i > 0 && self.groups.get(i - 1).is_some_and(|g| !g.wins.is_empty()));
        match slot {
            Some(i) if self.thumbs.is_some() => self.open_thumbs(i),
            Some(i) => {
                self.thumb_want = Some(i);
                // SAFETY: a timer on our own window.
                unsafe { SetTimer(Some(self.hwnd), TIMER_THUMB_OPEN, hover_ms(), None) };
            }
            None => self.close_thumbs(),
        }
    }

    /// A menu of the bar opens (true) or closes: no thumbnail flyout while it shows.
    pub(super) fn set_menu_up(&mut self, up: bool) {
        self.menu_depth = if up { self.menu_depth + 1 } else { self.menu_depth.saturating_sub(1) };
        self.menu_up = self.menu_depth > 0;
        if up {
            self.each_view(Bar::close_thumbs);
            self.side().leave_tip();
        }
    }

    pub(super) fn open_thumbs(&mut self, i: usize) {
        let cur = self.cur;
        // Close thumbnails on other monitors while reusing this view's window in place when open.
        for idx in 0..self.views.len() {
            if idx != cur {
                self.cur = idx;
                self.close_thumbs();
            }
        }
        self.cur = cur;
        self.thumb_want = None;
        // SAFETY: stops our own hover/close/peek timers before opening or switching.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_OPEN);
            let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_CLOSE);
            let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_PEEK);
        }
        self.side().leave_tip();
        let row = self.row();
        if i >= row.buttons {
            self.close_thumbs();
            return;
        }
        let Some(g) = self.groups.get(i - 1).cloned() else {
            self.close_thumbs();
            return;
        };
        let wins: Vec<HWND> = g.wins.iter().map(|h| HWND(*h as _)).collect();
        let k = self.scale();
        let icon = self.cached_group_image(&g);
        let wr = self.shown_rect();
        let anchor = wr.left + (row.cx(i) * k).round() as i32;
        let t = Instant::now();
        let bars = g.wins.iter().map(|h| self.taskband.thumbbars.get(h).cloned()).collect();
        let reused = self.thumbs.take().or_else(|| self.parked_thumbs.take());
        let result = match reused {
            Some(mut f) => match f.reopen(i, wins, bars, icon, anchor, wr.top, k, &self.theme) {
                Ok(()) => Ok((f, false)),
                Err(e) => {
                    f.park();
                    self.parked_thumbs = Some(f);
                    Err(e)
                }
            },
            None => ThumbFlyout::open(i, wins, bars, icon, anchor, wr.top, k, &self.theme).map(|f| (f, true)),
        };
        match result {
            Ok((f, fresh)) => {
                let mut r = RECT::default();
                // SAFETY: reads the flyout's rect.
                let _ = unsafe { GetWindowRect(f.hwnd, &mut r) };
                log::line(&format!(
                    "thumbnails open: button {i} {}, {} windows at {},{} {}x{} in {} ms",
                    g.app_key(),
                    g.wins.len(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    t.elapsed().as_millis()
                ));
                if fresh {
                    crate::win::drops::register(f.hwnd, self.hwnd);
                }
                self.thumbs = Some(f);
            }
            Err(e) => log::line(&format!("thumbnails: {e}")),
        }
    }

    /// A mouse message on the thumbnail flyout.
    pub(super) fn thumbs_mouse(&mut self, msg: u32, x: i32, y: i32) {
        let hwnd = self.hwnd;
        let theme = &self.theme;
        let Some(f) = self.views[self.cur].thumbs.as_mut() else { return };
        if matches!(msg, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONDBLCLK) {
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: f.hwnd, dwHoverTime: 0 };
            // SAFETY: tracks the pointer leaving our flyout; stops its close timer.
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
                let _ = KillTimer(Some(hwnd), TIMER_THUMB_CLOSE);
            }
        }
        match f.button_mouse(msg, x, y, theme) {
            ButtonEvent::NotMine => {}
            ButtonEvent::Handled => return,
            ButtonEvent::Clicked { window, id, dismiss } => {
                let wp = crate::thumbbar::click_wparam(id);
                // SAFETY: tells the app its thumbnail button was clicked, as Explorer does; a stale handle only fails.
                let ok = unsafe { PostMessageW(Some(window), WM_COMMAND, WPARAM(wp), LPARAM(0)) }.is_ok();
                log::line(&format!("thumbnail button click {:?}: id {id}, WM_COMMAND {wp:#x} posted {ok}, dismiss {dismiss}", window.0));
                if dismiss {
                    self.close_thumbs();
                }
                return;
            }
        }
        match msg {
            WM_MOUSEMOVE => {
                let h = f.hit(x, y);
                if h != f.hover {
                    if h.map(|(i, _)| i) != f.hover.map(|(i, _)| i) {
                        f.end_peek();
                        // SAFETY: restart the dwell timer for the new thumbnail, if any.
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_THUMB_PEEK);
                            if h.is_some() {
                                SetTimer(Some(hwnd), TIMER_THUMB_PEEK, THUMB_PEEK_MS, None);
                            }
                        }
                    }
                    f.hover = h;
                    f.draw(theme);
                }
            }
            WM_MOUSELEAVE => {
                f.presses.cancel();
                f.end_peek();
                f.hover = None;
                f.draw(theme);
                // SAFETY: timers on our own window.
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_THUMB_PEEK);
                    SetTimer(Some(hwnd), TIMER_THUMB_CLOSE, THUMB_CLOSE_MS, None);
                }
            }
            WM_CANCELMODE | WM_CAPTURECHANGED => f.presses.cancel(),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => {
                let middle = matches!(msg, WM_MBUTTONDOWN | WM_MBUTTONDBLCLK);
                if !middle && let Some(step) = f.scroll_at(x, y) {
                    f.presses.down_scroll(step);
                } else {
                    f.presses.down(f.hit(x, y), middle, f.hover);
                }
            }
            WM_LBUTTONUP | WM_MBUTTONUP => {
                use crate::thumbs::Release;
                let middle = msg == WM_MBUTTONUP;
                if !middle && let Some(step) = f.scroll_at(x, y) {
                    if f.presses.release_scroll(step) && f.scroll(step, theme) {
                        // SAFETY: the previous row's dwell timer belongs to our bar.
                        let _ = unsafe { KillTimer(Some(hwnd), TIMER_THUMB_PEEK) };
                    }
                    return;
                }
                match f.presses.release(f.hit(x, y), middle) {
                    Some(Release::Close(i)) => {
                        let w = f.wins[i];
                        log::line(&format!("thumbnail close {:?}", w.0));
                        // SAFETY: asks the window to close, like its own close button.
                        let _ = unsafe { PostMessageW(Some(w), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
                    }
                    Some(Release::Activate(i)) => {
                        let w = f.wins[i];
                        log::line(&format!("thumbnail click {:?}", w.0));
                        self.push(Effect::Activate(w));
                    }
                    None => return,
                }
                self.close_thumbs();
            }
            _ => {}
        }
    }
}
