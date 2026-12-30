//! The right side of the bar and the hosts behind `Shell_TrayWnd`: tray icons (promoted beside
//! the clock, the rest in the chevron flyout), their tooltips and input, AppBars, the quick
//! settings glyphs with their live state, the clock and show desktop. The bar owns one `Side` and
//! hands it its mouse events, WM_COPYDATA and status messages.

use super::{context, log, menu, tips};
use super::popup::{self, Flyout, Popup};
use super::proto::{FlyoutCells, Proto};
use super::status::Status;
use super::trayhost::{self, TrayHost};
use crate::appbar::Rect;
use crate::input_lang::Badge;
use crate::flyout_cells::Cells;
use crate::lent::Shared;
use crate::right::{Hit, Layout, Quick, Tip};
use crate::theme::Theme;
use crate::tray::Event;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_LWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect, KillTimer, SetTimer};

pub const TIMER_TIP: usize = 3;
const TIP_DELAY_MS: u32 = 500;

/// What the bar must do after the side handled something.
#[derive(Default)]
pub struct Asks {
    /// Redraw the open overflow flyout from the current icons.
    pub flyout: bool,
    pub redraw: bool,
    pub work_area: bool,
    pub post: Option<bus::Command>,
    pub topmost: Option<bool>,
    pub menu: Option<(context::Kind, i32, i32)>,
    pub focus_flyout: Option<(HWND, usize)>,
    /// Open Windows' input flyout above the input indicator.
    pub input_flyout: bool,
}

impl crate::lent::Merge for Asks {
    fn merge(&mut self, later: Self) {
        self.flyout |= later.flyout;
        self.redraw |= later.redraw;
        self.work_area |= later.work_area;
        self.post = later.post.or(self.post.take());
        self.topmost = later.topmost.or(self.topmost);
        self.menu = later.menu.or(self.menu);
        self.focus_flyout = later.focus_flyout.or(self.focus_flyout);
        self.input_flyout |= later.input_flyout;
    }
}

/// Where the bar was at the end of its last call: what tray and AppBar calls need from it, as
/// they are answered without the bar (`crate::lent`).
#[derive(Clone, Copy)]
pub struct Place {
    pub hwnd: HWND,
    pub monitor: RECT,
    pub scale: f32,
    /// The taskbar's own work-area reservation.
    pub reserved: Rect,
    /// Another bar runs in this one's place, on `reserved` when that is not empty.
    pub aside: bool,
}

impl Place {
    pub fn bar_rect(&self) -> RECT {
        let mut r = RECT::default();
        // SAFETY: reads our own window's rect.
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        r
    }

    /// Where apps are told the taskbar is.
    pub fn taskbar(&self) -> Rect {
        if self.aside && !self.reserved.is_empty() { self.reserved } else { super::appbars::to_rect(self.bar_rect()) }
    }
}

pub struct Side {
    /// Tray icons, AppBars and GetRect geometry, in their own cell: held one statement at a time,
    /// never across a popup's creation or draw (`proto`).
    pub proto: Shared<Proto>,
    /// The last status the bar read (`sources`): the glyphs and their tip.
    pub status: Status,
    /// The input indicator, when Windows would show one (`input_lang`).
    pub lang: Option<Badge>,
    pub layout: Layout,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    pub flyout: Option<Flyout>,
    flyout_closed: Option<Instant>,
    /// The open flyout's generation, which a deferred close names (`deferred::closes`).
    flyout_gen: u32,
    generations: crate::deferred::Generations,
    tip: Option<Popup>,
    tip_hover: Option<Tip>,
    /// The item last clicked: its tip stays off until the pointer moves on (`right::gate_tip`).
    tip_muted: Option<Tip>,
    /// The tray icon told NIN_POPUPOPEN, to tell it NIN_POPUPCLOSE.
    popup_open: Option<usize>,
    logo: Option<context::Logo>,
}

