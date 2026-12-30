//! The window's glass: a dark ground over the blurred desktop, panes that catch the light on their
//! upper edge, one soft shadow. Nothing here is blurred while drawing: Windows blurs what is
//! behind the window, and the shadow is one small picture made once.

use crate::blur::Picture;
use render::kit::Rgba;
use render::style::material::{Plan, Route, theme_base};

pub const fn white(alpha: f32) -> Rgba {
    [1.0, 1.0, 1.0, alpha]
}

/// Over the blurred desktop: dark enough for white text on a white one.
pub const GROUND: Rgba = [0.02, 0.02, 0.032, 0.62];
/// A pane, from its top to its bottom.
pub const PANE: [Rgba; 2] = [white(0.085), white(0.04)];
/// The light on its edge.
pub const RIM: [Rgba; 2] = [white(0.24), white(0.06)];
/// The same on what lies on a pane: a button, a tile, the page shown.
pub const SMALL_RIM: [Rgba; 2] = [white(0.17), white(0.04)];
/// Glass over a sharp picture: its blur, then this.
pub const SMOKE: [Rgba; 2] = [[0.05, 0.05, 0.07, 0.62], [0.03, 0.03, 0.045, 0.74]];

pub const RADIUS: f32 = 14.0;
pub const TILE_RADIUS: f32 = 12.0;
pub const ROW_RADIUS: f32 = 10.0;

/// What lies under the window's layers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Under {
    /// Windows draws the blurred desktop.
    Backdrop,
    /// It does not (transparency effects off, energy saver, a refusal): the window's own blurred
    /// copy of the wallpaper, over this colour until it is read. Opaque.
    Picture(Rgba),
    /// High Contrast: this colour alone, and edges that show.
    Plain(Rgba),
}

pub fn under(plan: &Plan) -> Under {
    let opaque = |(r, g, b): (u8, u8, u8)| [r, g, b].map(|c| f32::from(c) / 255.0);
    let full = |[r, g, b]: [f32; 3]| [r, g, b, 1.0];
    match (plan.contrast, plan.route) {
        // The window only has light ink: a light palette gives way to the dark theme's colour.
        (Some(hc), _) => Under::Plain(full(opaque(if hc.dark() { hc.window } else { theme_base(true) }))),
        (None, Route::Solid) => Under::Picture(full(opaque(plan.base))),
        _ => Under::Backdrop,
    }
}

/// How far the shadow reaches, and how far down it falls.
pub const SPREAD: f32 = 30.0;
const FALL: f32 = 8.0;
const DARKEST: f32 = 0.42;
/// The corners of [`shadow`] in pixels; the row and the column between them are stretched.
pub const CORNER: u32 = (SPREAD * 2.0 + FALL + RADIUS) as u32;

/// The shadow around a pane of [`RADIUS`], as a picture to draw in nine parts: one pixel per DIP,
/// premultiplied black, clear where the pane is.
pub fn shadow() -> Picture {
    let size = 2 * CORNER + 1;
    let (near, far) = (SPREAD, size as f32 - SPREAD);
    // A blurred rectangle is the product of its two blurred sides.
    let side = |at: f32| {
        let step = |x: f32| {
            let t = (x / SPREAD * 0.5 + 0.5).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        step(at - near) * step(far - at)
    };
    let mut bgra = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            // Distance to the pane's rounded outline, negative inside.
            let reach = |p: f32| (near + RADIUS - p).max(p - (far - RADIUS)).max(0.0);
            let inside = (RADIUS - reach(px).hypot(reach(py)) + 0.5).clamp(0.0, 1.0);
            let alpha = DARKEST * side(px) * side(py - FALL) * (1.0 - inside);
            bgra.extend([0, 0, 0, (alpha * 255.0).round() as u8]);
        }
    }
    Picture { width: size, height: size, bgra }
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::style::material::{Contrast, Env, resolve};
    use render::style::{Material, Part, Style};

    const DARK: Env = Env { dark: true, transparency: true, battery_saver: false, high_contrast: None };

    fn plan(env: Env) -> Plan {
        resolve(Part::Files, Style { material: Material::Acrylic, opacity: 0 }, env)
    }

    #[test]
    fn the_wallpaper_takes_over_where_windows_draws_no_glass() {
        assert_eq!(under(&plan(DARK)), Under::Backdrop);
        assert_eq!(under(&plan(Env { dark: false, ..DARK })), Under::Backdrop, "the window is dark in both themes");
        for env in [Env { transparency: false, ..DARK }, Env { battery_saver: true, ..DARK }] {
            assert!(matches!(under(&plan(env)), Under::Picture([_, _, _, a]) if a == 1.0), "{env:?}");
        }
        let refused = render::style::material::settle(plan(DARK), false);
        assert!(matches!(under(&refused), Under::Picture(_)));
    }

    #[test]
    fn high_contrast_keeps_a_dark_plain_ground() {
        let hc = |window| Contrast { window, text: (255, 255, 255), highlight: (142, 227, 240), highlight_text: (0, 0, 0) };
        let ground = |window| under(&plan(Env { high_contrast: Some(hc(window)), ..DARK }));
        assert_eq!(ground((0, 0, 0)), Under::Plain([0.0, 0.0, 0.0, 1.0]));
        let Under::Plain(c) = ground((255, 250, 239)) else { panic!("a picture in High Contrast") };
        assert!(c[0] < 0.2 && c[3] == 1.0, "light ink needs a dark ground");
    }

    #[test]
    fn the_shadow_is_outside_the_pane_only_and_fades_out() {
        let p = shadow();
        let alpha = |x: u32, y: u32| p.bgra[((y * p.width + x) * 4 + 3) as usize];
        let (mid, edge) = (CORNER, SPREAD as u32);
        assert_eq!(p.width, 2 * CORNER + 1);
        assert_eq!(alpha(mid, mid), 0, "clear under the pane");
        assert_eq!(alpha(mid, edge + 1), 0);
        assert!(alpha(mid, p.height - edge) > alpha(mid, edge - 1), "it falls downwards");
        assert!(alpha(0, mid) < 3 && alpha(mid, 0) < 3 && alpha(mid, p.height - 1) < 12, "no visible end");
        // The middle row and column are the ones stretched along the sides.
        assert_eq!(alpha(edge - 2, mid), alpha(edge - 2, mid + 6));
    }
}
