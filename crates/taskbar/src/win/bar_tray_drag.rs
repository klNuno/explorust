use super::{Bar, Ctx, Effect, LPARAM, drag};
use crate::geom::BAR_H;
use crate::right::{Hit, TRAY_SLOT};
use crate::tray::{self, Event};
use crate::right::Layout;
use crate::tray_drag_flyout::{self, Flyout, Step};
use crate::tray_drop::{self, Area, BarHit, BarPreview, Drop};
use crate::win::{context, scene::TrayDragView, tray_settings::Registration};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, GetWindowRect, SM_SWAPBUTTON, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
};

pub(super) struct TrayDrag {
    from: Registration,
    owner: HWND,
    down: Event,
    start: POINT,
    active: bool,
    temporary_flyout: bool,
    /// The flyout at the press, put back when the drag is cancelled.
    flyout_before: Flyout,
    target: Option<Drop>,
    last: POINT,
    /// The pointer's bar x while it drags a bar icon over the bar's icons.
    x: Option<f32>,
}

impl Bar {
    pub(super) fn tray_down(&mut self, hwnd: HWND, lp: LPARAM, double_click: bool) -> bool {
        let last = self.last_tray_click.take();
        let Some(i) = self.tray_at(hwnd, lp) else {
            return false;
        };
        let Some(start) = screen_point(hwnd, lp) else {
            return false;
        };
        self.center_cancel();
        self.close_thumbs();
        let hit = (hwnd == self.hwnd).then(|| self.right_hit(lp)).flatten();
        self.side().hold_icon(hit);
        let from = Registration::icon(&self.side().proto.get().tray.tray.icons[i]);
        self.tray_drag = Some(TrayDrag {
            from,
            owner: hwnd,
            down: tray::left_press(double_click, last == Some((hwnd, from))),
            start,
            active: false,
            temporary_flyout: false,
            flyout_before: self.flyout_state(),
            target: None,
            last: start,
            x: None,
        });
        self.effects.push(Effect::CaptureWindow(hwnd));
        self.animate();
        self.paint();
        true
    }

    pub(super) fn tray_move(&mut self, hwnd: HWND, lp: LPARAM) -> bool {
        if self.tray_drag.is_none() {
            return false;
        }
        if let Some(point) = screen_point(hwnd, lp) {
            self.update_tray_drag(point, false);
            self.paint();
        }
        true
    }