/// Where the bar is, for the side's coordinates.
pub struct Ctx<'a> {
    pub hwnd: HWND,
    pub monitor: RECT,
    pub scale: f32,
    pub theme: &'a Theme,
}

impl Ctx<'_> {
    pub fn bar_rect(&self) -> RECT {
        let mut r = RECT::default();
        // SAFETY: reads our own window's rect.
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        r
    }

    /// The bar's top once shown, where popups anchor even during the auto-hide slide.
    pub fn popup_top(&self) -> i32 {
        let r = self.bar_rect();
        crate::anchor::shown_top(self.monitor.bottom, r.top, r.bottom)
    }

    /// Screen x of a DIP x on the bar.
    fn screen_x(&self, x: f32) -> i32 {
        self.bar_rect().left + (x * self.scale).round() as i32
    }
}

impl Side {
    pub fn new(hwnd: HWND, status: Status) -> Side {
        log::line(&format!("status: {status:?}"));
        let mut tray = TrayHost::new();
        let logo = context::Logo::new(hwnd);
        if let Some(logo) = &logo {
            let _ = tray.add(&logo.registration(hwnd));
            log::line("explorust tray icon registered in the overflow");
        } else {
            log::line("explorust tray icon could not be loaded");
        }
        Side {
            proto: Shared::new(Proto::new(tray)),
            status,
            lang: None,
            layout: Layout::new(1280.0, 1261.0, 60.0, 0, false, 2),
            hover: None,
            pressed: None,
            flyout: None,
            flyout_closed: None,
            flyout_gen: 0,
            generations: Default::default(),
            tip: None,
            tip_hover: None,
            tip_muted: None,
            popup_open: None,
            logo,
        }
    }

    /// Takes a status the bar read with the side free (`lent::refresh`); true when it changed.
    pub fn set_status(&mut self, s: Status) -> bool {
        let changed = s != self.status;
        if changed {
            log::line(&format!("status: {s:?}"));
            self.status = s;
        }
        changed
    }

    pub fn set_volume(&mut self, volume: Option<(f32, bool)>) -> bool {
        self.set_status(Status { volume, ..self.status })
    }

    pub fn set_net(&mut self, net: super::status::Net) -> bool {
        self.set_status(Status { net, ..self.status })
    }

    pub fn set_battery(&mut self, battery: Option<(u8, bool)>) -> bool {
        self.set_status(Status { battery, ..self.status })
    }

    pub fn refresh_status_tip(&mut self, cx: &Ctx) {
        if self.tip.is_some() && self.tip_hover == Some(Tip::Status) {
            self.tip = None;
            self.show_right_tip(&tips::status(self.status, menu::french()), Hit::QuickSettings, cx);
        }
    }

    /// Takes the input indicator's new state; true when it changed. An open tip follows it.
    pub fn set_lang(&mut self, b: Option<Badge>, cx: &Ctx) -> bool {
        if b == self.lang {
            return false;
        }
        log::line(&format!("input indicator: {:?}", b.as_ref().map(|b| (&b.top, &b.bottom))));
        self.lang = b;
        if self.tip_hover == Some(Tip::Lang) && self.tip.is_some() {
            self.tip = None;
            if let Some(tip) = self.lang.as_ref().map(|b| b.tip.clone()) {
                self.show_right_tip(&tip, Hit::Lang, cx);
            }
        }
        true
    }

    pub fn glyphs(&self) -> Vec<char> {
        self.status.glyphs()
    }

    /// Recomputes the layout for the clock's width and the promoted icons.
    /// `lang_w` is the input indicator's width, 0 without one.
    pub fn relayout(&mut self, width: f32, clock_right: f32, clock_w: f32, lang_w: f32) {
        let glyphs = self.glyphs().len();
        let l = {
            let mut p = self.proto.get();
            p.metrics = (width, clock_right, clock_w);
            p.glyphs = glyphs;
            p.lang = lang_w;
            p.layout()
        };
        if l != self.layout {
            log::line(&format!(
                "right side: chevron {:?} icons {:?} lang {:?} quick {:?} glyphs {:?} clock {:?}",
                l.chevron, l.icons, l.lang, l.quick, l.glyphs, l.clock
            ));
            self.layout = l;
        }
    }

