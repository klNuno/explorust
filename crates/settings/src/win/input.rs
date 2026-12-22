use super::*;
use crate::view::KNOB;
use settings::options::{self, Kind};

/// What an arrow key or a notch of the wheel scrolls.
const LINE: f32 = 55.0;

impl Window {
    fn point(&self, lp: LPARAM) -> (f32, f32) {
        (
            (lp.0 as i16) as f32 / self.scale,
            ((lp.0 >> 16) as i16) as f32 / self.scale,
        )
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits.iter().rev().copied().find(|h| h.contains(x, y))
    }

    fn drag(&mut self, x: f32, hit: Hit) {
        let Action::Opacity(part) = hit.action else {
            return;
        };
        let (left, room) = (hit.rect.x + KNOB, hit.rect.w - 2.0 * KNOB);
        self.opacity(part, ((x - left) * 100.0 / room).round().clamp(0.0, 100.0) as u8);
    }

    /// Does what a click or Enter on `action` asks for. Returns the guard's command to run.
    fn activate(&mut self, action: Action) -> Option<(&'static str, PathBuf)> {
        self.model.focused = Some(action);
        match action {
            Action::Page(page) => {
                self.model.page = page;
                self.model.scroll = 0.0;
                self.model.error = false;
                self.model.undo = None;
            }
            Action::Switch(id) => {
                let item = TASKBAR.get(id as usize)?;
                let raw = self.model.values.get(id as usize).copied().flatten();
                self.set_option(id, options::flipped(raw, item.default));
                return None;
            }
            Action::Pick(id, i) => {
                if let Kind::Choices(list) = TASKBAR.get(id as usize)?.kind {
                    self.set_option(id, list.get(i as usize)?.0);
                }
                return None;
            }
            Action::Material(part, material) if self.model.doc.get(part).material != material => {
                self.commit(|doc| {
                    let style = doc.get(part);
                    doc.set(part, Style { material, ..style });
                });
                return None;
            }
            Action::Everywhere(part) => {
                self.replace(action, |ui| {
                    ui.commit(|doc| {
                        let style = doc.get(part);
                        view::surfaces().for_each(|p| doc.set(p, style));
                    })
                });
                return None;
            }
            Action::Reset(part) => {
                self.replace(action, |ui| ui.commit(|doc| doc.reset(part)));
                return None;
            }
            Action::RestoreAll => {
                self.replace(action, |ui| ui.after_save(Document::restore_defaults()));
                return None;
            }
            Action::Undo => {
                if let Some((done, mut before)) = self.model.undo.take() {
                    self.model.focused = Some(done);
                    self.after_save(before.save().map(|()| before));
                }
                return None;
            }
            Action::Fallback => return Some(("--fallback", self.exe.with_file_name("explorust-guard.exe"))),
            Action::Uninstall => return Some(("--uninstall", self.exe.with_file_name("explorust-guard.exe"))),
            Action::Material(..) | Action::Opacity(_) | Action::Stage => {}
        }
        self.redraw();
        None
    }

    fn scroll(&mut self, delta: f32) {
        self.model.scroll += delta;
        self.redraw();
    }

    /// The controls the keyboard reaches, in the order of the page.
    fn controls(&self) -> Vec<Hit> {
        self.hits.iter().copied().filter(|h| h.action != Action::Stage).collect()
    }

    fn tab(&mut self, back: bool) {
        let controls = self.controls();
        let Some(last) = controls.len().checked_sub(1) else { return };
        let next = match (controls.iter().position(|h| Some(h.action) == self.model.focused), back) {
            // The page shown comes first, then its settings.
            (None, false) => controls.iter().position(|h| h.action == Action::Page(self.model.page)).unwrap_or(0),
            (None | Some(0), true) => last,
            (Some(i), true) => i - 1,
            (Some(i), false) => (i + 1) % controls.len(),
        };
        self.focus(controls[next]);
    }

    /// Moves to the neighbour of the focused control in its own group: the pages, the materials
    /// or the choices of a row. False when the focus is on nothing of the kind.
    fn step(&mut self, back: bool) -> bool {
        let same = |a: Action, b: Action| match (a, b) {
            (Action::Page(_), Action::Page(_)) | (Action::Material(..), Action::Material(..)) => true,
            (Action::Pick(row, _), Action::Pick(other, _)) => row == other,
            _ => false,
        };
        let Some(focused) = self.model.focused else { return false };
        let group: Vec<Hit> = self.controls().into_iter().filter(|h| same(h.action, focused)).collect();
        let Some(i) = group.iter().position(|h| h.action == focused) else { return false };
        let next = if back { i.checked_sub(1) } else { Some(i + 1) };
        if let Some(hit) = next.and_then(|i| group.get(i)) {
            self.focus(*hit);
        }
        true
    }

    /// Gives `hit` the focus, scrolled into view.
    fn focus(&mut self, hit: Hit) {
        self.model.focused = Some(hit.action);
        if !matches!(hit.action, Action::Page(_)) {
            // Where the pane is going, not where it is: a held Tab does not wait for it.
            let r = hit.rect.shifted(0.0, self.drawn_scroll - self.model.scroll);
            let (top, bottom) = (hit.clip.y + 8.0, hit.clip.bottom() - 8.0);
            if r.y < top {
                self.model.scroll += r.y - top;
            } else if r.bottom() > bottom {
                self.model.scroll += r.bottom() - bottom;
            }
        }
        self.redraw();
    }

