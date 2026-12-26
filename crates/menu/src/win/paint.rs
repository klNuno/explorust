//! Drawing one menu level: dark flyout colours, Segoe UI Variable text, Segoe Fluent Icons glyphs,
//! and the handler's bitmaps.

use crate::model::{Entry, Hit, Kind, Layout, metrics::*, top_glyph};
use render::text::{Align, Text};
use render::style::roles::Role;
use render::style::{self, Part};
use render::{Surface, rgba};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows_core::Result;
use windows_numerics::{Matrix3x2, Vector2};

pub struct Fonts {
    pub text: Text,
    label: IDWriteTextFormat,
    shortcut: IDWriteTextFormat,
    glyph: IDWriteTextFormat,
    chevron: IDWriteTextFormat,
}

fn centered(f: IDWriteTextFormat) -> Result<IDWriteTextFormat> {
    // SAFETY: setters on a format this thread made.
    unsafe { f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)? };
    Ok(f)
}

impl Fonts {
    pub fn new() -> Result<Self> {
        let text = Text::new()?;
        let ui = "Segoe UI Variable Text";
        let icons = "Segoe Fluent Icons";
        let label = centered(text.format(ui, 14.0, DWRITE_FONT_WEIGHT_NORMAL, Align::Leading)?)?;
        let shortcut = centered(text.format(ui, 12.0, DWRITE_FONT_WEIGHT_NORMAL, Align::Trailing)?)?;
        let glyph = centered(text.format(icons, 16.0, DWRITE_FONT_WEIGHT_NORMAL, Align::Center)?)?;
        let chevron = centered(text.format(icons, 12.0, DWRITE_FONT_WEIGHT_NORMAL, Align::Center)?)?;
        // SAFETY: trimming setter on our format.
        unsafe {
            let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
            let _ = label.SetTrimming(&trim, None);
        }
        Ok(Self { text, label, shortcut, glyph, chevron })
    }

