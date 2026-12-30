//! The emojis on screen, each drawn once into a bitmap. A colour emoji is a stack of vector
//! shapes: a page of them redrawn at every frame takes longer than the frame.

use super::draw::GROW;
use crate::model::COLUMN;
use crate::slots::Slots;
use render::motion::Frame;
use render::{Surface, kit, style};
use std::borrow::Borrow;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::IDWriteTextLayout;
use windows_core::Result;
use windows_numerics::{Matrix3x2, Vector2};

/// Places on a side of the bitmap: a full page, its highlight and its tones fill 90 of the 144.
const ACROSS: usize = 12;
/// The box of an emoji, in DIPs.
pub const BOX: f32 = COLUMN;
/// The time a frame gives to emojis not drawn yet. The next frames draw the rest.
const BUDGET: Duration = Duration::from_millis(6);

/// An emoji of the frame.
pub struct Shown<'a> {
    pub text: &'a str,
    pub at: Frame,
    /// How much of it the highlight covers: it grows with that.
    pub over: f32,
    pub color: kit::Rgba,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Drawing {
    text: String,
    /// At the size it has under the highlight.
    big: bool,
    /// The colour of a sign that has none of its own.
    color: [u8; 4],
}

fn color_key(color: kit::Rgba) -> [u8; 4] {
    color.map(|c| (c * 255.0).round() as u8)
}

impl Drawing {
    fn of(e: &Shown, big: bool) -> Self {
        Drawing { text: e.text.to_string(), big, color: color_key(e.color) }
    }
}

trait DrawingKey {
    fn parts(&self) -> (&str, bool, [u8; 4]);
}

impl DrawingKey for Drawing {
    fn parts(&self) -> (&str, bool, [u8; 4]) {
        (&self.text, self.big, self.color)
    }
}

struct DrawingRef<'a>(&'a str, bool, [u8; 4]);

impl DrawingKey for DrawingRef<'_> {
    fn parts(&self) -> (&str, bool, [u8; 4]) {
        (self.0, self.1, self.2)
    }
}

impl PartialEq for dyn DrawingKey + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for dyn DrawingKey + '_ {}

impl Hash for dyn DrawingKey + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

impl<'a> Borrow<dyn DrawingKey + 'a> for Drawing {
    fn borrow(&self) -> &(dyn DrawingKey + 'a) {
        self
    }
}

pub struct Emojis {
    bitmap: ID2D1Bitmap1,
    slots: Slots<Drawing>,
    scale: f32,
}

/// The pixels of an emoji at rest or under the highlight.
fn side(scale: f32, big: bool) -> f32 {
    (BOX * scale * if big { 1.0 + GROW } else { 1.0 }).ceil()
}

/// The pixels of a place: the larger drawing and a clear edge around it.
fn pitch(scale: f32) -> f32 {
    side(scale, true) + 2.0
}

/// Where a place's drawing is in the bitmap.
fn source(place: usize, scale: f32, big: bool) -> D2D_RECT_F {
    let (x, y) = ((place % ACROSS) as f32 * pitch(scale) + 1.0, (place / ACROSS) as f32 * pitch(scale) + 1.0);
    let side = side(scale, big);
    D2D_RECT_F { left: x, top: y, right: x + side, bottom: y + side }
}

