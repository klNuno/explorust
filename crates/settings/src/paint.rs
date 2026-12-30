//! The canvas of the window: Direct2D over the blur Windows draws behind it. Everything it needs is
//! made once; a frame only moves brushes.

use crate::pictures::Wallpaper;
use render::Surface;
use render::kit::{self, Rgba};
use render::style::color;
use render::text::{Align, Text};
use settings::blur::Picture;
use settings::canvas::{Canvas, Font, Image, Wall};
use settings::glass;
use settings::layout::{self, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_GRADIENT_STOP};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows_core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

const FONTS: usize = 9;

/// A picture as a brush, so that any shape can be filled with its part of the desktop.
struct Fill {
    brush: ID2D1BitmapBrush1,
    size: (u32, u32),
}

/// The two colours of a gradient, exact to a 255th: what a brush was made for.
type Ramp = [u8; 8];

pub struct Paint {
    pub surface: Surface,
    text: Text,
    fonts: [IDWriteTextFormat; FONTS],
    ink: ID2D1SolidColorBrush,
    /// The gradients drawn so far, looked through. A fade asks for many: they are dropped when there
    /// are too many.
    ramps: RefCell<Vec<(Ramp, ID2D1LinearGradientBrush)>>,
    shadow: ID2D1Bitmap1,
    logo: Option<ID2D1Bitmap1>,
    walls: Option<[Fill; 3]>,
    icons: Vec<ID2D1Bitmap1>,
    /// The masks of the layers open now.
    masks: RefCell<Vec<Option<ID2D1Geometry>>>,
    /// Measured widths, by text.
    widths: RefCell<HashMap<(String, Font), f32>>,
}

fn d2d(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }
}

fn rounded(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: d2d(r), radiusX: radius, radiusY: radius }
}

