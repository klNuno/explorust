//! Drawing the bar with crates/render: Start, task buttons with their icons, indicators, hover
//! and press states, the clock. Everything is laid out in DIPs and scaled to the monitor's DPI.

use crate::geom::{self as G, Row};
use crate::input_lang::{self, Badge};
use crate::right::{self, Hit, Layout};
use crate::theme::{Rgba, Theme};
use render::text::{Align, Text};
use render::{Surface, rgba};
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT, ID2D1Bitmap1,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_METRICS,
    DWRITE_TEXT_RANGE, IDWriteTextFormat, IDWriteTextLayout, IDWriteTypography,
};
use windows::Win32::UI::WindowsAndMessaging::{IDI_APPLICATION, LoadIconW};
use windows_core::Result;
use windows_numerics::{Matrix3x2, Vector2};

/// One slot as drawn: slot 0 is Start (`key` None).
pub struct Slot<'a> {
    pub key: Option<&'a str>,
    pub pinned: bool,
    pub running: bool,
    pub active: bool,
    pub flashing: bool,
    pub hover: f32,
    pub press: f32,
    pub focused: bool,
    /// ITaskbarList3 progress and the animation clock in seconds (indeterminate).
    pub progress: Option<(crate::taskband::Progress, f32)>,
    /// The window whose overlay badge shows on this button.
    pub overlay: Option<isize>,
    pub x_offset: f32,
    pub dragged: bool,
}

/// The right side as drawn.
pub struct RightView<'a> {
    pub layout: &'a Layout,
    /// Icon handles of the promoted tray icons, left to right.
    pub icons: &'a [isize],
    pub glyphs: &'a [char],
    /// The input indicator's lines.
    pub lang: Option<&'a Badge>,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    /// Keyboard focus (Win+B).
    pub focus: Option<Hit>,
    pub drag: Option<TrayDragView>,
}

/// A tray icon dragged onto the bar: where each icon shown now is drawn (the bar the drop
/// leaves, `None` for the dragged one), the chevron there, and the dragged icon's center.
pub struct TrayDragView {
    pub slots: Vec<Option<(f32, f32)>>,
    pub chevron: Option<(f32, f32)>,
    /// The dragged icon's center and handle; None while it is over the flyout.
    pub dragged: Option<(f32, isize)>,
}

struct ClockCache {
    lines: (String, String),
    width: f32,
    layouts: [Option<IDWriteTextLayout>; 2],
}

struct LangCache {
    top: String,
    bottom: Option<String>,
    width: f32,
    layouts: [Option<IDWriteTextLayout>; 2],
    layout_w: f32,
}

pub struct Scene {
    surface: Surface,
    text: Text,
    brush: ID2D1SolidColorBrush,
    clock_fmt: IDWriteTextFormat,
    /// The input indicator's lines: the clock's font, centered.
    lang_fmt: IDWriteTextFormat,
    glyph_fmt: IDWriteTextFormat,
    chevron_fmt: IDWriteTextFormat,
    clock_baseline: f32,
    lang_baseline: f32,
    glyph_baseline: f32,
    chevron_baseline: f32,
    tabular: Option<IDWriteTypography>,
    clock_cache: RefCell<Option<ClockCache>>,
    lang_cache: RefCell<Option<LangCache>>,
    glyph_cache: RefCell<HashMap<char, IDWriteTextLayout>>,
    chevron_layout: RefCell<Option<(u32, IDWriteTextLayout)>>,
    start: ID2D1Bitmap1,
    fallback: Option<ID2D1Bitmap1>,
    icons: HashMap<String, Option<ID2D1Bitmap1>>,
    tray: HashMap<isize, Option<ID2D1Bitmap1>>,
    /// Overlay badges by window.
    overlays: HashMap<isize, ID2D1Bitmap1>,
    pub scale: f32,
    pub width: f32,
}

