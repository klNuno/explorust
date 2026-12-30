//! The non-activating window chooser above a task button. The bar drives its timers and clicks.

use crate::theme::Theme;
use super::bar::WM_MOUSELEAVE;
use super::popup::{self, Popup};
use super::taskband::ThumbBar;
use crate::thumbbar::{self as TB, Button};
use crate::thumbs::{self as T, ButtonPress, Layout, Presses, R};
use crate::volume::Wheel;
use render::text::{Align, Text};
use render::{Surface, rgba};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT, ID2D1Bitmap1,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    IDWriteTextFormat,
};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail,
    DwmSetWindowAttribute, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{Result, w};
use windows_numerics::{Matrix3x2, Vector2};

pub struct ThumbFlyout {
    pub hwnd: HWND,
    pub slot: usize,
    pub wins: Vec<HWND>,
    pub hover: Option<(usize, bool)>,
    pub presses: Presses,
    wheel: Wheel,
    surface: Surface,
    brush: ID2D1SolidColorBrush,
    tint_abgr: u32,
    text: Text,
    title_fmt: IDWriteTextFormat,
    glyph_fmt: IDWriteTextFormat,
    titles: Vec<String>,
    icon: Option<ID2D1Bitmap1>,
    thumbs: Vec<isize>,
    layout: Layout,
    scale: f32,
    peeking: bool,
    /// Each window's shown thumbnail toolbar buttons.
    bars: Vec<Vec<BarButton>>,
    pub button_hover: Option<(usize, usize)>,
    /// The toolbar button under the left button press, with its window and id.
    pub button_press: Option<ButtonPress>,
    tip: Option<Popup>,
    monitor: RECT,
}

/// What a mouse message did on the toolbar buttons.
pub enum ButtonEvent {
    /// Not on a button: the card handles it.
    NotMine,
    Handled,
    /// A click on button `id` of `window`; `dismiss`: THBF_DISMISSIONCLICK.
    Clicked { window: HWND, id: u32, dismiss: bool },
}

struct BarButton {
    button: Button,
    image: Option<ID2D1Bitmap1>,
}

fn shown_count(bar: Option<&ThumbBar>) -> usize {
    bar.map_or(0, |b| TB::shown(&b.buttons).len())
}