impl Paint {
    pub fn new(surface: Surface, exe: &str) -> Result<Self> {
        let text = Text::new()?;
        let format = |font: Font| -> Result<IDWriteTextFormat> {
            let (normal, semi) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD);
            let (family, size, weight, align) = match font {
                Font::Body => (kit::UI_FONT, 14.0, normal, Align::Leading),
                Font::Middle => (kit::UI_FONT, 14.0, normal, Align::Center),
                Font::Trailing => (kit::UI_FONT, 14.0, normal, Align::Trailing),
                Font::Small => (kit::UI_FONT, 12.0, normal, Align::Leading),
                Font::Strong => (kit::UI_FONT, 14.0, semi, Align::Leading),
                Font::Title => (kit::DISPLAY_FONT, 22.0, semi, Align::Leading),
                Font::Glyph => (kit::ICON_FONT, 16.0, normal, Align::Center),
                Font::Chrome => (kit::ICON_FONT, 10.0, normal, Align::Center),
                Font::Key => (kit::DISPLAY_FONT, 20.0, semi, Align::Center),
            };
            let f = text.format(family, size, weight, align)?;
            // SAFETY: a format this function just made.
            unsafe { f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)? };
            Ok(f)
        };
        let fonts = [
            format(Font::Body)?, format(Font::Middle)?, format(Font::Trailing)?, format(Font::Small)?, format(Font::Strong)?,
            format(Font::Title)?, format(Font::Glyph)?, format(Font::Chrome)?, format(Font::Key)?,
        ];
        let logo = shelldata::icons::icon_for_path(exe, 96)
            .and_then(|i| surface.bitmap(i.width, i.height, &i.to_premultiplied_bgra()).ok());
        let shadow = glass::shadow();
        Ok(Self {
            fonts,
            ink: surface.brush(color(kit::TEXT))?,
            ramps: RefCell::default(),
            shadow: surface.bitmap(shadow.width, shadow.height, &shadow.bgra)?,
            logo,
            walls: None,
            icons: Vec::new(),
            masks: RefCell::default(),
            widths: RefCell::default(),
            surface,
            text,
        })
    }

    /// The wallpaper was read. True the first time.
    pub fn set_wallpaper(&mut self, w: &Wallpaper) -> bool {
        let fill = |p: &Picture| -> Result<Fill> {
            let bitmap = self.surface.bitmap(p.width, p.height, &p.bgra)?;
            let how = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_INTERPOLATION_MODE_CUBIC,
            };
            // SAFETY: a brush on the surface's own context, from a bitmap of the same context.
            let brush = unsafe { self.surface.ctx.CreateBitmapBrush(&bitmap, Some(&how), None)? };
            Ok(Fill { brush, size: (p.width, p.height) })
        };
        let first = self.walls.is_none();
        if let (Ok(sharp), Ok(blurred), Ok(hue)) = (fill(&w.sharp), fill(&w.blurred), fill(&w.hue)) {
            self.walls = Some([sharp, blurred, hue]);
        }
        first && self.walls.is_some()
    }

    pub fn set_icons(&mut self, icons: &[shelldata::Image]) {
        self.icons = icons.iter().filter_map(|i| self.surface.bitmap(i.width, i.height, &i.to_premultiplied_bgra()).ok()).collect();
    }

    fn font(&self, font: Font) -> &IDWriteTextFormat {
        &self.fonts[match font {
            Font::Body => 0,
            Font::Middle => 1,
            Font::Trailing => 2,
            Font::Small => 3,
            Font::Strong => 4,
            Font::Title => 5,
            Font::Glyph => 6,
            Font::Chrome => 7,
            Font::Key => 8,
        }]
    }

    /// A brush from `top` to `bottom` over the height of `r`.
    fn ramp(&self, r: Rect, top: Rgba, bottom: Rgba) -> Option<ID2D1LinearGradientBrush> {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let mut key = [0; 8];
        for (at, v) in key.iter_mut().zip(top.into_iter().chain(bottom)) {
            *at = byte(v);
        }
        let mut ramps = self.ramps.borrow_mut();
        if ramps.len() > 96 {
            ramps.clear();
        }
        let brush = match ramps.iter().find(|(k, _)| *k == key) {
            Some((_, brush)) => brush.clone(),
            None => {
                let stop = |position: f32, i: usize| {
                    let c = [0, 1, 2, 3].map(|n| f32::from(key[i + n]) / 255.0);
                    D2D1_GRADIENT_STOP { position, color: color(c) }
                };
                let ctx: &ID2D1RenderTarget = &self.surface.ctx;
                let ends = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES::default();
                // SAFETY: two stops, copied by the call; the brush keeps its own reference.
                let made = unsafe {
                    ctx.CreateGradientStopCollection(&[stop(0.0, 0), stop(1.0, 4)], D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                        .and_then(|stops| ctx.CreateLinearGradientBrush(&ends, None, &stops))
                };
                let brush = made.ok()?;
                ramps.push((key, brush.clone()));
                brush
            }
        };
        // SAFETY: moves this brush, between two strokes.
        unsafe {
            brush.SetStartPoint(Vector2 { X: r.x, Y: r.y });
            brush.SetEndPoint(Vector2 { X: r.x, Y: r.bottom() });
        }
        Some(brush)
    }

    fn picture(&self, bitmap: &ID2D1Bitmap1, r: Rect, from: Option<Rect>, how: D2D1_INTERPOLATION_MODE) {
        let from = from.map(d2d);
        // SAFETY: drawing on the surface's own context, between begin and end.
        unsafe { self.surface.ctx.DrawBitmap(bitmap, Some(&d2d(r)), 1.0, how, from.as_ref().map(std::ptr::from_ref), None) };
    }
}

impl Canvas for Paint {
    fn fill(&self, r: Rect, radius: f32, c: Rgba) {
        if c[3] <= 0.0 {
            return;
        }
        // SAFETY: as `picture`.
        unsafe {
            self.ink.SetColor(&color(c));
            if radius > 0.0 {
                self.surface.ctx.FillRoundedRectangle(&rounded(r, radius), &self.ink);
            } else {
                self.surface.ctx.FillRectangle(&d2d(r), &self.ink);
            }
        }
    }

    fn gradient(&self, r: Rect, radius: f32, top: Rgba, bottom: Rgba) {
        if top[3].max(bottom[3]) <= 0.0 {
            return;
        }
        if let Some(brush) = self.ramp(r, top, bottom) {
            // SAFETY: as `picture`.
            unsafe { self.surface.ctx.FillRoundedRectangle(&rounded(r, radius), &brush) };
        }
    }

    fn edge(&self, r: Rect, radius: f32, width: f32, top: Rgba, bottom: Rgba) {
        if top[3].max(bottom[3]) <= 0.0 {
            return;
        }
        let shape = rounded(r.inset(width / 2.0), radius - width / 2.0);
        // SAFETY: as `picture`.
        unsafe {
            if top == bottom {
                self.ink.SetColor(&color(top));
                self.surface.ctx.DrawRoundedRectangle(&shape, &self.ink, width, None);
            } else if let Some(brush) = self.ramp(r, top, bottom) {
                self.surface.ctx.DrawRoundedRectangle(&shape, &brush, width, None);
            }
        }
    }

