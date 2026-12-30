//! Drawing: the image under its transform, the command bar (Fluent glyphs, hover and press
//! plates with Windows' 4 px radius), browse arrows at the sides, the zoom level.

use super::{App, log, theme};
use crate::view::{View, percent};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows_numerics::Matrix3x2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    ZoomIn,
    ZoomOut,
    Rotate,
    Delete,
    Copy,
    OpenWith,
    Full,
    Prev,
    Next,
}

const BAR: [(Button, char); 7] = [
    (Button::ZoomIn, '\u{E8A3}'),
    (Button::ZoomOut, '\u{E71F}'),
    (Button::Rotate, '\u{E7AD}'),
    (Button::Delete, '\u{E74D}'),
    (Button::Copy, '\u{E8C8}'),
    (Button::OpenWith, '\u{E7AC}'),
    (Button::Full, '\u{E740}'),
];

fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: l, top: t, right: r, bottom: b }
}

pub struct Brushes {
    light: bool,
    black: ID2D1SolidColorBrush,
    text: ID2D1SolidColorBrush,
    dim: ID2D1SolidColorBrush,
    hover: ID2D1SolidColorBrush,
    press: ID2D1SolidColorBrush,
    plate: ID2D1SolidColorBrush,
}

impl Brushes {
    fn new(surface: &render::Surface, light: bool) -> windows_core::Result<Self> {
        let p = theme::palette(light);
        Ok(Self {
            light,
            black: surface.brush(render::rgba(0, 0, 0, 1.0))?,
            text: surface.brush(p.text)?,
            dim: surface.brush(p.dim)?,
            hover: surface.brush(p.hover)?,
            press: surface.brush(p.press)?,
            plate: surface.brush(p.plate)?,
        })
    }
}

impl App {
    /// Buttons and their rectangles: the bar's buttons right-aligned, the arrows mid-height.
    fn buttons(&self) -> ([(Button, char, D2D_RECT_F); 9], usize) {
        let k = self.k;
        let w = self.size.0 as f32;
        let mut out = [(Button::ZoomIn, '\0', rect(0.0, 0.0, 0.0, 0.0)); 9];
        let mut len = 0usize;
        if !self.fullscreen() {
            let (bw, top) = (40.0 * k, 6.0 * k);
            let mut x = w - 12.0 * k - bw * BAR.len() as f32;
            for (b, g) in BAR {
                out[len] = (b, g, rect(x, top, x + bw, top + 36.0 * k));
                len += 1;
                x += bw;
            }
        }
        if self.list.len() > 1 {
            let (bw, bh) = (40.0 * k, 64.0 * k);
            let a = self.area();
            let cy = a.1 + a.3 / 2.0;
            out[len] = (Button::Prev, '\u{E76B}', rect(12.0 * k, cy - bh / 2.0, 12.0 * k + bw, cy + bh / 2.0));
            out[len + 1] = (Button::Next, '\u{E76C}', rect(w - 12.0 * k - bw, cy - bh / 2.0, w - 12.0 * k, cy + bh / 2.0));
            len += 2;
        }
        (out, len)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Button> {
        let (buttons, len) = self.buttons();
        buttons[..len].iter().find(|(_, _, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|(b, _, _)| *b)
    }

    pub fn paint(&mut self) {
        if self.brushes.as_ref().is_none_or(|b| b.light != self.light) {
            self.brushes = Brushes::new(&self.surface, self.light).ok();
        }
        let Some(brushes) = self.brushes.as_ref() else { return };
        let (buttons, button_len) = self.buttons();
        let area = self.area();
        let fullscreen = self.fullscreen();
        let s = &self.surface;
        let ctx = &s.ctx;
        s.begin();
        unsafe {
            if fullscreen {
                ctx.FillRectangle(&rect(0.0, 0.0, self.size.0 as f32, self.size.1 as f32), &brushes.black);
            }
            if let Some((bmp, _)) = self.frames.get(self.frame) {
                let (w, h) = self.img;
                let View { cx, cy, scale, turns, .. } = self.view;
                let (sin, cos) = match turns % 4 {
                    1 => (1.0, 0.0),
                    2 => (0.0, -1.0),
                    3 => (-1.0, 0.0),
                    _ => (0.0, 1.0),
                };
                let (m11, m12, m21, m22) = (scale * cos, scale * sin, -scale * sin, scale * cos);
                let m = Matrix3x2 {
                    M11: m11,
                    M12: m12,
                    M21: m21,
                    M22: m22,
                    M31: cx - w / 2.0 * m11 - h / 2.0 * m21,
                    M32: cy - w / 2.0 * m12 - h / 2.0 * m22,
                };
                // The image stays under the command bar, as in Photos.
                ctx.PushAxisAlignedClip(&rect(area.0, area.1, area.0 + area.2, area.1 + area.3), D2D1_ANTIALIAS_MODE_ALIASED);
                ctx.SetTransform(&m);
                let mode = if scale < 1.0 { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC } else if scale >= 3.0 { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_INTERPOLATION_MODE_LINEAR };
                ctx.DrawBitmap(bmp, Some(&rect(0.0, 0.0, w, h)), 1.0, mode, None, None);
                ctx.SetTransform(&Matrix3x2::identity());
                ctx.PopAxisAlignedClip();
            }
            let k = self.k;
            if let Some(e) = &self.error {
                render::text::draw(ctx, &self.text, &self.ui, &e.text(), area.0 + 24.0 * k, area.2 - 24.0 * k, area.1 + area.3 / 2.0, &brushes.dim, false);
            }
            if !fullscreen {
                let name = self.path.rsplit('\\').next().unwrap_or("");
                let owned;
                let label = if self.list.len() > 1 {
                    owned = format!("{name}    {}/{}", self.at + 1, self.list.len());
                    owned.as_str()
                } else {
                    name
                };
                render::text::draw(ctx, &self.text, &self.ui, label, 16.0 * k, self.size.0 as f32 - 380.0 * k, 29.0 * k, &brushes.text, false);
                if !self.frames.is_empty() {
                    let zx = self.size.0 as f32 - 12.0 * k - 40.0 * k * BAR.len() as f32 - 70.0 * k;
                    render::text::draw(ctx, &self.text, &self.ui, &percent(self.view.scale), zx, zx + 64.0 * k, 29.0 * k, &brushes.dim, true);
                }
            }
            let mut glyph_buf = [0u8; 4];
            for &(b, g, r) in &buttons[..button_len] {
                let side = matches!(b, Button::Prev | Button::Next);
                let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: 4.0 * k, radiusY: 4.0 * k };
                if side {
                    ctx.FillRoundedRectangle(&rr, &brushes.plate);
                }
                if self.pressed == Some(b) {
                    ctx.FillRoundedRectangle(&rr, &brushes.press);
                } else if self.hover == Some(b) {
                    ctx.FillRoundedRectangle(&rr, &brushes.hover);
                }
                let glyph = if b == Button::Full && fullscreen { '\u{E73F}' } else { g };
                let brush = if self.pressed == Some(b) { &brushes.dim } else { &brushes.text };
                let mid = (r.top + r.bottom) / 2.0 + 6.0 * k;
                render::text::draw(ctx, &self.text, &self.glyphs, glyph.encode_utf8(&mut glyph_buf), r.left, r.right, mid, brush, false);
            }
        }
        let _ = s.end();
        if self.first_frame && !self.frames.is_empty() {
            self.first_frame = false;
            log::mark("presented");
            log::line(&format!("first frame on screen {:.1} ms after process start", log::since_start()));
            log::line(&format!("timeline: {}", log::timeline()));
        }
    }
}