impl Emojis {
    pub fn new(surface: &Surface, scale: f32) -> Result<Self> {
        let size = ACROSS as u32 * pitch(scale) as u32;
        Ok(Emojis { bitmap: surface.canvas(size, size)?, slots: Slots::new(ACROSS * ACROSS), scale })
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    fn find(&mut self, e: &Shown, big: bool) -> Option<usize> {
        let key = DrawingRef(e.text, big, color_key(e.color));
        self.slots.find(&key as &dyn DrawingKey)
    }

    /// Draws the emojis of a frame that are not in the bitmap yet, for `BUDGET` at most. True when
    /// some are left for the next frame. `layout` gives an emoji's text in the middle of `BOX`.
    pub fn prepare(
        &mut self,
        surface: &Surface,
        brush: &ID2D1SolidColorBrush,
        shown: &[Shown],
        mut layout: impl FnMut(&str) -> Result<IDWriteTextLayout>,
    ) -> Result<bool> {
        self.slots.next_frame();
        let mut missing: Vec<(Drawing, &Shown)> = Vec::new();
        for e in shown {
            let big = e.over > 0.0;
            // The one at rest stands in for the larger one until that is drawn.
            if big {
                self.find(e, false);
            }
            if self.find(e, big).is_none() {
                let key = (e.text, big, color_key(e.color));
                if !missing.iter().any(|(d, _)| d.parts() == key) {
                    missing.push((Drawing::of(e, big), e));
                }
            }
        }
        if missing.is_empty() {
            return Ok(false);
        }
        // The one under the highlight first.
        missing.sort_by_key(|(d, _)| !d.big);
        let start = Instant::now();
        let mut left = missing.len();
        surface.draw_into(&self.bitmap, |ctx| {
            for (drawing, e) in missing {
                if start.elapsed() > BUDGET {
                    break;
                }
                left -= 1;
                let big = drawing.big;
                let Some(place) = self.slots.take(drawing.clone()) else { continue };
                let drawn = layout(e.text).and_then(|text| {
                    let color = style::color(e.color);
                    let at = source(place, self.scale, big);
                    let k = (at.right - at.left) / BOX;
                    // SAFETY: draws a live layout inside a clip popped here, and waits for it.
                    unsafe {
                        brush.SetColor(&color);
                        ctx.SetTransform(&Matrix3x2::identity());
                        ctx.PushAxisAlignedClip(&at, D2D1_ANTIALIAS_MODE_ALIASED);
                        ctx.Clear(Some(&D2D1_COLOR_F::default()));
                        ctx.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: at.left, M32: at.top });
                        ctx.DrawTextLayout(Vector2::default(), &text, brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                        ctx.PopAxisAlignedClip();
                        ctx.Flush(None, None)
                    }
                });
                if let Err(e) = drawn {
                    self.slots.free(&drawing);
                    return Err(e);
                }
            }
            Ok(())
        })?;
        Ok(left > 0)
    }

    /// Draws a batch of emojis on the panel, pixel for pixel when they do not move.
    pub fn draw_all(&mut self, ctx: &ID2D1DeviceContext, shown: &[Shown]) {
        if shown.is_empty() {
            return;
        }
        // SAFETY: draws live bitmaps of this context, in pixels.
        unsafe { ctx.SetTransform(&Matrix3x2::identity()) };
        for e in shown {
            let wanted = e.over > 0.0;
            let found = if wanted {
                self.find(e, true).map(|p| (p, true)).or_else(|| self.find(e, false).map(|p| (p, false)))
            } else {
                self.find(e, false).map(|p| (p, false))
            };
            let Some((place, big)) = found else { continue };
            let grown = 1.0 + GROW * e.over;
            let whole = if big { e.over >= 0.999 } else { !wanted };
            let size = if whole { side(self.scale, big) } else { BOX * self.scale * grown };
            let [x, y, w, h] = e.at.map(|v| v * self.scale);
            let (x, y) = (x + (w - size) / 2.0, y + (h - size) / 2.0);
            let (x, y) = if whole { (x.round(), y.round()) } else { (x, y) };
            let to = D2D_RECT_F { left: x, top: y, right: x + size, bottom: y + size };
            let mode = if whole { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_INTERPOLATION_MODE_LINEAR };
            // SAFETY: draws a live bitmap of this context, in pixels.
            unsafe {
                ctx.DrawBitmap(&self.bitmap, Some(&to), 1.0, mode, Some(&source(place, self.scale, big)), None);
            }
        }
    }
}