    fn key(&mut self, key: VIRTUAL_KEY) -> Option<(&'static str, PathBuf)> {
        if matches!(key, VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_RETURN | VK_SPACE) {
            self.model.keyboard = true;
        }
        match key {
            // SAFETY: a plain query.
            VK_TAB => self.tab(unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0),
            VK_RETURN | VK_SPACE => return self.model.focused.and_then(|a| self.activate(a)),
            VK_LEFT | VK_RIGHT => {
                let back = key == VK_LEFT;
                if let Some(Action::Opacity(part)) = self.model.focused {
                    let value = i16::from(self.model.doc.get(part).opacity) + if back { -5 } else { 5 };
                    self.opacity(part, value.clamp(0, 100) as u8);
                } else if !matches!(self.model.focused, Some(Action::Page(_))) {
                    self.step(back);
                }
            }
            VK_UP | VK_DOWN => {
                let back = key == VK_UP;
                let pages = matches!(self.model.focused, Some(Action::Page(_)));
                if !(pages && self.step(back)) {
                    self.scroll(if back { -LINE } else { LINE });
                }
            }
            VK_PRIOR => self.scroll(-self.height() / 2.0),
            VK_NEXT => self.scroll(self.height() / 2.0),
            _ => {}
        }
        None
    }
}

fn launch(action: Option<(&'static str, PathBuf)>) {
    if let Some((arg, path)) = action {
        if let Err(e) = Command::new(path).arg(arg).spawn() {
            report_error(&e.to_string());
        }
    }
}

pub(super) unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut paint);
                with(Window::redraw);
                let _ = EndPaint(hwnd, &paint);
            }
            WM_GETMINMAXINFO => {
                let k = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                let mm = &mut *(lp.0 as *mut MINMAXINFO);
                mm.ptMinTrackSize = POINT {
                    x: (MIN_W * k) as i32,
                    y: (MIN_H * k) as i32,
                };
            }
            WM_DPICHANGED => {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                with(Window::resized);
            }
            WM_SIZE => {
                with(Window::resized);
            }
            WM_MOUSEMOVE => {
                with(|ui| {
                    if !ui.tracking {
                        let mut t = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        ui.tracking = TrackMouseEvent(&mut t).is_ok();
                    }
                    let (x, y) = ui.point(lp);
                    if let Some(hit) = ui.dragging {
                        ui.drag(x, hit);
                        return;
                    }
                    let action = ui.hit(x, y).map(|hit| hit.action);
                    if ui.model.hovered != action {
                        ui.model.hovered = action;
                        ui.model.keyboard = false;
                        ui.redraw();
                    }
                });
            }
            WM_MOUSELEAVE => {
                with(|ui| {
                    ui.tracking = false;
                    ui.model.hovered = None;
                    ui.redraw();
                });
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) as i16) as f32;
                with(|ui| ui.scroll(-delta * (LINE / 120.0)));
            }
            WM_LBUTTONDOWN => {
                let capture = with(|ui| {
                    let (x, y) = ui.point(lp);
                    let hit = ui.hit(x, y);
                    let Some(hit) = hit else { return false };
                    ui.model.keyboard = false;
                    ui.pressed = Some(hit.action);
                    ui.model.focused = Some(hit.action);
                    if matches!(hit.action, Action::Opacity(_)) {
                        ui.dragging = Some(hit);
                        ui.drag(x, hit);
                    }
                    ui.redraw();
                    true
                })
                .unwrap_or(false);
                if capture {
                    SetCapture(hwnd);
                }
            }
            WM_LBUTTONUP => {
                let action = with(|ui| {
                    let pressed = ui.pressed.take();
                    if ui.dragging.take().is_some() {
                        ui.flush_opacity();
                        return None;
                    }
                    let (x, y) = ui.point(lp);
                    let hit = ui.hit(x, y).map(|h| h.action);
                    if pressed == hit {
                        hit.and_then(|a| ui.activate(a))
                    } else {
                        None
                    }
                })
                .flatten();
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
                launch(action);
            }
            WM_CAPTURECHANGED => {
                with(|ui| {
                    ui.pressed = None;
                    if ui.dragging.take().is_some() {
                        ui.flush_opacity();
                    }
                });
            }
            WM_KEYDOWN => {
                launch(with(|ui| ui.key(VIRTUAL_KEY(wp.0 as u16))).flatten());
            }
            WM_PICTURES => {
                with(Window::pictures);
            }
            WM_SETTINGCHANGE | WM_ACTIVATEAPP => {
                if msg == WM_SETTINGCHANGE {
                    with(Window::restyle);
                    if wp.0 == SPI_SETDESKWALLPAPER.0 as usize {
                        with(|ui| ui.read_pictures(false));
                    }
                }
                with(Window::reload_values);
            }
            WM_THEMECHANGED | WM_SYSCOLORCHANGE | WM_DWMCOMPOSITIONCHANGED | WM_DWMCOLORIZATIONCOLORCHANGED | WM_POWERBROADCAST => {
                with(Window::restyle);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_TIMER if wp.0 == TIMER_SAVE => {
                with(Window::flush_opacity);
            }
            WM_DESTROY => {
                with(Window::flush_opacity);
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}
