//! Drawing the panel with Direct2D on `render`'s composition surface, in DIPs: tile hover fill,
//! app icon, title in Segoe UI Variable, the close glyph of Segoe Fluent Icons and the selection
//! ring. The DWM thumbnails are composed by DWM over the transparent thumbnail boxes.

use crate::layout::{self as L, Layout, Rect};
use crate::windows_list::Entry;
use render::text::{Align, Text};
use render::{Surface, rgba};
use shelldata::Image;
use std::collections::HashMap;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT, ID2D1Bitmap1,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, IDWriteTextFormat,
    IDWriteTextLayout,
};
use windows_core::Result;
use windows_numerics::{Matrix3x2, Vector2};

const UI: &str = "Segoe UI Variable Text";
const CLOSE_GLYPH: &str = "\u{E8BB}";

/// What one frame shows.
pub struct View<'a> {
    pub scale: f32,
    pub layout: &'a Layout,
    pub entries: &'a [Entry],
    pub icons: &'a HashMap<String, Option<Image>>,
    pub sel: usize,
    pub ring: Rect,
    pub hover: Option<usize>,
    pub hover_close: bool,
}

pub struct Scene {
    surface: Surface,
    text: Text,
    title: IDWriteTextFormat,
    title_baseline: f32,
    close_layout: IDWriteTextLayout,
    close_baseline: f32,
    white: ID2D1SolidColorBrush,
    fill: ID2D1SolidColorBrush,
    red: ID2D1SolidColorBrush,
    bitmaps: HashMap<String, ID2D1Bitmap1>,
    title_layouts: Vec<(String, u32, IDWriteTextLayout)>,
}

fn d2d(r: &Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }
}

fn rounded(r: &Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: d2d(r), radiusX: radius, radiusY: radius }
}

impl Scene {
    pub fn new(hwnd: HWND, w_px: u32, h_px: u32) -> Result<Self> {
        let surface = Surface::with_buffers(hwnd, w_px, h_px, 3)?;
        let text = Text::new()?;
        let title = text.format(UI, 12.0, DWRITE_FONT_WEIGHT_NORMAL, Align::Leading)?;
        // SAFETY: character trimming with an ellipsis on a format we own.
        unsafe {
            let sign = text.factory.CreateEllipsisTrimmingSign(&title)?;
            let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            title.SetTrimming(&t, &sign)?;
        }
        let glyph = text.format("Segoe Fluent Icons", 10.0, DWRITE_FONT_WEIGHT_NORMAL, Align::Center)?;
        let title_baseline = text.baseline(&title);
        let close_baseline = text.baseline(&glyph);
        let close_w = L::CLOSE;
        let wide_close: Vec<u16> = CLOSE_GLYPH.encode_utf16().collect();
        // SAFETY: creates a reusable single-glyph text layout from our own DirectWrite factory.
        let close_layout = unsafe { text.factory.CreateTextLayout(&wide_close, &glyph, close_w, L::CLOSE)? };
        // Each frame gives them their colour.
        let white = surface.brush(rgba(255, 255, 255, 1.0))?;
        let fill = surface.brush(rgba(255, 255, 255, 1.0))?;
        let red = surface.brush(rgba(255, 255, 255, 1.0))?;
        Ok(Self {
            surface,
            text,
            title,
            title_baseline,
            close_layout,
            close_baseline,
            white,
            fill,
            red,
            bitmaps: HashMap::new(),
            title_layouts: Vec::new(),
        })
    }

    pub fn resize(&self, w_px: u32, h_px: u32) -> Result<()> {
        self.surface.resize(w_px, h_px)
    }

    pub fn keep_icons(&mut self, icons: &HashMap<String, Option<Image>>) {
        self.bitmaps.retain(|key, _| icons.contains_key(key));
    }

    pub fn clear_titles(&mut self) {
        self.title_layouts.clear();
    }

