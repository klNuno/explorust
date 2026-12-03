//! The right side of the bar and the hosts behind `Shell_TrayWnd`: tray icons (promoted beside
//! the clock, the rest in the chevron flyout), their tooltips and input, AppBars, the quick
//! settings glyphs with their live state, the clock and show desktop. The bar owns one `Side` and
//! hands it its mouse events, WM_COPYDATA and status messages.

use super::appbars::{AppBarHost, to_rect};
use super::{context, fullscreen, log, menu, tips};
use super::popup::{self, Flyout, Popup};
use super::status::Status;
use super::trayhost::{self, TrayHost};
use crate::appbar::Rect;
use crate::flyout_cells::Cells;
use crate::right::{Hit, Layout, Quick, Tip};
use crate::theme::Theme;
use crate::tray_rect;
use crate::tray::Event;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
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
}

impl Place {
    pub fn bar_rect(&self) -> RECT {
        let mut r = RECT::default();
        // SAFETY: reads our own window's rect.
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        r
    }
}

pub struct Side {
    pub tray: TrayHost,
    pub appbars: AppBarHost,
    /// The last status the bar read (`sources`): the glyphs and their tip.
    pub status: Status,
    pub layout: Layout,
    /// Bar width, clock right edge and clock width of the last layout, in DIPs.
    metrics: (f32, f32, f32),
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    pub flyout: Option<Flyout>,
    flyout_closed: Option<Instant>,
    /// The open flyout's generation, which a deferred close names (`deferred::closes`).
    flyout_gen: u32,
    generations: crate::deferred::Generations,
    tip: Option<Popup>,
    tip_hover: Option<Tip>,
    /// The tray icon told NIN_POPUPOPEN, to tell it NIN_POPUPCLOSE.
    popup_open: Option<usize>,
    logo: Option<context::Logo>,
    /// Throttles the Shell_NotifyIconGetRect lines apps cause by polling.
    rect_log: tray_rect::AnswerLog,
    started: Instant,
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
            tray,
            appbars: AppBarHost::new(),
            status,
            layout: Layout::new(1280.0, 1261.0, 60.0, 0, false, 2),
            metrics: (1280.0, 1261.0, 60.0),
            hover: None,
            pressed: None,
            flyout: None,
            flyout_closed: None,
            flyout_gen: 0,
            generations: Default::default(),
            tip: None,
            tip_hover: None,
            popup_open: None,
            logo,
            rect_log: Default::default(),
            started: Instant::now(),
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

    pub fn refresh_status_tip(&mut self, cx: &Ctx) {
        if self.tip.is_some() && self.tip_hover == Some(Tip::Status) {
            self.tip = None;
            self.show_right_tip(&tips::status(self.status, menu::french()), Hit::QuickSettings, cx);
        }
    }

    pub fn glyphs(&self) -> Vec<char> {
        self.status.glyphs()
    }

    /// Recomputes the layout for the clock's width and the promoted icons.
    pub fn relayout(&mut self, width: f32, clock_right: f32, clock_w: f32) {
        self.metrics = (width, clock_right, clock_w);
        let l = self.fresh_layout();
        if l != self.layout {
            log::line(&format!(
                "right side: chevron {:?} icons {:?} quick {:?} glyphs {:?} clock {:?}",
                l.chevron, l.icons, l.quick, l.glyphs, l.clock
            ));
            self.layout = l;
        }
    }

    /// The layout of the current icons and glyphs on the last laid out bar width and clock.
    fn fresh_layout(&self) -> Layout {
        let (width, clock_right, clock_w) = self.metrics;
        let chevron = !self.tray.overflow().is_empty();
        Layout::new(width, clock_right, clock_w, self.tray.visible().len(), chevron, self.glyphs().len())
    }

    /// Icon handles of the promoted icons, left to right.
    pub fn visible_hicons(&self) -> Vec<isize> {
        self.tray.visible().iter().map(|&i| self.tray.tray.icons[i].hicon).collect()
    }

    pub fn all_hicons(&self) -> Vec<isize> {
        self.tray.tray.icons.iter().map(|i| i.hicon).collect()
    }

