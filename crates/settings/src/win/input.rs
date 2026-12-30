use super::*;
use settings::options::{self, Kind};
use settings::view::KNOB;

/// What an arrow key or a notch of the wheel scrolls.
const LINE: f32 = 55.0;
const WM_MOUSELEAVE: u32 = 0x02A3;

/// What a control does to the window itself or outside of it. Done once the window is not
/// borrowed any more: Windows calls its procedure back from some of these.
pub(super) enum After {
    /// Starts the guard with this argument.
    Guard(PathBuf, &'static str),
    Chrome(Chrome),
}

impl Window {
    fn point(&self, lp: LPARAM) -> (f32, f32) {
        (
            (lp.0 as i16) as f32 / self.scale,
            ((lp.0 >> 16) as i16) as f32 / self.scale,
        )
    }

    pub(super) fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits.iter().rev().copied().find(|h| h.contains(x, y))
    }

    fn drag(&mut self, x: f32, hit: Hit) {
        let Action::Opacity(part) = hit.action else {
            return;
        };
        let (left, room) = (hit.rect.x + KNOB, hit.rect.w - 2.0 * KNOB);
        self.opacity(part, ((x - left) * 100.0 / room).round().clamp(0.0, 100.0) as u8);
    }

    /// Asks to be told when the pointer leaves the page, or the frame around it.
    pub(super) fn track(&mut self, frame: bool) {
        if !self.tracking {
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: if frame { TME_LEAVE | TME_NONCLIENT } else { TME_LEAVE },
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: a request about our own window.
            self.tracking = unsafe { TrackMouseEvent(&mut t) }.is_ok();
        }
    }

    pub(super) fn hover(&mut self, action: Option<Action>) {
        if self.model.hovered != action {
            self.model.hovered = action;
            self.model.keyboard = false;
            self.redraw();
        }
    }

    /// The pointer left what it was tracked over.
    pub(super) fn left(&mut self) {
        self.tracking = false;
        if matches!(self.model.pressed, Some(Action::Chrome(_))) {
            self.model.pressed = None;
        }
        self.model.hovered = None;
        self.redraw();
    }

