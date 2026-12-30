//! What Start draws with: Direct2D on the composition swap chain of `render`, DirectWrite text and
//! Segoe Fluent Icons glyphs, in the window's own colours.

use crate::layout::{self as L, Rect};
use render::kit::{DISPLAY_FONT, ICON_FONT, Rgba, TEXT, UI_FONT};
use render::text::{self, Align, Text};
use render::{Surface, style};
use std::cell::Cell;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_GRADIENT_STOP, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
    D2D1_COLOR_SPACE_SRGB, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, ID2D1Bitmap1, ID2D1Brush, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_WRAP, IDWriteTextFormat,
};
use windows_core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

/// How far from its edges a scrolled list fades.
const FADE: f32 = 22.0;

pub(super) struct Fonts {
    /// A card's name, centred on up to two lines.
    pub label: IDWriteTextFormat,
    pub row: IDWriteTextFormat,
    pub small: IDWriteTextFormat,
    /// A path at the right of a row: cut in its middle, so its last folder stays.
    pub path: IDWriteTextFormat,
    pub heading: IDWriteTextFormat,
    /// The best match's name.
    pub title: IDWriteTextFormat,
    pub letter: IDWriteTextFormat,
    /// A letter of the picker.
    pub pick: IDWriteTextFormat,
    pub initial: IDWriteTextFormat,
    pub search: IDWriteTextFormat,
    pub glyph: IDWriteTextFormat,
    pub glyph_small: IDWriteTextFormat,
    pub glyph_big: IDWriteTextFormat,
}

pub(super) struct Paint {
    pub surface: Surface,
    pub text: Text,
    pub fonts: Fonts,
    /// DIPs to pixels, for the frame being drawn.
    scale: Cell<f32>,
    /// Drawing on the highlight: High Contrast has its own text colour there.
    lit: Cell<bool>,
    brush: ID2D1SolidColorBrush,
    base: ID2D1Brush,
}

pub(super) fn rect(b: &Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: b.x, top: b.y, right: b.right(), bottom: b.bottom() }
}

pub(super) const fn white(alpha: f32) -> Rgba {
    [1.0, 1.0, 1.0, alpha]
}

impl Fonts {
    fn new(text: &Text) -> Result<Self> {
        const NORMAL: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_NORMAL;
        const BOLD: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_SEMI_BOLD;
        let icon = |size| text.format(ICON_FONT, size, NORMAL, Align::Center);
        let label = trimmed(text, text.format(UI_FONT, 13.0, NORMAL, Align::Center)?, None)?;
        // SAFETY: sets how our own format wraps.
        unsafe {
            label.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            label.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        }
        Ok(Self {
            label,
            row: trimmed(text, text.format(UI_FONT, 14.0, NORMAL, Align::Leading)?, None)?,
            small: trimmed(text, text.format(UI_FONT, 12.0, NORMAL, Align::Leading)?, None)?,
            path: trimmed(text, text.format(UI_FONT, 12.0, NORMAL, Align::Trailing)?, Some('\\'))?,
            heading: text.format(UI_FONT, 12.0, BOLD, Align::Leading)?,
            title: trimmed(text, text.format(DISPLAY_FONT, 20.0, BOLD, Align::Leading)?, None)?,
            letter: text.format(DISPLAY_FONT, 20.0, BOLD, Align::Center)?,
            pick: text.format(DISPLAY_FONT, 28.0, BOLD, Align::Center)?,
            initial: text.format(UI_FONT, 13.0, BOLD, Align::Center)?,
            search: text.format(UI_FONT, 20.0, NORMAL, Align::Leading)?,
            glyph: icon(20.0)?,
            glyph_small: icon(16.0)?,
            glyph_big: icon(32.0)?,
        })
    }
}

/// Ends a text that is too long with an ellipsis, or keeps what follows its last `delimiter`.
fn trimmed(text: &Text, f: IDWriteTextFormat, delimiter: Option<char>) -> Result<IDWriteTextFormat> {
    let trimming = DWRITE_TRIMMING {
        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
        delimiter: delimiter.map_or(0, u32::from),
        delimiterCount: delimiter.is_some() as u32,
    };
    // SAFETY: sets the trimming of a format we own.
    unsafe {
        let sign = text.factory.CreateEllipsisTrimmingSign(&f)?;
        f.SetTrimming(&trimming, &sign)?;
    }
    Ok(f)
}