    fn update_tray_drag(&mut self, point: POINT, releasing: bool) {
        let Some(mut movement) = self.tray_drag.take() else {
            return;
        };
        let Some(i) = self.tray_registration(movement.from) else {
            self.end_tray_drag(movement, true);
            return;
        };
        if !movement.active
            && !drag::past_threshold(point.x - movement.start.x, point.y - movement.start.y)
        {
            self.tray_drag = Some(movement);
            return;
        }
        // A stationary cursor can be over a different slot when a tray icon comes or goes.
        if !releasing && movement.active && point == movement.last {
            self.tray_drag = Some(movement);
            return;
        }
        movement.last = point;
        movement.active = true;
        let is_visible = self.side().proto.get().tray.tray.icons[i].promoted;
        let from = if is_visible { Area::Bar } else { Area::Overflow };
        let rect = self.window_rect();
        let scale = self.scale();
        let x = (point.x - rect.left) as f32 / scale;
        let y = (point.y - rect.top) as f32 / scale;
        let l = self.side().layout.clone();
        let hit = (0.0..BAR_H).contains(&y).then(|| l.hit(x, y)).flatten();
        // Windows opens the flyout when a bar icon is dragged over the chevron or just above the
        // notification area, so it can be dropped among the hidden icons. A flyout open before the
        // drag stays as it is until the icon enters it, then opens a cell for it.
        let entering = hit == Some(Hit::Chevron)
            || ((-75.0..0.0).contains(&y) && (l.left() - TRAY_SLOT..l.icons_right()).contains(&x))
            || self.flyout_rect().is_some_and(|r| in_rect(point, r));
        if let Step::Open { room } = tray_drag_flyout::during(is_visible, self.flyout_state(), entering) {
            self.reopen_flyout(room);
            movement.temporary_flyout |= self.side().flyout.is_some();
        }
        let flyout_rect = self.flyout_rect();
        let in_flyout = self.side().flyout.as_ref().zip(flyout_rect).filter(|(_, r)| in_rect(point, *r)).map(|(f, r)| {
            let k = f.popup.scale;
            let slots = f.icons.len() + usize::from(from == Area::Bar);
            tray_drop::flyout_slot(slots, (point.x - r.left) as f32 / k, (point.y - r.top) as f32 / k)
        });
        let exact = match hit {
            Some(Hit::Icon(slot)) => Some(BarHit::Icon(slot)),
            Some(Hit::Chevron) => Some(BarHit::Chevron),
            _ => None,
        };
        // Below the flyout, between icons or left of the chevron: the nearest slot.
        let l = self.side().layout.clone();
        let zone_left = flyout_rect.map_or(l.left(), |r| ((r.left - rect.left) as f32 / scale).min(l.left()));
        let on_bar = (0.0..BAR_H).contains(&y);
        let bar_hit = if on_bar { tray_drop::bar_hit(from, exact, x, &l.icons, (zone_left, l.icons_right())) } else { exact };
        let overflow_len = {
            let side = self.side();
            side.flyout.as_ref().map_or_else(|| side.proto.get().tray.overflow().len(), |f| f.icons.len())
        };
        movement.target = tray_drop::target(from, bar_hit, in_flyout, overflow_len);
        // Along the bar the dragged icon follows the pointer; from the flyout it shows in the
        // slot the incumbents open for it (`tray_visual`).
        movement.x = if from == Area::Bar && matches!(hit, Some(Hit::Icon(_))) { Some(x) } else { None };
        // The flyout previews the drop either way: a place opened for the icon, or its cell
        // closed up while the bar shows it.
        self.side().preview_flyout(movement.target.map(|to| (i, to)), &self.theme);
        self.side().pressed = None;
        self.side().on_leave(false);
        self.tray_drag = Some(movement);
    }

    pub(super) fn tray_up(&mut self, hwnd: HWND, lp: LPARAM) -> bool {
        if self.tray_drag.is_none() {
            return false;
        }
        if let Some(point) = screen_point(hwnd, lp) {
            self.finish_tray_drag(point);
        } else {
            self.cancel_drag();
        }
        true
    }

    fn finish_tray_drag(&mut self, point: POINT) {
        self.update_tray_drag(point, true);
        let Some(movement) = self.tray_drag.take() else {
            return;
        };
        if movement.active {
            if movement.target.is_none() {
                super::log::line(&format!("tray drag dropped at {},{} with no target", point.x, point.y));
                self.end_tray_drag(movement, true);
                return;
            }
            if let Some(i) = self.tray_registration(movement.from)
                && let Some(to) = movement.target
            {
                let from = if self.side().proto.get().tray.tray.icons[i].promoted { Area::Bar } else { Area::Overflow };
                if let Err(e) = self.side().proto.get().tray.relocate(i, to) {
                    super::log::line(&format!("tray drop not saved: {e}"));
                }
                // A reorder inside the flyout leaves it open with the new order, like Windows;
                // an icon leaving or joining it closes it.
                if from == Area::Overflow && to.area == Area::Overflow && !movement.temporary_flyout {
                    let (hwnd, monitor, scale) = self.ctx();
                    self.side().refresh_flyout(&Ctx { hwnd, monitor, scale, theme: &self.theme });
                } else {
                    self.side().close_flyout();
                }
            }
        } else {
            self.tray_click(&movement, point);
        }
        self.end_tray_drag(movement, false);
    }