impl Scene {
    pub fn new(hwnd: HWND, w_px: u32, h_px: u32, scale: f32, theme: &Theme) -> Result<Scene> {
        let surface = Surface::below_children(hwnd, w_px, h_px)?;
        let brush = surface.brush(rgba(255, 255, 255, 1.0))?;
        let text = Text::new()?;
        let clock_fmt = text.format("Segoe UI Variable Text", G::TEXT_PX, DWRITE_FONT_WEIGHT_NORMAL, Align::Trailing)?;
        let lang_fmt = text.format("Segoe UI Variable Text", G::TEXT_PX, DWRITE_FONT_WEIGHT_NORMAL, Align::Center)?;
        let glyph_fmt = text.format("Segoe Fluent Icons", right::GLYPH, DWRITE_FONT_WEIGHT_NORMAL, Align::Center)?;
        let chevron_fmt = text.format("Segoe Fluent Icons", G::CHEVRON_PX, DWRITE_FONT_WEIGHT_NORMAL, Align::Center)?;
        let clock_baseline = text.baseline(&clock_fmt);
        let lang_baseline = text.baseline(&lang_fmt);
        let glyph_baseline = text.baseline(&glyph_fmt);
        let chevron_baseline = text.baseline(&chevron_fmt);
        // SAFETY: builds a reusable tabular-figures typography object on this thread's factory.
        let tabular = unsafe {
            text.factory.CreateTypography().ok().inspect(|t| {
                let _ = t.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                });
            })
        };
        let logo = start_image(theme.light, (G::START_SQ * scale).round() as u32);
        let start = surface.bitmap(logo.width, logo.height, &logo.to_premultiplied_bgra())?;
        // The system's shared generic application icon doesn't call a shell provider.
        let fallback = unsafe { LoadIconW(None, IDI_APPLICATION) }.ok()
            .and_then(|icon| super::trayhost::icon_image(icon.0 as isize, (G::ICON * scale).round() as i32))
            .and_then(|img| surface.bitmap(img.width, img.height, &img.to_premultiplied_bgra()).ok());
        Ok(Scene {
            surface,
            text,
            brush,
            clock_fmt,
            lang_fmt,
            glyph_fmt,
            chevron_fmt,
            clock_baseline,
            lang_baseline,
            glyph_baseline,
            chevron_baseline,
            tabular,
            clock_cache: RefCell::new(None),
            lang_cache: RefCell::new(None),
            glyph_cache: RefCell::new(HashMap::new()),
            chevron_layout: RefCell::new(None),
            start,
            fallback,
            icons: HashMap::new(),
            tray: HashMap::new(),
            overlays: HashMap::new(),
            scale,
            width: w_px as f32 / scale,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.width = width as f32 / self.scale;
        self.surface.resize(width, height)
    }

    pub fn icon_px(&self) -> i32 {
        (G::ICON * self.scale).round() as i32
    }

    pub fn has_icon(&self, key: &str) -> bool {
        self.icons.contains_key(key)
    }

    pub fn set_icon(&mut self, key: &str, img: Option<shelldata::Image>) {
        let bmp = img.and_then(|i| self.surface.bitmap(i.width, i.height, &i.to_premultiplied_bgra()).ok());
        self.icons.insert(key.to_string(), bmp);
    }

    /// Drops a button's icon so the next load reads it again; true when there was one.
    pub fn forget_icon(&mut self, key: &str) -> bool {
        self.icons.remove(key).is_some()
    }

    pub fn keep_window_icons(&mut self, groups: &[crate::model::Group]) {
        // Keep previously used icons hot across app reopens, but bound entries that are no
        // longer pinned or running. The currently visible icons are never evicted.
        if self.icons.len() > groups.len() + 128 {
            self.icons.retain(|key, _| groups.iter().any(|group| group.key == *key));
        }
    }

    pub fn set_overlay(&mut self, hwnd: isize, img: Option<shelldata::Image>) {
        match img.and_then(|i| self.surface.bitmap(i.width, i.height, &i.to_premultiplied_bgra()).ok()) {
            Some(b) => {
                self.overlays.insert(hwnd, b);
            }
            None => {
                self.overlays.remove(&hwnd);
            }
        }
    }

    pub fn tray_px(&self) -> i32 {
        (right::TRAY_ICON * self.scale).round() as i32
    }

    pub fn has_tray_icon(&self, hicon: isize) -> bool {
        self.tray.contains_key(&hicon)
    }

    pub fn set_tray_icon(&mut self, hicon: isize, img: Option<shelldata::Image>) {
        let bmp = img.and_then(|i| self.surface.bitmap(i.width, i.height, &i.to_premultiplied_bgra()).ok());
        self.tray.insert(hicon, bmp);
    }

    /// Forgets the bitmaps of icon handles no longer shown.
    pub fn keep_tray_icons(&mut self, live: &[isize]) {
        self.tray.retain(|h, _| live.contains(h));
    }

    /// Width of the input indicator's button in DIPs, 0 without one.
    pub fn lang_width(&self, badge: Option<&Badge>) -> f32 {
        let Some(b) = badge else { return 0.0 };
        let mut cache = self.lang_cache.borrow_mut();
        if let Some(c) = cache.as_ref()
            && c.top == b.top
            && c.bottom == b.bottom
        {
            return c.width;
        }
        let measure = |s: &str| {
            let w: Vec<u16> = s.encode_utf16().collect();
            let mut m = DWRITE_TEXT_METRICS::default();
            // SAFETY: a DirectWrite layout measured and dropped.
            unsafe {
                match self.text.factory.CreateTextLayout(&w, &self.lang_fmt, 400.0, 100.0) {
                    Ok(l) if l.GetMetrics(&mut m).is_ok() => m.width,
                    _ => 0.0,
                }
            }
        };
        let width = input_lang::width(measure(&b.top).max(b.bottom.as_deref().map_or(0.0, measure)));
        *cache = Some(LangCache {
            top: b.top.clone(),
            bottom: b.bottom.clone(),
            width,
            layouts: [None, None],
            layout_w: 0.0,
        });
        width
    }

    /// Width of the clock text in DIPs: the wider of its two lines.
    pub fn clock_width(&self, clock: &(String, String)) -> f32 {
        self.ensure_clock_cache(clock);
        self.clock_cache.borrow().as_ref().map_or(0.0, |c| c.width)
    }

    fn ensure_clock_cache(&self, clock: &(String, String)) {
        let mut cache = self.clock_cache.borrow_mut();
        if let Some(c) = cache.as_ref()
            && c.lines == *clock
        {
            return;
        }
        let make = |s: &str| -> (f32, Option<IDWriteTextLayout>) {
            let w: Vec<u16> = s.encode_utf16().collect();
            // SAFETY: builds a DirectWrite layout of 200 DIPs width for both measurement and draw.
            unsafe {
                let Ok(l) = self.text.factory.CreateTextLayout(&w, &self.clock_fmt, 200.0, 100.0) else {
                    return (0.0, None);
                };
                if let Some(t) = &self.tabular {
                    let _ = l.SetTypography(t, DWRITE_TEXT_RANGE { startPosition: 0, length: w.len() as u32 });
                }
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = l.GetMetrics(&mut m);
                (m.width, Some(l))
            }
        };
        let (w0, l0) = make(&clock.0);
        let (w1, l1) = make(&clock.1);
        *cache = Some(ClockCache { lines: clock.clone(), width: w0.max(w1), layouts: [l0, l1] });
    }

    /// Sets the reusable solid-color brush and returns a reference to it.
    fn brush(&self, c: Rgba) -> &ID2D1SolidColorBrush {
        // SAFETY: updates the color of this thread's own D2D solid color brush.
        unsafe { self.brush.SetColor(&self.surface.ink(rgba(c.0, c.1, c.2, c.3))) };
        &self.brush
    }

    /// Chevron, promoted tray icons, quick settings glyphs and the hover states of the right side.
    fn draw_right(&self, theme: &Theme, v: &RightView) -> Result<()> {
        let ctx = &self.surface.ctx;
        let l = v.layout;
        let (top, h) = (right::BUTTON_TOP, right::BUTTON_H);
        // SAFETY: drawing calls between BeginDraw and EndDraw on this thread's context.
        unsafe {
            for hit in [v.hover, v.pressed].into_iter().flatten() {
                if hit == Hit::ShowDesktop {
                    continue;
                }
                let Some((a, b)) = l.span(hit) else { continue };
                let c = theme.active_bg;
                let alpha = if v.pressed == Some(hit) { theme.press_bg.3 } else { theme.hover_bg.3 };
                let rr = D2D1_ROUNDED_RECT { rect: rect(a, top, b - a, h), radiusX: G::BUTTON_RADIUS, radiusY: G::BUTTON_RADIUS };
                ctx.FillRoundedRectangle(&rr, self.brush((c.0, c.1, c.2, alpha)));
            }
            if let Some((a, b)) = v.focus.and_then(|f| l.span(f)) {
                let fr = D2D1_ROUNDED_RECT { rect: rect(a + 1.0, top + 1.0, b - a - 2.0, h - 2.0), radiusX: G::BUTTON_RADIUS, radiusY: G::BUTTON_RADIUS };
                ctx.DrawRoundedRectangle(&fr, self.brush(theme.focus), 2.0, None);
            }
            let ink = self.brush(theme.text);
            let chevron = v.drag.as_ref().map_or(l.chevron, |d| d.chevron);
            if let Some((a, b)) = chevron {
                let w = (b - a).max(1.0);
                let key = (w * 4.0).round() as u32;
                let mut slot = self.chevron_layout.borrow_mut();
                if slot.as_ref().is_none_or(|(k, _)| *k != key) {
                    let units = [0xE70Eu16];
                    *slot = self.text.factory.CreateTextLayout(&units, &self.chevron_fmt, w, 100.0).ok().map(|l| (key, l));
                }
                if let Some((_, layout)) = slot.as_ref() {
                    ctx.DrawTextLayout(
                        Vector2 { X: a, Y: G::CHEVRON_BASELINE - self.chevron_baseline },
                        layout,
                        ink,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
            for (i, (a, b)) in l.icons.iter().enumerate() {
                let (a, b) = match &v.drag {
                    Some(drag) => match drag.slots.get(i).copied().flatten() {
                        Some(span) => span,
                        None => continue,
                    },
                    None => (*a, *b),
                };
                let Some(Some(bmp)) = v.icons.get(i).and_then(|h| self.tray.get(h)) else { continue };
                let s = right::TRAY_ICON;
                let x = ((a + b) / 2.0 - s / 2.0).round();
                ctx.DrawBitmap(bmp, Some(&rect(x, right::GLYPH_TOP, s, s)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            }
            if let Some((x, icon)) = v.drag.as_ref().and_then(|d| d.dragged) && let Some(Some(bmp)) = self.tray.get(&icon) {
                let s = right::TRAY_ICON;
                ctx.DrawBitmap(bmp, Some(&rect(x - s / 2.0, right::GLYPH_TOP, s, s)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            }
            if let (Some(b), Some((a, z))) = (v.lang, l.lang) {
                let w = (z - a).max(1.0);
                let _ = self.lang_width(Some(b));
                let mut cache = self.lang_cache.borrow_mut();
                if let Some(c) = cache.as_mut() {
                    if (c.layout_w - w).abs() > 0.25 || c.layouts[0].is_none() {
                        let make = |s: &str| {
                            let units: Vec<u16> = s.encode_utf16().collect();
                            self.text.factory.CreateTextLayout(&units, &self.lang_fmt, w, 100.0).ok()
                        };
                        c.layouts = [make(&c.top), c.bottom.as_deref().and_then(make)];
                        c.layout_w = w;
                    }
                    match (&c.layouts[0], &c.layouts[1]) {
                        (Some(l0), Some(l1)) => {
                            ctx.DrawTextLayout(Vector2 { X: a, Y: G::LINE1_BASELINE - self.lang_baseline }, l0, ink, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                            ctx.DrawTextLayout(Vector2 { X: a, Y: G::LINE2_BASELINE - self.lang_baseline }, l1, ink, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                        }
                        (Some(l0), None) => {
                            ctx.DrawTextLayout(Vector2 { X: a, Y: input_lang::SINGLE_BASELINE - self.lang_baseline }, l0, ink, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                        }
                        _ => {}
                    }
                }
            }
            let mut glyphs = self.glyph_cache.borrow_mut();
            for (&g, &x) in v.glyphs.iter().zip(&l.glyphs) {
                let layout = match glyphs.entry(g) {
                    std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        let mut buf = [0u16; 2];
                        let units = g.encode_utf16(&mut buf);
                        self.text.factory.CreateTextLayout(units, &self.glyph_fmt, right::GLYPH, 100.0).ok().map(|l| e.insert(l))
                    }
                };
                if let Some(layout) = layout {
                    ctx.DrawTextLayout(
                        Vector2 { X: x, Y: G::GLYPH_BASELINE - self.glyph_baseline },
                        &*layout,
                        ink,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
        }
        Ok(())
    }

    /// The button's progress bar where the indicator is: a track the button's width, the filled
    /// part in the state's color, or a moving segment when indeterminate.
    fn draw_progress(&self, theme: &Theme, cx: f32, p: crate::taskband::Progress, t: f32) -> Result<()> {
        use crate::taskband::ProgressState as P;
        let ctx = &self.surface.ctx;
        let w = G::PROGRESS_W;
        let x0 = cx - w / 2.0;
        let y = G::INDICATOR_Y;
        let h = G::INDICATOR_H;
        let r = h / 2.0;
        let c = match p.state {
            P::Error => theme.progress_error,
            P::Paused => theme.progress_paused,
            _ => theme.progress,
        };
        // SAFETY: drawing calls between BeginDraw and EndDraw on this thread's context.
        unsafe {
            let track = D2D1_ROUNDED_RECT { rect: rect(x0, y, w, h), radiusX: r, radiusY: r };
            ctx.FillRoundedRectangle(&track, self.brush(theme.progress_track));
            let (a, len) = if p.state == P::Indeterminate {
                let seg = w * 0.4;
                let k = (t % 1.5) / 1.5;
                let a = -seg + (w + seg) * k;
                (a.max(0.0), (a + seg).min(w) - a.max(0.0))
            } else {
                (0.0, (w * p.value).max(h))
            };
            if len > 0.0 {
                let fill = D2D1_ROUNDED_RECT { rect: rect(x0 + a, y, len, h), radiusX: r, radiusY: r };
                ctx.FillRoundedRectangle(&fill, self.brush(c));
            }
        }
        Ok(())
    }

    pub fn draw(&self, theme: &Theme, slots: &[Slot], clock: &(String, String), right: &RightView, row: Row) -> Result<()> {
        let s = &self.surface;
        let ctx = &s.ctx;
        s.begin();
        s.paint_base(render::style::Part::Taskbar);
        // SAFETY: drawing calls between BeginDraw and EndDraw on this thread's context.
        unsafe {
            let k = self.scale;
            ctx.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: 0.0, M32: 0.0 });
            let slots = slots.iter().take(row.buttons).enumerate();
            for (i, b) in slots.clone().filter(|(_, b)| !b.dragged).chain(slots.filter(|(_, b)| b.dragged)) {
                let cx = row.cx(i) + b.x_offset;
                let (ox, y, w, h) = G::BUTTON_BG;
                let bg = rect(cx + ox, y, w, h);
                let rr = D2D1_ROUNDED_RECT { rect: bg, radiusX: G::BUTTON_RADIUS, radiusY: G::BUTTON_RADIUS };
                let mut fill = 0.0f32;
                if b.active {
                    fill = theme.active_bg.3;
                }
                fill = fill.max(b.hover * theme.hover_bg.3);
                if b.dragged {
                    fill = fill.max(theme.hover_bg.3);
                }
                if b.press > 0.0 {
                    fill = fill * (1.0 - b.press) + theme.press_bg.3 * b.press;
                }
                if b.flashing {
                    ctx.FillRoundedRectangle(&rr, self.brush(theme.attention_bg));
                }
                if fill > 0.0 && !b.flashing {
                    // Windows draws a 38 px fill inside a 1 px stroke that closes the 40 px box.
                    let c = theme.active_bg;
                    let inner = D2D1_ROUNDED_RECT { rect: rect(bg.left + 1.0, bg.top + 1.0, w - 2.0, h - 2.0), radiusX: G::BUTTON_RADIUS - 1.0, radiusY: G::BUTTON_RADIUS - 1.0 };
                    ctx.FillRoundedRectangle(&inner, self.brush((c.0, c.1, c.2, fill)));
                    let k = if b.active { 1.0 } else { b.hover };
                    if theme.active_stroke.3 > 0.0 && k > 0.0 {
                        let sr = D2D1_ROUNDED_RECT { rect: rect(bg.left + 0.5, bg.top + 0.5, w - 1.0, h - 1.0), radiusX: G::BUTTON_RADIUS - 0.5, radiusY: G::BUTTON_RADIUS - 0.5 };
                        let c = theme.active_stroke;
                        ctx.DrawRoundedRectangle(&sr, self.brush((c.0, c.1, c.2, c.3 * k)), 1.0, None);
                        let c = theme.active_stroke_bottom;
                        let line = rect(bg.left + G::BUTTON_RADIUS, bg.bottom - 1.0, w - 2.0 * G::BUTTON_RADIUS, 1.0);
                        ctx.FillRectangle(&line, self.brush((c.0, c.1, c.2, c.3 * k)));
                    }
                }
                if b.focused {
                    let fr = D2D1_ROUNDED_RECT { rect: rect(bg.left + 1.0, bg.top + 1.0, w - 2.0, h - 2.0), radiusX: G::BUTTON_RADIUS, radiusY: G::BUTTON_RADIUS };
                    ctx.DrawRoundedRectangle(&fr, self.brush(theme.focus), 2.0, None);
                }
                let shrink = 1.0 - (1.0 - G::PRESS_SCALE) * b.press;
                let icon = match b.key {
                    None => {
                        let side = (G::START_SQ * 2.0 + 1.0) * shrink;
                        let x = cx - side / 2.0;
                        let top = G::START_TOP + (G::START_SQ * 2.0 + 1.0 - side) / 2.0;
                        Some((&self.start, rect(x.round(), top, side, side)))
                    }
                    Some(key) => self.icons.get(key).and_then(|o| o.as_ref())
                        .or_else(|| self.fallback.as_ref().filter(|_| b.pinned)).map(|bmp| {
                        let side = G::ICON * shrink;
                        let top = G::ICON_TOP + (G::ICON - side) / 2.0;
                        (bmp, rect(cx - side / 2.0, top, side, side))
                    }),
                };
                if let Some((bmp, r)) = icon {
                    ctx.DrawBitmap(bmp, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                }
                if let Some(Some(bmp)) = b.overlay.map(|h| self.overlays.get(&h)) {
                    let o = super::taskband::OVERLAY;
                    let r = rect(cx + G::ICON / 2.0 - o + G::OVERLAY_OUT, G::ICON_TOP + G::ICON - o + G::OVERLAY_OUT, o, o);
                    ctx.DrawBitmap(bmp, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                }
                if let Some((p, t)) = b.progress {
                    self.draw_progress(theme, cx, p, t)?;
                } else if b.running {
                    let (w, c) = if b.flashing {
                        (G::ATTENTION_W, theme.attention_ind)
                    } else if b.active {
                        (G::ACTIVE_W, theme.active_ind)
                    } else {
                        (G::RUNNING_W, theme.running)
                    };
                    let ir = D2D1_ROUNDED_RECT { rect: rect(cx - w / 2.0, G::INDICATOR_Y, w, G::INDICATOR_H), radiusX: 1.5, radiusY: 1.5 };
                    ctx.FillRoundedRectangle(&ir, self.brush(c));
                }
            }
            self.draw_right(theme, right)?;
            let r = self.width - G::CLOCK_RIGHT;
            self.ensure_clock_cache(clock);
            let tb = self.brush(theme.text);
            if let Some(cache) = self.clock_cache.borrow().as_ref() {
                if let Some(l0) = &cache.layouts[0] {
                    ctx.DrawTextLayout(
                        Vector2 { X: r - 200.0, Y: G::LINE1_BASELINE - self.clock_baseline },
                        l0,
                        tb,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
                if let Some(l1) = &cache.layouts[1] {
                    ctx.DrawTextLayout(
                        Vector2 { X: r - 200.0, Y: G::LINE2_BASELINE - self.clock_baseline },
                        l1,
                        tb,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
        }
        s.end()
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

/// The Start logo: four squares of `sq` px, a 1 px gap, a diagonal gradient.
fn start_image(light: bool, sq: u32) -> shelldata::Image {
    let (a, b) = if light { ((120u8, 215u8, 250u8), (10u8, 128u8, 216u8)) } else { ((128, 224, 255), (14, 158, 255)) };
    let n = sq * 2 + 1;
    let mut bgra = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            if x == sq || y == sq {
                continue;
            }
            let t = (x + y) as f32 / (2 * (n - 1)) as f32;
            let m = |p: u8, q: u8| (p as f32 + (q as f32 - p as f32) * t).round() as u8;
            let i = ((y * n + x) * 4) as usize;
            bgra[i..i + 4].copy_from_slice(&[m(a.2, b.2), m(a.1, b.1), m(a.0, b.0), 255]);
        }
    }
    shelldata::Image { width: n, height: n, bgra }
}