    /// Icon handles of the promoted icons, left to right.
    pub fn visible_hicons(&self) -> Vec<isize> {
        let p = self.proto.get();
        p.tray.visible().iter().map(|&i| p.tray.tray.icons[i].hicon).collect()
    }

    pub fn all_hicons(&self) -> Vec<isize> {
        self.proto.get().tray.tray.icons.iter().map(|i| i.hicon).collect()
    }

    /// The work area the taskbar and the AppBars leave.
    pub fn work_area(&self, monitor: RECT, reserved: Rect) -> Rect {
        self.proto.get().work_area(monitor, reserved)
    }

    /// Drops dead icons and bars. An open overflow flyout follows the compacted icon list, so
    /// its cells never name a removed icon's index.
    pub fn prune(&mut self, cx: &Ctx) -> Asks {
        let mut a = Asks::default();
        a.redraw = self.proto.get().tray.prune();
        if a.redraw {
            self.refresh_flyout(cx);
        }
        a.work_area = self.proto.get().appbars.prune();
        a
    }

    /// Drops every tray icon: the apps are about to be asked for them.
    pub fn forget_icons(&mut self, cx: &Ctx) -> Asks {
        self.proto.get().tray.clear();
        self.refresh_flyout(cx);
        Asks { redraw: true, ..Asks::default() }
    }

    pub fn icon_at(&self, hit: Option<Hit>) -> Option<usize> {
        match hit {
            Some(Hit::Icon(i)) => self.proto.get().tray.visible().get(i).copied(),
            _ => None,
        }
    }

    fn is_logo(&self, index: usize) -> bool {
        self.logo.as_ref().is_some_and(|logo| logo.matches(self.proto.get().tray.tray.icons[index].hicon))
    }

    fn cursor() -> (i32, i32) {
        let mut p = windows::Win32::Foundation::POINT::default();
        // SAFETY: reads the cursor position.
        let _ = unsafe { GetCursorPos(&mut p) };
        (p.x, p.y)
    }