    fn tray_click(&mut self, press: &TrayDrag, point: POINT) {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(press.owner, &mut rect) }.is_err() || !in_rect(point, rect) {
            return;
        }
        let x = point.x - rect.left;
        let y = point.y - rect.top;
        let lp = LPARAM(((y as u16 as usize) << 16 | x as u16 as usize) as isize);
        let Some(i) = self.tray_at(press.owner, lp) else {
            return;
        };
        if Registration::icon(&self.side().proto.get().tray.tray.icons[i]) != press.from {
            return;
        }
        self.last_tray_click = Some((press.owner, press.from));
        if press.owner == self.hwnd {
            let hit = self.right_hit(lp);
            let (hwnd, monitor, scale) = self.ctx();
            self.side().on_down(hit, press.down);
            let asks = self.side().on_up(
                hit,
                false,
                &Ctx {
                    hwnd,
                    monitor,
                    scale,
                    theme: &self.theme,
                },
            );
            self.asks(asks);
        } else {
            let down = if press.down == Event::LeftDouble { WM_LBUTTONDBLCLK } else { WM_LBUTTONDOWN };
            self.side().flyout_mouse(down, x, y, &self.theme);
            let picked = self.side().flyout_mouse(WM_LBUTTONUP, x, y, &self.theme);
            if let Some((sx, _)) = picked {
                self.effects.push(Effect::Context(
                    context::Kind::Explorust,
                    sx,
                    self.window_rect().top,
                ));
            }
        }
    }

    /// Ends the drag; a `cancelled` one puts the flyout back as it was at the press.
    fn end_tray_drag(&mut self, press: TrayDrag, cancelled: bool) {
        self.side().pressed = None;
        self.side().preview_flyout(None, &self.theme);
        let step = if cancelled {
            tray_drag_flyout::cancelled(press.flyout_before, self.flyout_state())
        } else if press.temporary_flyout && press.flyout_before == Flyout::Closed {
            Step::Close
        } else {
            Step::Keep
        };
        match step {
            Step::Keep => {}
            Step::Close => self.side().close_flyout(),
            Step::Open { room } => self.reopen_flyout(room),
        }
        self.effects.push(Effect::Capture(false));
        self.paint();
    }

    fn flyout_state(&self) -> Flyout {
        self.side().flyout.as_ref().map_or(Flyout::Closed, |f| Flyout::Open { room: f.room > 0 })
    }

    fn flyout_rect(&self) -> Option<RECT> {
        self.side().flyout.as_ref().and_then(|f| {
            let mut r = RECT::default();
            unsafe { GetWindowRect(f.popup.hwnd, &mut r) }.is_ok().then_some(r)
        })
    }

    /// Opens the flyout without taking the focus, with `room` empty cells, closing the open one
    /// first.
    fn reopen_flyout(&mut self, room: usize) {
        self.side().close_flyout();
        let (hwnd, monitor, scale) = self.ctx();
        let _ = self.side().open_flyout(&Ctx { hwnd, monitor, scale, theme: &self.theme }, false, room);
    }

    pub(super) fn cancel_drag(&mut self) -> bool {
        if let Some(press) = self.tray_drag.take() {
            let cancelled = press.active;
            self.end_tray_drag(press, cancelled);
            return true;
        }
        self.center_cancel()
    }

    pub(super) fn drag_tick(&mut self) {
        let tray = self.tray_drag.is_some();
        if !tray && !self.center_held() {
            return;
        }
        if unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } < 0 {
            self.cancel_drag();
            return;
        }
        let held = primary_button_down();
        if !tray && !held {
            self.center_cancel();
            return;
        }
        // Background windows cannot capture globally. Keep tracking when the pointer goes
        // between the bar and its independently hosted overflow flyout.
        let mut pos = POINT::default();
        if unsafe { GetCursorPos(&mut pos) }.is_ok() {
            if tray && held {
                self.update_tray_drag(pos, false);
            } else if tray {
                self.finish_tray_drag(pos);
            } else if !in_rect(pos, self.window_rect()) {
                self.center_cancel();
            }
        } else if !held {
            self.cancel_drag();
        }
    }

    fn tray_at(&self, hwnd: HWND, lp: LPARAM) -> Option<usize> {
        if hwnd == self.hwnd {
            let hit = self.right_hit(lp);
            return self.side().icon_at(hit);
        }
        let (x, y) = drag::point(lp);
        let side = self.side();
        let f = side.flyout.as_ref().filter(|f| f.popup.hwnd == hwnd)?;
        f.icons.get(&side.proto.get().tray.tray.icons, f.hit(x, y)?)
    }

    fn tray_registration(&self, key: Registration) -> Option<usize> {
        self.side()
            .proto
            .get()
            .tray
            .tray
            .icons
            .iter()
            .position(|icon| Registration::icon(icon) == key && !icon.hidden)
    }

    pub(super) fn tray_drag_handle(&self) -> Option<isize> {
        let drag = self.tray_drag.as_ref().filter(|d| d.active)?;
        let i = self.tray_registration(drag.from)?;
        Some(self.side().proto.get().tray.tray.icons[i].hicon)
    }

    /// The bar during a drag, from the drop's own orders (`tray_drop::bar_preview`): the
    /// incumbents in the slots the drop leaves them, the dragged icon in the gap at the drop slot
    /// or, when it goes into the flyout, nowhere on the bar.
    pub(super) fn tray_visual(&self) -> Option<TrayDragView> {
        let drag = self.tray_drag.as_ref()?;
        let (i, p, l) = self.tray_preview()?;
        let dragged = p.dragged.map(|slot| {
            let gap = l.icons.get(slot).copied().unwrap_or((l.icons_right() - TRAY_SLOT, l.icons_right()));
            (drag.x.unwrap_or((gap.0 + gap.1) / 2.0), self.side().proto.get().tray.tray.icons[i].hicon)
        });
        Some(TrayDragView {
            slots: p.slots.iter().map(|s| s.and_then(|k| l.icons.get(k).copied())).collect(),
            chevron: l.chevron,
            dragged,
        })
    }
}

