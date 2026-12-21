//! The tray and AppBar protocol state behind `Shell_TrayWnd`, in its own cell (`lent::Shared`):
//! the icons, the AppBars and what Shell_NotifyIconGetRect answers from (the last laid out bar
//! metrics and the open flyout's cells). The side holds it only for one statement, never across
//! a popup's window creation, a tooltip or a flyout draw, which can dispatch incoming sent
//! messages: a nested NIM_ADD or GetRect during any of them is answered (`crate::lent`).

use super::appbars::{AppBarHost, to_rect};
use super::log;
use super::popup;
use super::side::{Asks, Place};
use super::trayhost::TrayHost;
use crate::appbar::Rect;
use crate::flyout_cells::Cells;
use crate::right::Layout;
use crate::tray_rect;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

/// The open flyout as GetRect sees it: its window, scale and painted cells.
#[derive(Clone)]
pub struct FlyoutCells {
    pub hwnd: HWND,
    pub scale: f32,
    pub icons: Cells,
}

pub struct Proto {
    pub tray: TrayHost,
    pub appbars: AppBarHost,
    /// Bar width, clock right edge and clock width of the last layout, in DIPs.
    pub metrics: (f32, f32, f32),
    /// Quick settings glyphs of the last layout.
    pub glyphs: usize,
    /// The input indicator's width, 0 without one.
    pub lang: f32,
    /// The open flyout, published by the side after each open, redraw and close.
    pub flyout: Option<FlyoutCells>,
    /// Throttles the Shell_NotifyIconGetRect lines apps cause by polling.
    rect_log: tray_rect::AnswerLog,
    started: Instant,
}

impl Proto {
    pub fn new(tray: TrayHost) -> Proto {
        Proto {
            tray,
            appbars: AppBarHost::new(),
            metrics: (1280.0, 1261.0, 60.0),
            glyphs: 2,
            lang: 0.0,
            flyout: None,
            rect_log: Default::default(),
            started: Instant::now(),
        }
    }

    /// The layout of the current icons on the last laid out bar width, clock and glyphs.
    pub fn layout(&self) -> Layout {
        let (width, clock_right, clock_w) = self.metrics;
        let chevron = !self.tray.overflow().is_empty();
        Layout::with_lang(width, clock_right, clock_w, self.tray.visible().len(), chevron, self.glyphs, self.lang)
    }

    /// The open flyout's cells, while its window lives (a missed publish never answers a
    /// destroyed flyout).
    fn open_flyout(&self) -> Option<&FlyoutCells> {
        // SAFETY: IsWindow only reads the handle table; it sends no message.
        self.flyout.as_ref().filter(|f| unsafe { IsWindow(Some(f.hwnd)) }.as_bool())
    }

    /// WM_COPYDATA on `Shell_TrayWnd`: (result, asks). Paints nothing: it may run while the bar
    /// and the side are lent, so the flyout and the bar are redrawn by the asks, later.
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
                // Also while a flyout is being opened: refresh_flyout does nothing without one.
                asks.flyout = redraw;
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
        let layout = self.layout();
        let promoted = self.tray.visible().iter().position(|&v| v == i).and_then(|slot| layout.icons.get(slot).copied()).map(on_bar);
        // The cell painted now, which a redraw deferred past a removal has not closed up yet.
        let cell = self.open_flyout().and_then(|f| f.icons.position(&self.tray.tray.icons, i).map(|c| popup::cell_rect(f.hwnd, f.scale, c)));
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
}

/// The suffix of a throttled line: how many identical answers it stands for.
pub fn repeats(skipped: u32) -> String {
    if skipped == 0 { String::new() } else { format!(" ({skipped} identical answers not logged)") }
}