impl Paint {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let surface = Surface::with_buffers(hwnd, 1, 1, 3)?;
        let text = Text::new()?;
        let fonts = Fonts::new(&text)?;
        let brush = surface.brush(style::color(TEXT))?;
        let base = brush.cast()?;
        Ok(Self { surface, text, fonts, scale: Cell::new(1.0), lit: Cell::new(false), brush, base })
    }

    pub fn begin(&self, scale: f32) {
        self.scale.set(scale);
        self.surface.begin();
        self.surface.paint_base(style::Part::Start);
        self.offset(0.0);
    }

    /// Draws what follows `dy` DIPs lower.
    pub fn offset(&self, dy: f32) {
        let scale = self.scale.get();
        // SAFETY: inside BeginDraw.
        unsafe { self.surface.ctx.SetTransform(&(Matrix3x2::translation(0.0, dy) * Matrix3x2::scale(scale, scale))) };
    }

    pub fn contrast(&self) -> bool {
        self.surface.roles().contrast
    }

    /// Draws an item, on the highlight when `lit`.
    pub fn on_highlight(&self, lit: bool, item: impl FnOnce()) {
        self.lit.set(lit);
        item();
        self.lit.set(false);
    }

    /// The brush in a recipe colour, or High Contrast's colour for it while that is on.
    pub fn color(&self, c: Rgba) -> &ID2D1Brush {
        let roles = self.surface.roles();
        let c = if self.lit.get() && roles.contrast { roles.selection_text } else { roles.ink(c) };
        // SAFETY: recolours our own brush.
        unsafe { self.brush.SetColor(&style::color(c)) };
        &self.base
    }

    pub fn fill(&self, b: &Rect, radius: f32, c: Rgba) {
        let shape = D2D1_ROUNDED_RECT { rect: rect(b), radiusX: radius, radiusY: radius };
        // SAFETY: inside BeginDraw.
        unsafe { self.surface.ctx.FillRoundedRectangle(&shape, self.color(c)) };
    }

    /// A one-DIP line just inside `b`.
    pub fn stroke(&self, b: &Rect, radius: f32, c: Rgba) {
        let inside = Rect::new(b.x + 0.5, b.y + 0.5, b.w - 1.0, b.h - 1.0);
        let shape = D2D1_ROUNDED_RECT { rect: rect(&inside), radiusX: radius, radiusY: radius };
        // SAFETY: inside BeginDraw.
        unsafe { self.surface.ctx.DrawRoundedRectangle(&shape, self.color(c), 1.0, None) };
    }

    /// A faint fill, which High Contrast shows as an outline.
    pub fn plate(&self, b: &Rect, radius: f32, c: Rgba) {
        if self.contrast() {
            self.stroke(b, radius, TEXT);
        } else {
            self.fill(b, radius, c);
        }
    }

    /// The brush in an already-resolved colour (never recoloured for High Contrast again).
    pub fn raw_color(&self, c: Rgba) -> &ID2D1Brush {
        // SAFETY: recolours our own brush.
        unsafe { self.brush.SetColor(&style::color(c)) };
        &self.base
    }

    /// The highlight, in High Contrast's selection colour while that is on.
    pub fn highlight(&self, b: &Rect, radius: f32, accent: Rgba, opacity: f32) {
        let [r, g, b_, a] = self.surface.roles().selection(accent, TEXT).0;
        let shape = D2D1_ROUNDED_RECT { rect: rect(b), radiusX: radius, radiusY: radius };
        // SAFETY: inside BeginDraw.
        unsafe { self.surface.ctx.FillRoundedRectangle(&shape, self.raw_color([r, g, b_, a * opacity])) };
    }

    pub fn dot(&self, x: f32, y: f32, radius: (f32, f32), c: Rgba) {
        let shape = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F { left: x - radius.0, top: y - radius.1, right: x + radius.0, bottom: y + radius.1 },
            radiusX: radius.0,
            radiusY: radius.0,
        };
        // SAFETY: inside BeginDraw.
        unsafe { self.surface.ctx.FillRoundedRectangle(&shape, self.color(c)) };
    }

    pub fn disc(&self, x: f32, y: f32, radius: f32, c: Rgba) {
        let shape = D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: radius, radiusY: radius };
        // SAFETY: inside BeginDraw.
        unsafe { self.surface.ctx.FillEllipse(&shape, self.color(c)) };
    }

    pub fn write(&self, f: &IDWriteTextFormat, s: &str, x0: f32, x1: f32, baseline: f32, c: Rgba) {
        let brush = self.color(c).clone();
        text::draw(&self.surface.ctx, &self.text, f, s, x0, x1.max(x0), baseline, &brush, false);
    }

    /// An icon font glyph of `size` centred on a point.
    pub fn glyph(&self, f: &IDWriteTextFormat, glyph: &str, x: f32, y: f32, size: f32, c: Rgba) {
        self.write(f, glyph, x - size, x + size, y + size / 2.0, c);
    }

    /// A card's name, on one line or two around `middle`.
    pub fn label(&self, s: &str, x: f32, w: f32, middle: f32) {
        const H: f32 = 36.0;
        let utf16: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: a layout drawn inside BeginDraw.
        unsafe {
            let Ok(layout) = self.text.factory.CreateTextLayout(&utf16, &self.fonts.label, w, H) else { return };
            let origin = Vector2 { X: x, Y: middle - H / 2.0 };
            self.surface.ctx.DrawTextLayout(origin, &layout, self.color(TEXT), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    /// Width of `s` on one line.
    pub fn width(&self, f: &IDWriteTextFormat, s: &str) -> f32 {
        let utf16: Vec<u16> = s.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: a throwaway layout to measure the string.
        unsafe {
            let Ok(layout) = self.text.factory.CreateTextLayout(&utf16, f, 4096.0, 64.0) else { return 0.0 };
            let _ = layout.GetMetrics(&mut metrics);
        }
        metrics.widthIncludingTrailingWhitespace
    }

    /// `icon` centred on a point. At a size it was loaded in it lands on whole pixels, so it is
    /// drawn as it is.
    pub fn icon(&self, icon: &ID2D1Bitmap1, x: f32, y: f32, size: f32) {
        let scale = self.scale.get();
        // SAFETY: reads the size of our bitmap.
        let own = unsafe { icon.GetPixelSize() }.width as f32;
        let snap = |v: f32| if (size * scale).round() == own { (v * scale).round() / scale } else { v };
        let (left, top) = (snap(x - size / 2.0), snap(y - size / 2.0));
        let size = if (size * scale).round() == own { own / scale } else { size };
        let to = D2D_RECT_F { left, top, right: left + size, bottom: top + size };
        // SAFETY: inside BeginDraw.
        unsafe { self.surface.ctx.DrawBitmap(icon, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };
    }

    /// Draws `content` cut at `area`'s top and bottom, where it fades by `above` and `below` (0 to
    /// 1: how much of it goes on past that edge).
    pub fn faded(&self, area: &Rect, above: f32, below: f32, opacity: f32, content: impl FnOnce()) {
        let ctx = &self.surface.ctx;
        let bounds = Rect::new(0.0, area.y, L::W, area.h);
        // Fast path: when nothing is scrolled past an edge and the page is opaque, a clip avoids
        // allocating a gradient brush and an offscreen D2D layer on every search keystroke.
        if above <= 0.0 && below <= 0.0 && opacity >= 1.0 {
            let clip = rect(&bounds);
            // SAFETY: balanced clip inside BeginDraw.
            unsafe {
                ctx.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
                content();
                ctx.PopAxisAlignedClip();
            }
            return;
        }
        let edge = FADE / area.h;
        let stop = |position, alpha| D2D1_GRADIENT_STOP { position, color: style::color(white(alpha)) };
        let stops = [stop(0.0, 1.0 - above), stop(edge, 1.0), stop(1.0 - edge, 1.0), stop(1.0, 1.0 - below)];
        let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { X: 0.0, Y: area.y },
            endPoint: Vector2 { X: 0.0, Y: area.bottom() },
        };
        // SAFETY: a layer pushed and popped around `content`, inside BeginDraw.
        unsafe {
            let mask = ctx
                .CreateGradientStopCollection(
                    &stops,
                    D2D1_COLOR_SPACE_SRGB,
                    D2D1_COLOR_SPACE_SRGB,
                    D2D1_BUFFER_PRECISION_8BPC_UNORM,
                    D2D1_EXTEND_MODE_CLAMP,
                    D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
                )
                .and_then(|stops| ctx.CreateLinearGradientBrush(&line, None, &stops))
                .and_then(|brush| brush.cast::<ID2D1Brush>());
            let layer = D2D1_LAYER_PARAMETERS1 {
                contentBounds: rect(&bounds),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_ALIASED,
                maskTransform: Matrix3x2::identity(),
                opacity,
                opacityBrush: std::mem::ManuallyDrop::new(mask.ok()),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                ..Default::default()
            };
            ctx.PushLayer(&layer, None);
            content();
            ctx.PopLayer();
            drop(std::mem::ManuallyDrop::into_inner(layer.opacityBrush));
        }
    }
}