    fn width(&self, format: &IDWriteTextFormat, s: &str) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        let w: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: a throwaway layout to measure the string.
        unsafe {
            let Ok(l) = self.text.factory.CreateTextLayout(&w, format, 4096.0, 64.0) else { return 0.0 };
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            m.widthIncludingTrailingWhitespace.ceil()
        }
    }

    /// Label and shortcut widths per entry, for `model::layout`.
    pub fn measure(&self, entries: &[Entry]) -> Vec<(f32, f32)> {
        entries
            .iter()
            .map(|e| match e.kind {
                Kind::Separator => (0.0, 0.0),
                _ => (self.width(&self.label, &e.label), self.width(&self.shortcut, &e.shortcut)),
            })
            .collect()
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

fn text(ctx: &ID2D1DeviceContext, s: &str, f: &IDWriteTextFormat, r: D2D_RECT_F, b: &ID2D1SolidColorBrush) {
    let w: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: drawing inside BeginDraw/EndDraw.
    unsafe { ctx.DrawText(&w, f, &r, b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL) };
}

/// A label with its access key underlined (`at`, UTF-16 units), as Windows draws keyboard cues.
fn underlined(ctx: &ID2D1DeviceContext, f: &Fonts, s: &str, at: u32, r: D2D_RECT_F, b: &ID2D1SolidColorBrush) {
    let w: Vec<u16> = s.encode_utf16().collect();
    let len = if char::decode_utf16(w.iter().copied().skip(at as usize)).next().and_then(|r| r.ok()).is_some_and(|c| c.len_utf16() == 2) { 2 } else { 1 };
    // SAFETY: a layout for this draw call, inside BeginDraw/EndDraw.
    unsafe {
        let layout = f.text.factory.CreateTextLayout(&w, &f.label, (r.right - r.left).max(0.0), (r.bottom - r.top).max(0.0));
        match layout {
            Ok(l) => {
                let _ = l.SetUnderline(true, DWRITE_TEXT_RANGE { startPosition: at, length: len });
                ctx.DrawTextLayout(Vector2 { X: r.left, Y: r.top }, &l, b, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            Err(_) => text(ctx, s, &f.label, r, b),
        }
    }
}

/// What one level shows.
pub struct View<'a> {
    pub entries: &'a [Entry],
    pub top: &'a [(String, u32)],
    pub layout: &'a Layout,
    pub hover: Option<Hit>,
    /// The row whose submenu is open, drawn highlighted.
    pub open: Option<usize>,
    pub pressed: bool,
    pub bitmaps: &'a [Option<ID2D1Bitmap1>],
    /// Access keys underlined.
    pub cues: bool,
}

pub fn draw(s: &Surface, f: &Fonts, v: &View, scale: f32) -> Result<()> {
    let ctx = &s.ctx;
    let white = s.brush(rgba(255, 255, 255, 1.0))?;
    let grey = s.brush(rgba(255, 255, 255, 0.36))?;
    let shortcut = s.brush(rgba(255, 255, 255, 0.6))?;
    // The menu's own settled plan: the tint over its acrylic or Mica, its solid colour without
    // transparency or when DWM refused it, OLED black, High Contrast's window colour.
    let plan = style::settled(s.hwnd, Part::Menus).1;
    // Already the role's colour (High Contrast's window colour): drawn as it is ([`crate::base`]).
    let fill = crate::base::fill(&plan).map(|c| s.resolved_brush(c)).transpose()?;
    // The hot row is the selection pair and separators the text, resolved from the menu's roles
    // and drawn as they are: the system pair in High Contrast, the menu's own colours otherwise.
    let roles = s.roles();
    let hover_fill = [1.0, 1.0, 1.0, if v.pressed { 0.04 } else { 0.065 }];
    let (hot_fill, hot_ink) = roles.selection(hover_fill, [1.0, 1.0, 1.0, 1.0]);
    let hover = s.resolved_brush(hot_fill)?;
    let hot_text = roles.contrast.then(|| s.resolved_brush(hot_ink)).transpose()?;
    let line = s.resolved_brush(roles.role_or(Role::Text, [1.0, 1.0, 1.0, 0.084]))?;
    s.begin();
    // SAFETY: drawing calls between begin and end on this thread's device context.
    unsafe {
        ctx.SetTransform(&Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: 0.0, M32: 0.0 });
        let l = v.layout;
        if let Some(fill) = &fill {
            let bounds = D2D1_ROUNDED_RECT {
                rect: rect(0.0, 0.0, l.width, l.height),
                radiusX: CORNER_RADIUS,
                radiusY: CORNER_RADIUS,
            };
            ctx.FillRoundedRectangle(&bounds, fill);
        }
        for (i, ((verb, _), &(x, y, w, h))) in v.top.iter().zip(&l.top).enumerate() {
            let hot = v.hover == Some(Hit::Top(i));
            if hot {
                ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(x, y, w, h), radiusX: RADIUS, radiusY: RADIUS }, &hover);
            }
            let glyph = hot_text.as_ref().filter(|_| hot).unwrap_or(&white);
            text(ctx, &top_glyph(verb).to_string(), &f.glyph, rect(x, y, w, h), glyph);
        }
        if !l.top.is_empty() {
            let y = l.rows.first().map(|r| r.0).unwrap_or(l.height) - (SEP_H - 4.0) / 2.0 - 0.5;
            ctx.DrawLine(Vector2 { X: 0.0, Y: y }, Vector2 { X: l.width, Y: y }, &line, 1.0, None);
        }
        for (i, (e, &(y, h))) in v.entries.iter().zip(&l.rows).enumerate() {
            if e.kind == Kind::Separator {
                let ly = y + (h / 2.0).floor() + 0.5;
                ctx.DrawLine(Vector2 { X: 0.0, Y: ly }, Vector2 { X: l.width, Y: ly }, &line, 1.0, None);
                continue;
            }
            let on_pin = v.hover == Some(Hit::Pin(i));
            let hot = e.enabled && (v.hover == Some(Hit::Row(i)) || on_pin || v.open == Some(i));
            if hot {
                let r = rect(INSET, y + 2.0, l.width - 2.0 * INSET, h - 4.0);
                ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: RADIUS, radiusY: RADIUS }, &hover);
            }
            let hot_text = hot_text.as_ref().filter(|_| hot);
            let brush = hot_text.unwrap_or(if e.enabled { &white } else { &grey });
            let cols = l.columns;
            let icon = rect(cols.icon, y + (h - ICON) / 2.0, ICON, ICON);
            let mark = rect(cols.mark, y + (h - ICON) / 2.0, ICON, ICON);
            if e.checked {
                let g = if e.radio { '\u{E915}' } else { '\u{E73E}' };
                text(ctx, &g.to_string(), &f.glyph, mark, brush);
            }
            if e.checked && cols.mark == cols.icon {
                // The mark is there instead.
            } else if let Some(Some(b)) = v.bitmaps.get(i) {
                let op = if e.enabled { 1.0 } else { 0.4 };
                ctx.DrawBitmap(b, Some(&icon), op, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            } else if let Some(g) = icon_glyph(e) {
                text(ctx, &g.to_string(), &f.glyph, icon, brush);
            }
            let right = l.width
                - match (e.kind, e.pin) {
                    (Kind::Submenu, _) => RIGHT + CHEVRON_W,
                    (_, Some(_)) => INSET + PIN_W,
                    _ => RIGHT,
                };
            if let Some(pinned) = e.pin.filter(|_| hot) {
                let button = rect(l.width - INSET - PIN_W, y + 2.0, PIN_W, h - 4.0);
                if on_pin {
                    ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: button, radiusX: RADIUS, radiusY: RADIUS }, &hover);
                }
                text(ctx, if pinned { "\u{E77A}" } else { "\u{E718}" }, &f.chevron, button, brush);
            }
            let label = rect(cols.text, y, (right - cols.text).max(0.0), h - 1.0);
            match e.mnemonic_at.filter(|_| v.cues) {
                Some(at) => underlined(ctx, f, &e.label, at, label, brush),
                None => text(ctx, &e.label, &f.label, label, brush),
            }
            if !e.shortcut.is_empty() {
                text(ctx, &e.shortcut, &f.shortcut, rect(cols.text, y, right - cols.text, h - 1.0), hot_text.unwrap_or(&shortcut));
            }
            if e.kind == Kind::Submenu {
                text(ctx, "\u{E76C}", &f.chevron, rect(l.width - RIGHT - 16.0, y, 16.0, h), brush);
            }
        }
    }
    s.end()
}

fn icon_glyph(e: &Entry) -> Option<char> {
    if e.kind == Kind::More {
        return Some('\u{E8A7}');
    }
    e.glyph.or_else(|| crate::model::glyph(&e.verb))
}