    fn shadow(&self, r: Rect) {
        let out = r.inset(-glass::SPREAD);
        let full = (2 * glass::CORNER + 1) as f32;
        // On a small pane the corners meet in its middle, which is clear.
        let c = (glass::CORNER as f32).min(out.w / 2.0).min(out.h / 2.0).floor();
        let (xs, ys) = ([0.0, c, out.w - c, out.w], [0.0, c, out.h - c, out.h]);
        let from = [(0.0, c), (glass::CORNER as f32, 1.0), (full - c, c)];
        for (row, &(v, vh)) in from.iter().enumerate() {
            for (col, &(u, uw)) in from.iter().enumerate() {
                let to = Rect::new(out.x + xs[col], out.y + ys[row], xs[col + 1] - xs[col], ys[row + 1] - ys[row]);
                if (row, col) != (1, 1) && to.w > 0.0 && to.h > 0.0 {
                    self.picture(&self.shadow, to, Some(Rect::new(u, v, uw, vh)), D2D1_INTERPOLATION_MODE_LINEAR);
                }
            }
        }
    }

    fn label(&self, text: &str, font: Font, r: Rect, c: Rgba) {
        let text: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: as `picture`.
        unsafe {
            self.ink.SetColor(&color(c));
            self.surface.ctx.DrawText(&text, self.font(font), &d2d(r), &self.ink, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    fn width(&self, text: &str, font: Font) -> f32 {
        let key = (text.to_string(), font);
        if let Some(&w) = self.widths.borrow().get(&key) {
            return w;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: a throwaway layout to measure the string.
        let w = unsafe {
            self.text.factory.CreateTextLayout(&wide, self.font(font), 4096.0, 64.0).map_or(0.0, |l| {
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = l.GetMetrics(&mut m);
                m.widthIncludingTrailingWhitespace
            })
        };
        self.widths.borrow_mut().insert(key, w);
        w
    }

    fn image(&self, image: Image, r: Rect) -> bool {
        let bitmap = match image {
            Image::Logo => self.logo.as_ref(),
            Image::App(i) => self.icons.get(i),
        };
        if let Some(bitmap) = bitmap {
            self.picture(bitmap, r, None, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC);
        }
        bitmap.is_some()
    }

    fn icons(&self) -> usize {
        self.icons.len()
    }

    fn wall(&self, wall: Wall, r: Rect, radius: f32, area: Rect, opacity: f32) -> bool {
        let Some(walls) = &self.walls else { return false };
        let fill = &walls[wall as usize];
        let (k, x, y) = layout::cover(fill.size, area);
        // SAFETY: a brush of the surface's own context, between begin and end.
        unsafe {
            fill.brush.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: x, M32: y });
            fill.brush.SetOpacity(opacity);
            self.surface.ctx.FillRoundedRectangle(&rounded(r, radius), &fill.brush);
        }
        true
    }

    fn push(&self, shape: Rect, radius: f32, opacity: f32) {
        // SAFETY: the mask outlives the layer: `pop` takes it back after PopLayer.
        unsafe {
            let mask = self.surface.factory.CreateRoundedRectangleGeometry(&rounded(shape, radius)).and_then(|g| g.cast::<ID2D1Geometry>()).ok();
            let layer = D2D1_LAYER_PARAMETERS1 {
                contentBounds: d2d(shape),
                geometricMask: std::mem::ManuallyDrop::new(mask.clone()),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity,
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                ..Default::default()
            };
            self.surface.ctx.PushLayer(&layer, None);
            drop(std::mem::ManuallyDrop::into_inner(layer.geometricMask));
            self.masks.borrow_mut().push(mask);
        }
    }

    fn pop(&self) {
        // SAFETY: closes the layer the last `push` opened.
        unsafe { self.surface.ctx.PopLayer() };
        self.masks.borrow_mut().pop();
    }

    fn scale(&self, k: f32, x: f32, y: f32) {
        // SAFETY: the context's transform; the caller puts it back.
        unsafe { self.surface.ctx.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: x, M32: y }) };
    }
}

impl Paint {
    /// Runs `draw` as one frame and shows it.
    pub fn frame<T>(&self, draw: impl FnOnce(&dyn Canvas) -> T) -> Result<T> {
        self.surface.begin();
        let drawn = draw(self);
        self.surface.end()?;
        Ok(drawn)
    }
}