fn title_of(h: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: reads the cached caption into a local buffer without sending WM_GETTEXT.
    let n = unsafe { InternalGetWindowText(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, thread, time::Duration};

    #[test]
    fn hover_title_does_not_wait_for_its_window_thread() {
        thread::scope(|scope| {
            let (ready, window) = mpsc::channel();
            let (resume, paused) = mpsc::channel();
            scope.spawn(move || {
                // SAFETY: the hidden test window is created and destroyed on its owner thread.
                unsafe {
                    let hwnd = CreateWindowExW(
                        WINDOW_EX_STYLE(0), w!("STATIC"), w!("Files title"), WS_POPUP,
                        0, 0, 50, 50, None, None, None, None,
                    ).unwrap();
                    ready.send(hwnd.0 as isize).unwrap();
                    let _ = paused.recv();
                    let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
                    let _ = DestroyWindow(hwnd);
                }
            });
            let hwnd = window.recv().unwrap();
            let (done, title) = mpsc::channel();
            scope.spawn(move || {
                let _ = done.send(title_of(HWND(hwnd as _)));
            });
            let result = title.recv_timeout(Duration::from_secs(2));
            resume.send(()).unwrap();
            assert_eq!(result.as_deref(), Ok("Files title"));
        });
    }
}

impl ThumbFlyout {
    /// Opens over `anchor_x` (screen px, the button's center) above `bar_top`.
    /// `bars`: each window's thumbnail toolbar, if it has one.
    #[allow(clippy::too_many_arguments)]
    pub fn open(slot: usize, wins: Vec<HWND>, bars: Vec<Option<ThumbBar>>, icon: Option<shelldata::Image>, anchor_x: i32, bar_top: i32, scale: f32, theme: &Theme) -> Result<ThumbFlyout> {
        // SAFETY: window creation, DWM thumbnails and drawing on this thread's own windows.
        unsafe {
            let text = Text::new()?;
            let title_fmt = text.format("Segoe UI Variable Text", 12.0, DWRITE_FONT_WEIGHT_NORMAL, Align::Leading)?;
            let _ = title_fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = title_fmt.SetTrimming(&trim, None);
            let glyph_fmt = text.format("Segoe Fluent Icons", 10.0, DWRITE_FONT_WEIGHT_NORMAL, Align::Center)?;
            let inst = GetModuleHandleW(None)?;
            let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(ex, super::popup::CLASS, w!(""), WS_POPUP, 0, 0, 1, 1, None, None, Some(inst.into()), None)?;
            super::peek::keep(hwnd);
            render::backdrop::apply(hwnd, render::backdrop::Backdrop::Acrylic { tint_abgr: theme.tint_abgr });
            let round = DWMWCP_ROUND.0;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
            let surface = Surface::with_buffers(hwnd, 1, 1, 3).inspect_err(|_| {
                let _ = DestroyWindow(hwnd);
            })?;
            let brush = surface.brush(rgba(255, 255, 255, 1.0)).inspect_err(|_| {
                let _ = DestroyWindow(hwnd);
            })?;
            let mut f = ThumbFlyout {
                hwnd,
                slot,
                wins: Vec::new(),
                hover: None,
                presses: Presses::default(),
                wheel: Wheel::default(),
                surface,
                brush,
                tint_abgr: theme.tint_abgr,
                text,
                title_fmt,
                glyph_fmt,
                titles: Vec::new(),
                icon: None,
                thumbs: Vec::new(),
                layout: T::layout_with(&[], &[], (T::CARD_MIN_W, T::TITLE_H + 2.0 * T::GAP)),
                scale,
                peeking: false,
                bars: Vec::new(),
                button_hover: None,
                button_press: None,
                tip: None,
                monitor: RECT::default(),
            };
            f.reopen(slot, wins, bars, icon, anchor_x, bar_top, scale, theme)?;
            Ok(f)
        }
    }

    /// Reconfigures an existing hidden or open flyout window in place, avoiding HWND, D2D, and swap-chain churn.
    #[allow(clippy::too_many_arguments)]
    pub fn reopen(&mut self, slot: usize, wins: Vec<HWND>, bars: Vec<Option<ThumbBar>>, icon: Option<shelldata::Image>, anchor_x: i32, bar_top: i32, scale: f32, theme: &Theme) -> Result<()> {
        self.end_peek();
        unregister(&mut self.thumbs);
        self.tip = None;
        self.hover = None;
        self.button_hover = None;
        self.button_press = None;
        self.presses.cancel();
        self.wheel = Wheel::default();
        // SAFETY: window positioning, DWM thumbnails and drawing on this thread's own window.
        unsafe {
            let monitor = MonitorFromPoint(POINT { x: anchor_x, y: bar_top }, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            GetMonitorInfoW(monitor, &mut info).ok()?;
            let work = info.rcWork;
            let margin = (T::ABOVE_BAR * scale).round() as i32;
            let left = work.left + margin;
            let right = work.right - margin;
            let bottom = work.bottom.min(bar_top - margin);
            let available = ((right - left) as f32 / scale, (bottom - work.top) as f32 / scale);
            if available.0 < T::CARD_MIN_W || available.1 < T::TITLE_H + 2.0 * T::GAP {
                return Err(windows_core::Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG));
            }
            let mut sizes = Vec::with_capacity(wins.len());
            self.thumbs.reserve(wins.len());
            for h in &wins {
                let (id, sz) = match DwmRegisterThumbnail(self.hwnd, *h) {
                    Ok(id) => (id, DwmQueryThumbnailSourceSize(id).unwrap_or_default()),
                    Err(_) => (0, Default::default()),
                };
                self.thumbs.push(id);
                sizes.push((sz.cx as f32, sz.cy as f32));
            }
            let counts: Vec<usize> = bars.iter().map(|b| shown_count(b.as_ref())).collect();
            let layout = T::layout_with(&sizes, &counts, available);
            if layout.cards.iter().all(|c| c.thumb.is_none()) {
                unregister(&mut self.thumbs);
            }
            let (w, h) = ((layout.w * scale).round().max(1.0) as i32, (layout.h * scale).round().max(1.0) as i32);
            let x = T::place_x(anchor_x as f32, w as f32, left as f32, right as f32) as i32;
            let y = bottom - h;
            if self.tint_abgr != theme.tint_abgr {
                render::backdrop::apply(self.hwnd, render::backdrop::Backdrop::Acrylic { tint_abgr: theme.tint_abgr });
                self.tint_abgr = theme.tint_abgr;
            }
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
            self.surface.resize(w as u32, h as u32).inspect_err(|_| {
                unregister(&mut self.thumbs);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            })?;
            self.slot = slot;
            self.scale = scale;
            self.monitor = info.rcMonitor;
            self.layout = layout;
            self.icon = icon.and_then(|i| self.surface.bitmap(i.width, i.height, &i.to_premultiplied_bgra()).ok());
            self.titles = wins.iter().map(|h| title_of(*h)).collect();
            self.wins = wins;
            self.bars = bars.iter().map(|b| self.bar_buttons(b.as_ref())).collect();
            self.place_thumbs();
            self.draw(theme);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            Ok(())
        }
    }

    /// Hides the flyout, releases DWM thumbnails and bitmaps, and shrinks the swap chain to 1x1 while keeping the HWND warm.
    pub fn park(&mut self) {
        self.end_peek();
        unregister(&mut self.thumbs);
        self.tip = None;
        self.hover = None;
        self.button_hover = None;
        self.button_press = None;
        self.presses.cancel();
        self.icon = None;
        self.bars.clear();
        self.wins.clear();
        self.titles.clear();
        // SAFETY: hides our own popup window before shrinking its swap chain.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        let _ = self.surface.resize(1, 1);
    }

    fn set_brush(&self, (r, g, b, a): (u8, u8, u8, f32)) -> &ID2D1SolidColorBrush {
        // SAFETY: updates the color of this thread's own solid brush.
        unsafe { self.brush.SetColor(&self.surface.ink(rgba(r, g, b, a))) };
        &self.brush
    }

    fn bar_buttons(&self, bar: Option<&ThumbBar>) -> Vec<BarButton> {
        let Some(bar) = bar else { return Vec::new() };
        TB::shown(&bar.buttons)
            .into_iter()
            .map(|b| BarButton {
                button: b.clone(),
                image: bar.image(b).and_then(|i| self.surface.bitmap(i.width, i.height, &i.to_premultiplied_bgra()).ok()),
            })
            .collect()
    }

    /// A window's toolbar changed: redraw it, or false when its button count changed and the
    /// flyout needs a new layout.
    pub fn set_bar(&mut self, window: isize, bar: Option<&ThumbBar>, theme: &Theme) -> bool {
        let Some(i) = self.wins.iter().position(|w| w.0 as isize == window) else { return true };
        let layout_count = self.layout.cards.get(i.wrapping_sub(self.layout.first)).and_then(|c| c.bar).map_or(0, |(_, n)| n);
        let thumbs_shown = self.layout.cards.iter().any(|c| c.thumb.is_some());
        if thumbs_shown && shown_count(bar) != layout_count {
            return false;
        }
        self.bars[i] = self.bar_buttons(bar);
        self.draw(theme);
        true
    }

    /// The toolbar button under a client point in px: (window, shown button).
    pub fn button_at(&self, x_px: i32, y_px: i32) -> Option<(usize, usize)> {
        T::button_at(&self.layout, x_px as f32 / self.scale, y_px as f32 / self.scale)
    }

    pub fn button(&self, (i, b): (usize, usize)) -> Option<&Button> {
        Some(&self.bars.get(i)?.get(b)?.button)
    }

    /// Toolbar button `at` with its window and id, and whether a click on it does something.
    fn press_at(&self, at: (usize, usize)) -> Option<(ButtonPress, bool)> {
        let b = self.button(at)?;
        let window = self.wins.get(at.0)?.0 as isize;
        Some((ButtonPress { at, window, id: b.id }, b.clickable()))
    }

    /// The pointer is over toolbar button `at` (None: off the buttons): light it and show its tooltip.
    pub fn hover_button(&mut self, at: Option<(usize, usize)>, theme: &Theme) {
        if at == self.button_hover {
            return;
        }
        self.button_hover = at;
        self.tip = None;
        if let Some((i, b)) = at
            && let Some(button) = self.button((i, b)).filter(|b| !b.tip.is_empty())
            && let Some(r) = i.checked_sub(self.layout.first).and_then(|row| self.layout.cards.get(row)).and_then(|c| c.buttons().get(b).copied())
        {
            let mut wr = RECT::default();
            // SAFETY: reads our own window's rect.
            let _ = unsafe { GetWindowRect(self.hwnd, &mut wr) };
            let k = self.scale;
            let x = wr.left + ((r.x + r.w / 2.0) * k).round() as i32;
            let top = wr.top + (r.y * k).round() as i32;
            self.tip = popup::tooltip(&button.tip, x, top, k, theme, self.monitor);
        }
        self.draw(theme);
    }

    /// A mouse message for the toolbar buttons, before the card sees it.
    pub fn button_mouse(&mut self, msg: u32, x: i32, y: i32, theme: &Theme) -> ButtonEvent {
        let at = self.button_at(x, y);
        match msg {
            WM_MOUSEMOVE => self.hover_button(at, theme),
            WM_MOUSELEAVE => {
                self.button_press = None;
                self.hover_button(None, theme);
            }
            WM_CANCELMODE | WM_CAPTURECHANGED => self.button_press = None,
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let Some(at) = at else { return ButtonEvent::NotMine };
                self.presses.cancel();
                self.tip = None;
                self.button_press = self.press_at(at).filter(|(_, clickable)| *clickable).map(|(p, _)| p);
                self.draw(theme);
                return ButtonEvent::Handled;
            }
            WM_LBUTTONUP => {
                let pressed = self.button_press.take();
                let Some(at) = at else {
                    if pressed.is_some() {
                        self.draw(theme);
                        return ButtonEvent::Handled;
                    }
                    return ButtonEvent::NotMine;
                };
                self.draw(theme);
                return match T::button_release(pressed, self.press_at(at)).and_then(|p| Some((p, self.button(p.at)?.dismisses()))) {
                    Some((p, dismiss)) => ButtonEvent::Clicked { window: HWND(p.window as _), id: p.id, dismiss },
                    None => ButtonEvent::Handled,
                };
            }
            _ => {}
        }
        ButtonEvent::NotMine
    }

    fn place_thumbs(&self) {
        let k = self.scale;
        let px = |v: f32| (v * k).round() as i32;
        for (id, c) in self.thumbs.iter().zip(&self.layout.cards) {
            if *id == 0 {
                continue;
            }
            let Some(r) = c.thumb else { continue };
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: RECT { left: px(r.x), top: px(r.y), right: px(r.x + r.w), bottom: px(r.y + r.h) },
                opacity: 255,
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
                ..Default::default()
            };
            // SAFETY: a thumbnail registered on our window.
            let _ = unsafe { DwmUpdateThumbnailProperties(*id, &props) };
        }
    }

    /// The card and close button under a client point in px.
    pub fn hit(&self, x_px: i32, y_px: i32) -> Option<(usize, bool)> {
        T::hit(&self.layout, x_px as f32 / self.scale, y_px as f32 / self.scale)
    }

    pub fn scroll_at(&self, x_px: i32, y_px: i32) -> Option<isize> {
        self.layout.scroll_at(x_px as f32 / self.scale, y_px as f32 / self.scale)
    }

    pub fn scroll_wheel(&mut self, delta: i16, theme: &Theme) -> bool {
        self.presses.cancel();
        let step = -self.wheel.push(delta);
        self.scroll(step as isize, theme)
    }

    pub fn scroll(&mut self, step: isize, theme: &Theme) -> bool {
        if !self.layout.scroll(step) {
            return false;
        }
        self.presses.cancel();
        self.end_peek();
        self.hover = None;
        self.draw(theme);
        true
    }

    pub fn peek(&mut self) {
        let Some(&window) = self.hover.and_then(|(i, _)| self.wins.get(i)) else { return };
        self.peeking = super::peek::set(self.hwnd, Some(window));
        super::log::line(&format!("thumbnail peek {:?}: {}", window.0, self.peeking));
    }

    pub fn end_peek(&mut self) {
        if self.peeking {
            super::peek::set(self.hwnd, None);
            self.peeking = false;
        }
    }

    pub fn draw(&self, theme: &Theme) {
        let s = &self.surface;
        s.begin();
        let k = self.scale;
        let (fg, card_hover, close_hover) = if theme.light {
            ((0u8, 0u8, 0u8, 0.896f32), (0u8, 0u8, 0u8, 0.0373f32), (196u8, 43u8, 28u8, 1.0f32))
        } else {
            ((255, 255, 255, 1.0), (255, 255, 255, 0.0605), (196, 43, 28, 1.0))
        };
        // SAFETY: drawing calls between BeginDraw and EndDraw on this window's context.
        unsafe {
            let ctx = &s.ctx;
            ctx.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: 0.0, M32: 0.0 });
            for (row, c) in self.layout.cards.iter().enumerate() {
                let i = self.layout.first + row;
                let hovered = self.hover.map(|h| h.0) == Some(i);
                if hovered {
                    let r = c.card;
                    let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }, radiusX: T::RADIUS, radiusY: T::RADIUS };
                    ctx.FillRoundedRectangle(&rr, self.set_brush(card_hover));
                }
                let t = c.title;
                let mut text_x = t.x + T::PAD;
                if let Some(bmp) = &self.icon {
                    let top = t.y + (t.h - T::ICON) / 2.0;
                    let r = D2D_RECT_F { left: t.x + T::PAD, top, right: t.x + T::PAD + T::ICON, bottom: top + T::ICON };
                    ctx.DrawBitmap(bmp, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                    text_x += T::ICON + 8.0;
                }
                let text_right = if hovered { c.close.x - 2.0 } else { t.x + t.w - T::PAD };
                if let Some(title) = self.titles.get(i) {
                    let wt: Vec<u16> = title.encode_utf16().collect();
                    if let Ok(l) = self.text.factory.CreateTextLayout(&wt, &self.title_fmt, (text_right - text_x).max(1.0), t.h) {
                        let top = t.y + (t.h - 16.0) / 2.0;
                        ctx.DrawTextLayout(Vector2 { X: text_x, Y: top }, &l, self.set_brush(fg), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                }
                if let Some(bar) = self.bars.get(i) {
                    for (b, (r, bb)) in c.buttons().into_iter().zip(bar).enumerate() {
                        let lit = self.button_hover == Some((i, b)) && bb.button.lights();
                        let pressed = lit && self.button_press.is_some_and(|p| p.at == (i, b) && p.id == bb.button.id);
                        if lit {
                            let a = if pressed { card_hover.3 * 0.6 } else { card_hover.3 * 2.0 };
                            let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }, radiusX: T::RADIUS, radiusY: T::RADIUS };
                            ctx.FillRoundedRectangle(&rr, self.set_brush((card_hover.0, card_hover.1, card_hover.2, a)));
                        }
                        if let Some(bmp) = &bb.image {
                            let (x, y) = (r.x + (r.w - TB::ICON) / 2.0, r.y + (r.h - TB::ICON) / 2.0);
                            let dst = D2D_RECT_F { left: x, top: y, right: x + TB::ICON, bottom: y + TB::ICON };
                            let opacity = if bb.button.disabled() { 0.4 } else { 1.0 };
                            ctx.DrawBitmap(bmp, Some(&dst), opacity, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                        }
                    }
                }
                if hovered {
                    let cr = c.close;
                    let on_close = self.hover == Some((i, true));
                    if on_close {
                        let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cr.x, top: cr.y, right: cr.x + cr.w, bottom: cr.y + cr.h }, radiusX: T::RADIUS, radiusY: T::RADIUS };
                        ctx.FillRoundedRectangle(&rr, self.set_brush(close_hover));
                    }
                    self.draw_glyph(cr, 0xE8BB, if on_close { (255, 255, 255, 1.0) } else { fg });
                }
            }
            if let Some([up, down]) = self.layout.scroll_buttons {
                for (rect, glyph, step) in [(up, 0xE70E, -1), (down, 0xE70D, 1)] {
                    let alpha = if self.layout.can_scroll(step) { fg.3 } else { fg.3 * 0.35 };
                    self.draw_glyph(rect, glyph, (fg.0, fg.1, fg.2, alpha));
                }
            }
        }
        let _ = s.end();
    }

    fn draw_glyph(&self, rect: R, glyph: u16, color: (u8, u8, u8, f32)) {
        let brush = self.set_brush(color);
        // SAFETY: the caller draws into this surface between BeginDraw and EndDraw.
        unsafe {
            if let Ok(l) = self.text.factory.CreateTextLayout(&[glyph], &self.glyph_fmt, rect.w, rect.h) {
                self.surface.ctx.DrawTextLayout(
                    Vector2 { X: rect.x, Y: rect.y + (rect.h - 13.0) / 2.0 }, &l, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
    }
}

fn unregister(thumbs: &mut Vec<isize>) {
    for id in thumbs.drain(..).filter(|id| *id != 0) {
        // SAFETY: each id is a thumbnail registered on our window.
        let _ = unsafe { DwmUnregisterThumbnail(id) };
    }
}

impl Drop for ThumbFlyout {
    fn drop(&mut self) {
        self.end_peek();
        unregister(&mut self.thumbs);
        super::drops::revoke(self.hwnd);
        // SAFETY: the window this flyout owns.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}