    /// Pointer over the bar at DIP (x, y); None when it left the right side.
    pub fn on_move(&mut self, hit: Option<Hit>, tip: Option<Tip>, hwnd: HWND) -> bool {
        let tip = crate::right::gate_tip(&mut self.tip_muted, tip);
        if let Some(i) = self.icon_at(hit) {
            let (x, y) = Self::cursor();
            trayhost::forward(&self.proto.get().tray.tray.icons[i], Event::Move, x, y);
        }
        if tip != self.tip_hover {
            self.leave_tip();
            self.tip_hover = tip;
            // SAFETY: a timer on our own window.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_TIP);
                if tip.is_some() {
                    SetTimer(Some(hwnd), TIMER_TIP, TIP_DELAY_MS, None);
                }
            }
        }
        let changed = self.hover != hit;
        self.hover = hit;
        changed
    }

    /// A click on `hit` hides its tip until the pointer moves on (`right::gate_tip`).
    pub fn mute_tip(&mut self, hit: Option<Hit>) {
        self.mute(crate::right::tip(hit, None, false));
    }

    /// The same for any item, such as Start, whose tip would come up over the menu it opened.
    pub fn mute(&mut self, tip: Option<Tip>) {
        self.leave_tip();
        self.tip_muted = tip;
    }

    pub fn leave_tip(&mut self) {
        self.tip_hover = None;
        self.tip = None;
        if let Some(i) = self.popup_open.take() {
            if let Some(icon) = self.proto.get().tray.tray.icons.get(i).cloned() {
                let (x, y) = Self::cursor();
                trayhost::forward(&icon, Event::Hover(false), x, y);
            }
        }
    }

    /// The hover delay ran out: show the tip, or tell a version 4 icon to show its own.
    pub fn on_tip_timer(&mut self, cx: &Ctx, task_tip: Option<(String, f32)>) {
        // SAFETY: our own timer.
        let _ = unsafe { KillTimer(Some(cx.hwnd), TIMER_TIP) };
        let Some(target) = self.tip_hover else { return };
        match target {
            // A secondary bar gives its clock's tip and place the same way.
            Tip::Clock if task_tip.is_some() => {
                if let Some((label, anchor)) = task_tip {
                    self.show_tip(&label, anchor, cx);
                }
            }
            Tip::Start | Tip::Pin(_) => {
                if let Some((label, anchor)) = task_tip {
                    self.show_tip(&label, anchor, cx);
                }
            }
            Tip::Clock => self.show_right_tip(&tips::clock(menu::french()), Hit::Clock, cx),
            Tip::Lang => {
                if let Some(tip) = self.lang.as_ref().map(|b| b.tip.clone()) {
                    self.show_right_tip(&tip, Hit::Lang, cx);
                }
            }
            Tip::Status => self.show_right_tip(&tips::status(self.status, menu::french()), Hit::QuickSettings, cx),
            Tip::Tray(slot) => {
                let hit = Hit::Icon(slot);
                let Some(i) = self.icon_at(Some(hit)) else { return };
                let icon = self.proto.get().tray.tray.icons[i].clone();
                if icon.version >= 4 && !icon.show_tip {
                    let (x, y) = Self::cursor();
                    trayhost::forward(&icon, Event::Hover(true), x, y);
                    self.popup_open = Some(i);
                } else {
                    self.show_right_tip(&icon.tip, hit, cx);
                }
            }
        }
    }

    fn show_right_tip(&mut self, label: &str, hit: Hit, cx: &Ctx) {
        if let Some((left, right)) = self.layout.span(hit) {
            self.show_tip(label, (left + right) / 2.0, cx);
        }
    }

    fn show_tip(&mut self, label: &str, anchor: f32, cx: &Ctx) {
        if label.is_empty() {
            return;
        }
        self.tip = popup::tooltip(label, cx.screen_x(anchor), cx.popup_top(), cx.scale, cx.theme, cx.monitor);
        log::line(&format!("tooltip [{label}]: {}", self.tip.is_some()));
    }

    /// The pointer left the right side; `still_over` when it is still over the bar, as when the
    /// dismiss overlay of the flyout a click opened comes up under the pointer: the clicked item's
    /// tip stays muted then, else Windows' next mouse move would bring it back over the flyout.
    pub fn on_leave(&mut self, still_over: bool) -> bool {
        self.leave_tip();
        if !still_over {
            self.tip_muted = None;
        }
        let changed = self.hover.is_some();
        self.hover = None;
        changed
    }

    /// A button went down on the right side.
    pub fn on_down(&mut self, hit: Option<Hit>, event: Event) -> bool {
        self.leave_tip();
        self.pressed = hit;
        if let Some(i) = self.icon_at(hit) {
            let (x, y) = Self::cursor();
            trayhost::forward(&self.proto.get().tray.tray.icons[i], event, x, y);
        }
        hit.is_some()
    }

    pub fn hold_icon(&mut self, hit: Option<Hit>) {
        self.leave_tip();
        self.pressed = hit;
    }

    /// A button came up on the right side: the click's action.
    pub fn on_up(&mut self, hit: Option<Hit>, right_button: bool, cx: &Ctx) -> Asks {
        let mut a = Asks { redraw: true, ..Default::default() };
        let pressed = self.pressed.take();
        if hit.is_none() || hit != pressed {
            return a;
        }
        self.tip_muted = crate::right::tip(hit, None, false);
        if let Some(i) = self.icon_at(hit) {
            let (x, y) = Self::cursor();
            if self.is_logo(i) {
                a.menu = Some((context::Kind::Explorust, x, cx.popup_top()));
            } else {
                trayhost::forward(&self.proto.get().tray.tray.icons[i], if right_button { Event::RightUp } else { Event::LeftUp }, x, y);
            }
            return a;
        }
        if right_button {
            let kind = match hit {
                Some(Hit::Clock) => context::Kind::Clock,
                Some(Hit::QuickSettings) => {
                    let x = (Self::cursor().0 - cx.bar_rect().left) as f32 / cx.scale;
                    match self.layout.quick_at(x) {
                        Quick::Network => context::Kind::Network,
                        Quick::Volume => context::Kind::Volume,
                        Quick::Battery => context::Kind::Battery,
                    }
                }
                Some(Hit::ShowDesktop) => context::Kind::ShowDesktop,
                _ => context::Kind::Taskbar,
            };
            a.menu = Some((kind, Self::cursor().0, cx.popup_top()));
            return a;
        }
        match hit {
            Some(Hit::Chevron) => a.focus_flyout = self.toggle_flyout(cx),
            Some(Hit::QuickSettings) => quick_settings(),
            Some(Hit::Lang) => a.input_flyout = true,
            Some(Hit::Clock) => a.post = Some(bus::Command::NotificationCenter),
            Some(Hit::ShowDesktop) => a.post = Some(bus::Command::ShowDesktop),
            _ => {}
        }
        a
    }

    fn toggle_flyout(&mut self, cx: &Ctx) -> Option<(HWND, usize)> {
        if self.flyout.take().is_some() {
            self.publish_flyout();
            log::line("flyout closed by the chevron");
            return None;
        }
        // A click on the chevron first deactivates the open flyout, which closes it.
        if self.flyout_closed.is_some_and(|t| t.elapsed().as_millis() < 300) {
            return None;
        }
        self.open_flyout(cx, true, 0)
    }

    /// Opens the flyout, with `room` empty cells for an icon dragged in from the bar.
    pub fn open_flyout(&mut self, cx: &Ctx, activate: bool, room: usize) -> Option<(HWND, usize)> {
        if self.flyout.is_some() {
            return None;
        }
        let (icons, cells, hicons) = {
            let p = self.proto.get();
            let icons = p.tray.overflow();
            let hicons: Vec<isize> = icons.iter().map(|&i| p.tray.tray.icons[i].hicon).collect();
            (icons.len(), Cells::of(&p.tray.tray.icons, &icons), hicons)
        };
        let x = self.layout.chevron.map_or(self.layout.left() - crate::right::TRAY_SLOT / 2.0, |(a, b)| (a + b) / 2.0);
        let anchor = cx.screen_x(x);
        // Window creation can dispatch sent messages: the protocol cell is free here.
        self.flyout = Flyout::open(cells, room, anchor, cx.popup_top(), cx.scale, cx.theme);
        self.publish_flyout();
        let Some(f) = self.flyout.as_mut() else {
            log::line("flyout: not created");
            return None;
        };
        self.flyout_gen = self.generations.next();
        let px = f.icon_px();
        for h in &hicons {
            if !f.has_bitmap(*h) {
                f.set_bitmap(*h, trayhost::icon_image(*h, px));
            }
        }
        f.draw(cx.theme, &hicons);
        if activate {
            Some((f.popup.hwnd, icons))
        } else {
            super::popup::show_flyout(f.popup.hwnd, icons, false);
            None
        }
    }

    /// Draws an open flyout as a drag would leave it: icon `item` dropped at cell `slot`, the
    /// others making room for it (`tray_drop::preview`, the order the drop commits), or as it is
    /// with `None`. An icon from the bar takes a cell only when the flyout has room for it.
    pub fn preview_flyout(&mut self, drag: Option<(usize, crate::tray_drop::Drop)>, theme: &Theme) {
        use crate::tray_drop::{Area, flyout_preview};
        let Some(f) = self.flyout.as_mut() else { return };
        let (cells, painted, hicons) = {
            let p = self.proto.get();
            let all = &p.tray.tray.icons;
            // The icons still registered, in their painted order: a removed one's cell closes up here.
            let live = f.icons.live(all);
            let cells = match drag {
                // A bar icon needs a free cell to show in the flyout.
                Some((item, to)) if to.area == Area::Overflow && !live.contains(&item) && f.room == 0 => live,
                Some((item, to)) => flyout_preview(&live, item, to),
                None => live,
            };
            let hicons: Vec<isize> = cells.iter().map(|&i| all[i].hicon).collect();
            (cells.len(), Cells::of(all, &cells), hicons)
        };
        let hover = drag.filter(|(_, to)| to.area == Area::Overflow).map(|(_, to)| to.slot).filter(|&slot| slot < cells);
        if f.preview == (drag.is_some(), painted.clone()) && f.hover == hover {
            return;
        }
        f.preview = (drag.is_some(), painted);
        f.hover = hover;
        let px = f.icon_px();
        for h in &hicons {
            if !f.has_bitmap(*h) {
                f.set_bitmap(*h, trayhost::icon_image(*h, px));
            }
        }
        f.draw(theme, &hicons);
    }

    /// The right side laid out with `icons` promoted icons and the chevron or not: the bar a drop
    /// would leave, for the drag preview.
    pub fn layout_for(&self, icons: usize, chevron: bool) -> Layout {
        let ((width, clock_right, clock_w), lang) = {
            let p = self.proto.get();
            (p.metrics, p.lang)
        };
        Layout::with_lang(width, clock_right, clock_w, icons, chevron, self.glyphs().len(), lang)
    }

    /// Redraws an open flyout after the icons changed.
    pub fn refresh_flyout(&mut self, cx: &Ctx) {
        let Some(f) = self.flyout.as_mut() else { return };
        let (cells, hicons) = {
            let p = self.proto.get();
            let icons = p.tray.overflow();
            let hicons: Vec<isize> = icons.iter().map(|&i| p.tray.tray.icons[i].hicon).collect();
            (Cells::of(&p.tray.tray.icons, &icons), hicons)
        };
        if cells.len() != f.icons.len() {
            self.flyout = None;
            self.publish_flyout();
            return;
        }
        f.icons = cells;
        self.publish_flyout();
        let Some(f) = self.flyout.as_mut() else { return };
        let px = f.icon_px();
        for h in &hicons {
            if !f.has_bitmap(*h) {
                f.set_bitmap(*h, trayhost::icon_image(*h, px));
            }
        }
        f.draw(cx.theme, &hicons);
    }

    /// Tells the protocol cell which cells the open flyout paints, what GetRect answers from.
    pub fn publish_flyout(&self) {
        let cells = self.flyout.as_ref().map(|f| FlyoutCells { hwnd: f.popup.hwnd, scale: f.popup.scale, icons: f.icons.clone() });
        self.proto.get().flyout = cells;
    }

    pub fn is_flyout(&self, h: HWND) -> bool {
        self.flyout.as_ref().is_some_and(|f| f.popup.hwnd == h)
    }

    /// The generation of the open flyout when `h` is its window.
    pub fn flyout_generation(&self, h: HWND) -> Option<u32> {
        self.is_flyout(h).then_some(self.flyout_gen)
    }

    /// A deferred close of flyout generation `asked`: a flyout opened since stays.
    pub fn close_flyout_of(&mut self, asked: u32) {
        if crate::deferred::closes(self.flyout.is_some().then_some(self.flyout_gen), asked) {
            self.close_flyout();
        } else if self.flyout.is_some() {
            log::line(&format!("flyout close for generation {asked} skipped: generation {} is open", self.flyout_gen));
        }
    }

    pub fn close_flyout(&mut self) {
        if self.flyout.take().is_some() {
            self.publish_flyout();
            self.flyout_closed = Some(Instant::now());
            log::line("flyout closed");
        }
    }

    /// Mouse input in the flyout (client px); returns the anchor of the explorust menu.
    pub fn flyout_mouse(&mut self, msg: u32, x: i32, y: i32, theme: &Theme) -> Option<(i32, i32)> {
        use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP};
        let f = self.flyout.as_mut()?;
        let cell = f.hit(x, y);
        // Read in one statement, so no draw below holds the protocol cell.
        let (painted, hit) = {
            let p = self.proto.get();
            let all = &p.tray.tray.icons;
            // A removed icon's cell stays painted empty until the deferred redraw.
            let painted: Vec<isize> = f.icons.resolved(all).iter().map(|i| i.map_or(0, |i| all[i].hicon)).collect();
            (painted, cell.and_then(|c| f.icons.get(all, c)).map(|i| (i, all[i].clone())))
        };
        let Some((i, icon)) = hit else {
            if f.hover.take().is_some() {
                f.draw(theme, &painted);
            }
            return None;
        };
        let (sx, sy) = f.cell_center(cell.unwrap_or(0));
        let ev = match msg {
            WM_MOUSEMOVE => {
                if f.hover != cell {
                    f.hover = cell;
                    f.draw(theme, &painted);
                }
                Event::Move
            }
            WM_LBUTTONDOWN => Event::LeftDown,
            WM_LBUTTONDBLCLK => Event::LeftDouble,
            WM_LBUTTONUP => Event::LeftUp,
            WM_RBUTTONDOWN => Event::RightDown,
            WM_RBUTTONUP => Event::RightUp,
            _ => return None,
        };
        if self.is_logo(i) && matches!(ev, Event::LeftUp | Event::RightUp) {
            self.close_flyout();
            return Some((sx, sy));
        }
        trayhost::forward(&icon, ev, sx, sy);
        if matches!(ev, Event::LeftUp | Event::RightUp) {
            log::line(&format!("flyout click {ev:?} on {:#x}/{}", icon.hwnd, icon.uid));
        }
        None
    }

    /// The foreground changed: tell the AppBars whether a window now covers their monitor.
    pub fn on_foreground(&mut self, fg: HWND, moved: bool, cx: &Ctx) -> Asks {
        let mut a = Asks::default();
        let mut p = self.proto.get();
        if p.appbars.front_changed(&cx.monitor, fg, moved) {
            a.topmost = Some(!p.appbars.fullscreen);
        }
        a
    }
}