impl Bar {
    /// The bar a drag would leave: the dragged icon, the drop's orders (`tray_drop::bar_preview`)
    /// and the right side laid out for them. None when the bar does not change (no target, or a
    /// reorder inside the flyout).
    fn tray_preview(&self) -> Option<(usize, BarPreview, Layout)> {
        let drag = self.tray_drag.as_ref().filter(|d| d.active)?;
        let to = drag.target?;
        let i = self.tray_registration(drag.from)?;
        let (visible, overflow) = {
            let side = self.side();
            {
                let p = side.proto.get();
                (p.tray.visible(), p.tray.overflow())
            }
        };
        if to.area == Area::Overflow && !visible.contains(&i) {
            return None;
        }
        let p = tray_drop::bar_preview(&visible, &overflow, i, to);
        let l = self.side().layout_for(p.icons, p.chevron);
        Some((i, p, l))
    }

    /// The notification area's left edge as drawn, the drop preview's during a drag onto the
    /// bar: the task row and the embedded tray window stay clear of it (`tray_edge`).
    pub(super) fn tray_left(&self) -> f32 {
        let preview = self.tray_preview().map(|(_, _, l)| l);
        crate::tray_edge::reserved_left(&self.side().layout, preview.as_ref())
    }
}

fn primary_button_down() -> bool {
    // GetAsyncKeyState checks physical buttons. Mouse messages use the logical mapping.
    let button = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 {
        VK_RBUTTON
    } else {
        VK_LBUTTON
    };
    unsafe { GetAsyncKeyState(button.0 as i32) < 0 }
}

fn screen_point(hwnd: HWND, lp: LPARAM) -> Option<POINT> {
    let (x, y) = drag::point(lp);
    let mut pt = POINT { x, y };
    unsafe { ClientToScreen(hwnd, &mut pt) }
        .as_bool()
        .then_some(pt)
}

fn in_rect(point: POINT, rect: RECT) -> bool {
    (rect.left..rect.right).contains(&point.x) && (rect.top..rect.bottom).contains(&point.y)
}