    /// Does what a click or Enter on `action` asks for, and returns what is left to do after.
    pub(super) fn activate(&mut self, action: Action) -> Option<After> {
        if !matches!(action, Action::Chrome(_)) {
            self.model.focused = Some(action);
        }
        match action {
            Action::Page(_) => self.go(action.page()?),
            Action::Switch(id) => {
                let item = options::item(id)?;
                let raw = self.model.values.get(id as usize).copied().flatten();
                self.set_option(id, options::flipped(raw, item.default));
                return None;
            }
            Action::Pick(id, i) => {
                if let Kind::Choices(list) = options::item(id)?.kind {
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
            Action::Fallback => return Some(After::Guard(self.guard(), "--fallback")),
            Action::Uninstall => return Some(After::Guard(self.guard(), "--uninstall")),
            Action::Update => {
                if let Update::Available { version, .. } | Update::Cancelled(version) = &self.model.update {
                    let version = version.clone();
                    update::install(self.hwnd, self.guard(), version.clone());
                    self.model.update = Update::Working { version, step: settings::update::Step::Downloading, done: 0.0 };
                }
            }
            Action::Check => {
                update::check(self.hwnd, self.guard());
                self.model.update = Update::Checking;
            }
            Action::Welcome => {
                self.show_step(Some(Step::Look));
                return None;
            }
            Action::Look(material) => {
                self.commit(|doc| {
                    view::surfaces().for_each(|part| {
                        let style = doc.get(part);
                        doc.set(part, Style { material, ..style });
                    })
                });
                return None;
            }
            Action::Next | Action::Skip => {
                let step = match self.model.page {
                    Page::Welcome(step) if action == Action::Next => step.next(),
                    _ => None,
                };
                return self.show_step(step).then_some(After::Chrome(Chrome::Close));
            }
            Action::Rehearse => self.rehearse(),
            Action::Chrome(button) => return Some(After::Chrome(button)),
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
        self.hits.iter().copied().filter(|h| !matches!(h.action, Action::Stage | Action::Chrome(_))).collect()
    }

    fn tab(&mut self, back: bool) {
        let controls = self.controls();
        let Some(last) = controls.len().checked_sub(1) else { return };
        let next = match (controls.iter().position(|h| Some(h.action) == self.model.focused), back) {
            // The page shown comes first, then its settings.
            (None, false) => controls.iter().position(|h| Some(h.action) == view::go_to(self.model.page)).unwrap_or(0),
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
            (Action::Page(_), Action::Page(_)) | (Action::Material(..), Action::Material(..)) | (Action::Look(_), Action::Look(_)) => true,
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

    /// The keys of the welcome: Enter goes on, Escape ends it, the arrows change the step.
    fn welcome_key(&mut self, key: VIRTUAL_KEY, step: Step) -> Option<After> {
        match key {
            VK_ESCAPE => return self.activate(Action::Skip),
            VK_RETURN if !self.model.keyboard || self.model.focused.is_none() => return self.activate(Action::Next),
            VK_LEFT | VK_RIGHT => {
                self.model.keyboard = true;
                let back = key == VK_LEFT;
                let to = if back { step.back() } else { step.next() };
                if !self.step(back) && to.is_some() {
                    self.show_step(to);
                }
            }
            VK_TAB | VK_RETURN | VK_SPACE => return self.page_key(key),
            _ => {}
        }
        None
    }

    fn key(&mut self, key: VIRTUAL_KEY) -> Option<After> {
        match self.model.page {
            Page::Welcome(step) => self.welcome_key(key, step),
            _ => self.page_key(key),
        }
    }

    fn page_key(&mut self, key: VIRTUAL_KEY) -> Option<After> {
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

pub(super) fn run(hwnd: HWND, after: Option<After>) {
    match after {
        None => {}
        Some(After::Guard(path, arg)) => {
            if let Err(e) = Command::new(path).arg(arg).spawn() {
                report_error(&e.to_string());
            }
        }
        Some(After::Chrome(button)) => {
            // SAFETY: our own window; the queue takes the close.
            unsafe {
                match button {
                    Chrome::Minimize => _ = ShowWindow(hwnd, SW_MINIMIZE),
                    Chrome::Maximize => _ = ShowWindow(hwnd, if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }),
                    Chrome::Close => _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)),
                }
            }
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
        if let Some(done) = frame::message(hwnd, msg, wp, lp) {
            return done;
        }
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
                    ui.track(false);
                    let (x, y) = ui.point(lp);
                    if let Some(hit) = ui.dragging {
                        ui.drag(x, hit);
                        return;
                    }
                    ui.hover(ui.hit(x, y).map(|hit| hit.action));
                });
            }
            WM_MOUSELEAVE => {
                with(Window::left);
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
                    ui.model.pressed = Some(hit.action);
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
                    let pressed = ui.model.pressed.take();
                    if ui.dragging.take().is_some() {
                        ui.flush_opacity();
                        return None;
                    }
                    let (x, y) = ui.point(lp);
                    let hit = ui.hit(x, y).map(|h| h.action);
                    let after = if pressed == hit { hit.and_then(|a| ui.activate(a)) } else { None };
                    // The button comes back up, also when it did nothing.
                    ui.redraw();
                    after
                })
                .flatten();
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
                run(hwnd, action);
            }
            WM_CAPTURECHANGED => {
                with(|ui| {
                    ui.model.pressed = None;
                    if ui.dragging.take().is_some() {
                        ui.flush_opacity();
                    }
                });
            }
            WM_KEYDOWN => {
                let key = VIRTUAL_KEY(wp.0 as u16);
                // Held down, a button is pressed once.
                if lp.0 & (1 << 30) != 0 && matches!(key, VK_RETURN | VK_SPACE) {
                    return LRESULT(0);
                }
                run(hwnd, with(|ui| if ui.hold(key, true) { None } else { ui.key(key) }).flatten());
            }
            WM_SYSKEYDOWN if wp.0 as u16 == VK_F4.0 => run(hwnd, Some(After::Chrome(Chrome::Close))),
            WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
                let down = msg == WM_SYSKEYDOWN;
                if with(|ui| ui.hold(VIRTUAL_KEY(wp.0 as u16), down)) != Some(true) {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
            }
            WM_ACTIVATE => {
                with(|ui| ui.activated(wp.0 & 0xffff != WA_INACTIVE as usize));
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_START => {
                let page = [Start::Welcome, Start::Explorust].into_iter().find(|&s| s as usize == wp.0).and_then(Start::page);
                if let Some(page) = page {
                    with(|ui| ui.asked(page));
                }
            }
            WM_UPDATE => {
                with(|ui| {
                    if let Some(news) = update::take() {
                        ui.model.update = news;
                        ui.redraw();
                    }
                });
            }
            bus::yielded::MSG_CHANGED => {
                with(Window::reload_values);
            }
            WM_PRACTICE => {
                with(Window::rehearsed);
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
            WM_CLOSE => {
                with(|ui| {
                    if matches!(ui.model.page, Page::Welcome(_)) {
                        ui.welcome_seen();
                    }
                });
                return DefWindowProcW(hwnd, msg, wp, lp);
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