/// Opens Windows' quick settings, or closes them, like a click on the network, volume or battery icons:
/// the notify part when it replies that it handled the command, else Win+A, which Windows' own
/// host answers without explorer (`.agents/research/twinui.md`). Win+A comes from
/// explorust-keys.exe when it takes the request (its UI access reaches past an elevated
/// foreground window, where this process's SendInput is dropped), else from here. On a thread of
/// its own: the reply is a cross-thread send the bar must not wait on.
pub fn quick_settings() {
    let _ = std::thread::Builder::new().name("quick-settings".into()).spawn(|| {
        let sent = bus::send(bus::Command::QuickSettings, 0, 500);
        let answer = crate::quick::answer(sent);
        match crate::quick::route(answer, || bus::post(bus::Command::WinA, 0)) {
            crate::quick::Route::Notify => {
                log::line("quick settings: notify handled it");
                return;
            }
            crate::quick::Route::KeysHost => {
                log::line(&format!("quick settings: notify {answer:?}, Win+A requested from the keys host"));
                return;
            }
            crate::quick::Route::Local => {}
        }
        let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
        };
        let a = VIRTUAL_KEY(0x41);
        let inputs = [key(VK_LWIN, false), key(a, false), key(a, true), key(VK_LWIN, true)];
        // SAFETY: four keyboard events.
        let n = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        log::line(&format!("quick settings: notify {answer:?}, no keys host, Win+A sent ({n} events)"));
    });
}