    /// WM_COPYDATA on `Shell_TrayWnd`: (result, asks). Paints nothing: it may run while the bar
    /// is lent, so the flyout and the bar are redrawn by the asks, in a later message.
    pub fn on_copydata(&mut self, cds: &COPYDATASTRUCT, cx: &Place) -> (isize, Asks) {
        let data = if cds.lpData.is_null() || cds.cbData == 0 {
            &[][..]
        } else {
            // SAFETY: the sender's buffer, valid for this message.
            unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) }
        };
        let mut asks = Asks::default();
        match cds.dwData {
            1 => {
                let (ok, redraw) = self.tray.on_copydata(data);
                asks.redraw = redraw;
                asks.flyout = redraw && self.flyout.is_some();
                (ok as isize, asks)
            }
            0 => {
                let monitor = to_rect(cx.monitor);
                let out = self.appbars.on_copydata(data, monitor, to_rect(cx.bar_rect()), cx.reserved);
                asks.work_area = out.work_area;
                (out.result, asks)
            }
            3 => (self.icon_rect(data, cx), asks),
            n => {
                log::line(&format!("WM_COPYDATA dwData {n}, {} bytes: ignored", data.len()));
                (0, asks)
            }
        }
    }

    /// Shell_NotifyIconGetRect: one corner of the icon's screen rect as MAKELONG(x, y), 0 when
    /// the icon is unknown.
    fn icon_rect(&mut self, data: &[u8], cx: &Place) -> isize {
        use tray_rect::AnswerKey;
        let now = self.started.elapsed().as_millis() as u64;
        let hex = || data.iter().take(64).map(|b| format!("{b:02x}")).collect::<String>();
        let Some(q) = tray_rect::parse(data) else {
            if let Some(skipped) = self.rect_log.admit(&AnswerKey::Unreadable(data.iter().take(64).copied().collect()), None, now) {
                log::line(&format!("icon rect: unreadable payload of {} bytes: {}{}", data.len(), hex(), repeats(skipped)));
            }
            return 0;
        };
        let Some(i) = tray_rect::find(&self.tray.tray.icons, &q) else {
            let ids = q.candidates[0];
            if let Some(skipped) = self.rect_log.admit(&AnswerKey::icon(ids.guid, ids.hwnd, ids.uid, q.corner), None, now) {
                log::line(&format!("icon rect {:?}: no icon for {} bytes {}{}", q.corner, data.len(), hex(), repeats(skipped)));
            }
            return 0;
        };
        let bar = to_rect(cx.bar_rect());
        let on_bar = |span| tray_rect::on_bar(bar, cx.monitor.bottom, cx.scale, span);
        // The icons may have changed since the last paint: lay them out now, without painting.
        let layout = self.fresh_layout();
        let promoted = self.tray.visible().iter().position(|&v| v == i).and_then(|slot| layout.icons.get(slot).copied()).map(on_bar);
        // The cell painted now, which a redraw deferred past a removal has not closed up yet.
        let cell = self.flyout.as_ref().and_then(|f| f.icons.position(&self.tray.tray.icons, i).map(|c| f.cell_rect(c)));
        let chevron = layout.chevron.map(on_bar);
        let icon = &self.tray.tray.icons[i];
        let key = AnswerKey::icon(icon.guid, icon.hwnd, icon.uid, q.corner);
        let r = tray_rect::anchor(promoted, cell, chevron);
        let value = r.map(|r| tray_rect::answer(r, q.corner));
        if let Some(skipped) = self.rect_log.admit(&key, value, now) {
            let name = format!("{:?} {:#x}/{}", q.corner, icon.hwnd, icon.uid);
            match r {
                None => log::line(&format!("icon rect {name}: not shown{}", repeats(skipped))),
                Some(r) => {
                    let from = if promoted.is_some() { "bar" } else if cell.is_some() { "flyout" } else { "chevron" };
                    log::line(&format!("icon rect {name} ({} bytes): {},{},{},{} from {from}{}", data.len(), r.left, r.top, r.right, r.bottom, repeats(skipped)));
                }
            }
        }
        value.unwrap_or(0)
    }

    /// The work area the taskbar and the AppBars leave.
    pub fn work_area(&self, monitor: RECT, reserved: Rect) -> Rect {
        self.appbars.bars.work_area(to_rect(monitor), reserved)
    }

    /// Drops dead icons and bars. An open overflow flyout follows the compacted icon list, so
    /// its cells never name a removed icon's index.
    pub fn prune(&mut self, cx: &Ctx) -> Asks {
        let mut a = Asks::default();
        a.redraw = self.tray.prune();
        if a.redraw {
            self.refresh_flyout(cx);
        }
        a.work_area = self.appbars.prune();
        a
    }

    pub fn icon_at(&self, hit: Option<Hit>) -> Option<usize> {
        match hit {
            Some(Hit::Icon(i)) => self.tray.visible().get(i).copied(),
            _ => None,
        }
    }

    fn is_logo(&self, index: usize) -> bool {
        self.logo.as_ref().is_some_and(|logo| logo.matches(self.tray.tray.icons[index].hicon))
    }

    fn cursor() -> (i32, i32) {
        let mut p = windows::Win32::Foundation::POINT::default();
        // SAFETY: reads the cursor position.
        let _ = unsafe { GetCursorPos(&mut p) };
        (p.x, p.y)
    }

    /// Pointer over the bar at DIP (x, y); None when it left the right side.
    pub fn on_move(&mut self, hit: Option<Hit>, tip: Option<Tip>, hwnd: HWND) -> bool {
        if let Some(i) = self.icon_at(hit) {
            let (x, y) = Self::cursor();
            trayhost::forward(&self.tray.tray.icons[i], Event::Move, x, y);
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

    pub fn leave_tip(&mut self) {
        self.tip_hover = None;
        self.tip = None;
        if let Some(i) = self.popup_open.take() {
            if let Some(icon) = self.tray.tray.icons.get(i) {
                let (x, y) = Self::cursor();
                trayhost::forward(icon, Event::Hover(false), x, y);
            }
        }
    }

    /// The hover delay ran out: show the tip, or tell a version 4 icon to show its own.
    pub fn on_tip_timer(&mut self, cx: &Ctx, task_tip: Option<(String, f32)>) {
        // SAFETY: our own timer.
        let _ = unsafe { KillTimer(Some(cx.hwnd), TIMER_TIP) };
        let Some(target) = self.tip_hover else { return };
        match target {
            Tip::Start | Tip::Pin(_) => {
                if let Some((label, anchor)) = task_tip {
                    self.show_tip(&label, anchor, cx);
                }
            }
            Tip::Clock => self.show_right_tip(&tips::date(), Hit::Clock, cx),
            Tip::Status => self.show_right_tip(&tips::status(self.status, menu::french()), Hit::QuickSettings, cx),
            Tip::Tray(slot) => {
                let hit = Hit::Icon(slot);
                let Some(i) = self.icon_at(Some(hit)) else { return };
                let icon = self.tray.tray.icons[i].clone();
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

    pub fn on_leave(&mut self) -> bool {
        self.leave_tip();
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
            trayhost::forward(&self.tray.tray.icons[i], event, x, y);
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
        if let Some(i) = self.icon_at(hit) {
            let (x, y) = Self::cursor();
            if self.is_logo(i) {
                a.menu = Some((context::Kind::Explorust, x, cx.popup_top()));
            } else {
                trayhost::forward(&self.tray.tray.icons[i], if right_button { Event::RightUp } else { Event::LeftUp }, x, y);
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
            Some(Hit::Clock) => a.post = Some(bus::Command::NotificationCenter),
            Some(Hit::ShowDesktop) => a.post = Some(bus::Command::ShowDesktop),
            _ => {}
        }
        a
    }

    fn toggle_flyout(&mut self, cx: &Ctx) -> Option<(HWND, usize)> {
        if self.flyout.take().is_some() {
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
        let icons = self.tray.overflow();
        let x = self.layout.chevron.map_or(self.layout.left() - crate::right::TRAY_SLOT / 2.0, |(a, b)| (a + b) / 2.0);
        let anchor = cx.screen_x(x);
        let cells = Cells::of(&self.tray.tray.icons, &icons);
        self.flyout = Flyout::open(cells, room, anchor, cx.popup_top(), cx.scale, cx.theme);
        let Some(f) = self.flyout.as_mut() else {
            log::line("flyout: not created");
            return None;
        };
        self.flyout_gen = self.generations.next();
        let hicons: Vec<isize> = icons.iter().map(|&i| self.tray.tray.icons[i].hicon).collect();
        let px = f.icon_px();
        for h in &hicons {
            if !f.has_bitmap(*h) {
                f.set_bitmap(*h, trayhost::icon_image(*h, px));
            }
        }
        f.draw(cx.theme, &hicons);
        if activate {
            Some((f.popup.hwnd, icons.len()))
        } else {
            super::popup::show_flyout(f.popup.hwnd, icons.len(), false);
            None
        }
    }

    /// Draws an open flyout as a drag would leave it: icon `item` dropped at cell `slot`, the
    /// others making room for it (`tray_drop::preview`, the order the drop commits), or as it is
    /// with `None`. An icon from the bar takes a cell only when the flyout has room for it.
    pub fn preview_flyout(&mut self, drag: Option<(usize, crate::tray_drop::Drop)>, theme: &Theme) {
        use crate::tray_drop::{Area, flyout_preview};
        let Some(f) = self.flyout.as_mut() else { return };
        let all = &self.tray.tray.icons;
        // The icons still registered, in their painted order: a removed one's cell closes up here.
        let live = f.icons.live(all);
        let cells = match drag {
            // A bar icon needs a free cell to show in the flyout.
            Some((item, to)) if to.area == Area::Overflow && !live.contains(&item) && f.room == 0 => live,
            Some((item, to)) => flyout_preview(&live, item, to),
            None => live,
        };
        let hover = drag.filter(|(_, to)| to.area == Area::Overflow).map(|(_, to)| to.slot).filter(|&slot| slot < cells.len());
        let painted = Cells::of(all, &cells);
        if f.preview == (drag.is_some(), painted.clone()) && f.hover == hover {
            return;
        }
        f.preview = (drag.is_some(), painted);
        f.hover = hover;
        let hicons: Vec<isize> = cells.iter().map(|&i| self.tray.tray.icons[i].hicon).collect();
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
        let (width, clock_right, clock_w) = self.metrics;
        Layout::new(width, clock_right, clock_w, icons, chevron, self.glyphs().len())
    }

    /// Redraws an open flyout after the icons changed.
    pub fn refresh_flyout(&mut self, cx: &Ctx) {
        let Some(f) = self.flyout.as_mut() else { return };
        let icons = self.tray.overflow();
        if icons.len() != f.icons.len() {
            self.flyout = None;
            return;
        }
        f.icons = Cells::of(&self.tray.tray.icons, &icons);
        let hicons: Vec<isize> = icons.iter().map(|&i| self.tray.tray.icons[i].hicon).collect();
        let px = f.icon_px();
        for h in &hicons {
            if !f.has_bitmap(*h) {
                f.set_bitmap(*h, trayhost::icon_image(*h, px));
            }
        }
        f.draw(cx.theme, &hicons);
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
            self.flyout_closed = Some(Instant::now());
            log::line("flyout closed");
        }
    }

    /// Mouse input in the flyout (client px); returns the anchor of the explorust menu.
    pub fn flyout_mouse(&mut self, msg: u32, x: i32, y: i32, theme: &Theme) -> Option<(i32, i32)> {
        use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP};
        let f = self.flyout.as_mut()?;
        let all = &self.tray.tray.icons;
        // A removed icon's cell stays painted empty until the deferred redraw.
        let painted = |f: &Flyout| -> Vec<isize> { f.icons.resolved(all).iter().map(|i| i.map_or(0, |i| all[i].hicon)).collect() };
        let cell = f.hit(x, y);
        let Some(i) = cell.and_then(|c| f.icons.get(all, c)) else {
            if f.hover.take().is_some() {
                f.draw(theme, &painted(f));
            }
            return None;
        };
        let (sx, sy) = f.cell_center(cell.unwrap_or(0));
        let icon = self.tray.tray.icons[i].clone();
        let ev = match msg {
            WM_MOUSEMOVE => {
                if f.hover != cell {
                    f.hover = cell;
                    f.draw(theme, &painted(f));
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

    /// The foreground changed: tell the AppBars whether a window now covers the monitor.
    pub fn on_foreground(&mut self, fg: HWND, cx: &Ctx) -> Asks {
        let mut a = Asks::default();
        if self.appbars.set_fullscreen(&cx.monitor, fullscreen::covered_monitors(fg)) {
            a.topmost = Some(!self.appbars.fullscreen);
        }
        a
    }
}

/// The suffix of a throttled line: how many identical answers it stands for.
fn repeats(skipped: u32) -> String {
    if skipped == 0 { String::new() } else { format!(" ({skipped} identical answers not logged)") }
}

/// Opens Windows' quick settings like a click on Windows 11's network, volume or battery icons:
/// the notify part when it replies that it handled the command, else Win+A, which Windows' own
/// host answers without explorer (`.agents/research/twinui.md`). Win+A comes from
/// explorust-keys.exe when it takes the request (its UI access reaches past an elevated
/// foreground window, where this process's SendInput is dropped), else from here. On a thread of
/// its own: the reply is a cross-thread send the bar must not wait on.
fn quick_settings() {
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