    fn ensure_bitmap(&mut self, key: &str, icons: &HashMap<String, Option<Image>>) {
        if self.bitmaps.contains_key(key) {
            return;
        }
        let Some(img) = icons.get(key).and_then(Option::as_ref) else { return };
        if let Ok(b) = self.surface.bitmap(img.width, img.height, &img.to_premultiplied_bgra()) {
            self.bitmaps.insert(key.to_string(), b);
        }
    }

    fn title_layout(&self, text: &str, w_key: u32) -> Option<&IDWriteTextLayout> {
        self.title_layouts.iter().find(|(t, w, _)| *w == w_key && t == text).map(|(_, _, l)| l)
    }

    fn ensure_title_layout(&mut self, text: &str, width: f32) {
        let w_key = (width.max(1.0) * 10.0).round() as u32;
        if self.title_layout(text, w_key).is_some() {
            return;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: creates a DirectWrite layout from our own factory and format.
        if let Ok(layout) = unsafe { self.text.factory.CreateTextLayout(&wide, &self.title, width.max(1.0), 32.0) } {
            self.title_layouts.push((text.to_owned(), w_key, layout));
        }
    }

    pub fn draw(&mut self, v: &View) -> Result<()> {
        for (i, t) in v.layout.tiles.iter().enumerate() {
            if let Some(entry) = v.entries.get(i) {
                self.ensure_bitmap(&entry.key, v.icons);
                let tr = t.title();
                if !entry.title.is_empty() {
                    self.ensure_title_layout(&entry.title, (tr.right() - tr.x).max(1.0));
                }
            }
        }
        let ctx = self.surface.ctx.clone();
        self.surface.begin();
        self.surface.paint_base(render::style::Part::Switcher);
        let roles = self.surface.roles();
        // SAFETY: drawing calls between BeginDraw and EndDraw on our device context.
        unsafe {
            for (brush, color) in [
                (&self.white, rgba(255, 255, 255, 1.0)),
                (&self.fill, rgba(255, 255, 255, 0.0605)),
                (&self.red, rgba(0xC4, 0x2B, 0x1C, 1.0)),
            ] {
                brush.SetColor(&render::style::roles_ink(&roles, color));
            }
            ctx.SetTransform(&Matrix3x2::scale(v.scale, v.scale));
            for (i, t) in v.layout.tiles.iter().enumerate() {
                let hovered = v.hover == Some(i);
                if hovered || i == v.sel {
                    ctx.FillRoundedRectangle(&rounded(&t.rect, L::RADIUS), &self.fill);
                }
                if let Some(entry) = v.entries.get(i) {
                    if let Some(b) = self.bitmaps.get(&entry.key) {
                        ctx.DrawBitmap(b, Some(&d2d(&t.icon())), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                    }
                    if !entry.title.is_empty() {
                        let tr = t.title();
                        let w_key = ((tr.right() - tr.x).max(1.0) * 10.0).round() as u32;
                        if let Some(layout) = self.title_layout(&entry.title, w_key) {
                            ctx.DrawTextLayout(
                                Vector2 { X: tr.x, Y: tr.y + 20.0 - self.title_baseline },
                                layout,
                                &self.white,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            );
                        }
                    }
                }
                if hovered || i == v.sel {
                    let c = t.close();
                    if hovered && v.hover_close {
                        ctx.FillRoundedRectangle(&rounded(&c, 4.0), &self.red);
                    }
                    ctx.DrawTextLayout(
                        Vector2 { X: c.x, Y: c.y + 19.0 - self.close_baseline },
                        &self.close_layout,
                        &self.white,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
            if !v.layout.tiles.is_empty() {
                let half = L::RING / 2.0;
                let r = Rect::new(v.ring.x + half, v.ring.y + half, v.ring.w - L::RING, v.ring.h - L::RING);
                ctx.DrawRoundedRectangle(&rounded(&r, L::RADIUS - half), &self.white, L::RING, None);
            }
            ctx.SetTransform(&Matrix3x2::identity());
        }
        self.surface.end()
    }
}
