//! What the window is drawn with. The pages only know these few strokes, so they are laid out and
//! drawn the same on Direct2D and on the test's own canvas.

use crate::layout::Rect;
use render::kit::Rgba;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Font {
    Body,
    Middle,
    Trailing,
    Small,
    Strong,
    Title,
    Glyph,
    /// The window's own buttons.
    Chrome,
    /// The name on a large keycap.
    Key,
}

/// The user's wallpaper: as it is, as Acrylic blurs it, as Mica reduces it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wall {
    Sharp,
    Blurred,
    Hue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Image {
    Logo,
    App(usize),
}

/// Sizes in DIPs, colours in straight alpha.
pub trait Canvas {
    fn fill(&self, r: Rect, radius: f32, color: Rgba);
    /// Filled from `top` to `bottom`.
    fn gradient(&self, r: Rect, radius: f32, top: Rgba, bottom: Rgba);
    /// A line inside the border of `r`, from `top` to `bottom`.
    fn edge(&self, r: Rect, radius: f32, width: f32, top: Rgba, bottom: Rgba);
    /// The soft shadow around a pane of [`crate::glass::RADIUS`], nothing under the pane itself.
    fn shadow(&self, r: Rect);
    fn label(&self, text: &str, font: Font, r: Rect, color: Rgba);
    fn width(&self, text: &str, font: Font) -> f32;
    /// False when there is no such picture (yet).
    fn image(&self, image: Image, r: Rect) -> bool;
    /// How many apps have an icon.
    fn icons(&self) -> usize;
    /// Fills `r` with its part of the wallpaper covering `area`. False until it is read.
    fn wall(&self, wall: Wall, r: Rect, radius: f32, area: Rect, opacity: f32) -> bool;
    /// Everything up to [`Canvas::pop`] is cut to `shape` and drawn at `opacity`.
    fn push(&self, shape: Rect, radius: f32, opacity: f32);
    fn pop(&self);
    /// `k` DIPs of the window for one of what follows, from (`x`, `y`).
    fn scale(&self, k: f32, x: f32, y: f32);
}
