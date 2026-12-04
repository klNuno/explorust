//! The colour of a chrome row (tab strip, address row, command bar) over the window's
//! backdrop, the way Windows 11's File Explorer layers its chrome on Mica: the material, then
//! the style's extra tint, then Explorer's own row layer. The native panes below keep Windows'
//! opaque fill, so the opacity slider tints the chrome only, as it does in Windows.

/// The Files material as the chrome needs it (`render::style::Material`, which this crate only
/// links on Windows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Windows,
    Acrylic,
    Mica,
    Transparent,
    Oled,
}

/// A straight (not premultiplied) colour, channels and alpha in 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// `row` (Explorer's layer for that row) over the window's backdrop. `base`: the window's own
/// base layer ([`render::style::base_color`]): the theme colour at the opacity slider's alpha,
/// opaque in the solid fallback, `None` when nothing is added. `contrast`: High Contrast is on
/// and `base` is its window colour, which every row is, with no tint, row layer or OLED black.
pub fn layer(material: Material, base: Option<Rgba>, row: Rgba, contrast: bool) -> Rgba {
    match (material, base) {
        (_, Some(base)) if contrast => base,
        (Material::Oled, _) => Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 },
        (_, Some(base)) => over(row, base),
        // The accent policy paints the tint itself.
        (Material::Transparent, None) => Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 },
        (_, None) => row,
    }
}

/// What a chrome row paints, as the canvas brush takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    /// Already the colour of its role (High Contrast's window colour): drawn as it is.
    Resolved(Rgba),
    /// A colour of the surface's own recipe, which the window's roles may still recolour.
    Recipe(Rgba),
}

/// A row as [`layer`] lays it, marked for the brush. In High Contrast the row is the window's
/// own colour: recoloured again as a recipe colour, a light palette's window colour would read
/// as text (white in the dark recipe) and paint the row in the text colour, under text of that
/// same colour.
pub fn row(material: Material, base: Option<Rgba>, row: Rgba, contrast: bool) -> Paint {
    let out = layer(material, base, row, contrast);
    if contrast && base.is_some() { Paint::Resolved(out) } else { Paint::Recipe(out) }
}

/// `top` over `under`, straight alpha.
fn over(top: Rgba, under: Rgba) -> Rgba {
    let a = top.a + under.a * (1.0 - top.a);
    if a <= 0.0 {
        return Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    }
    let mix = |t: f32, u: f32| (t * top.a + u * under.a * (1.0 - top.a)) / a;
    Rgba { r: mix(top.r, under.r), g: mix(top.g, under.g), b: mix(top.b, under.b), a }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROW: Rgba = Rgba { r: 25.0 / 255.0, g: 27.0 / 255.0, b: 30.0 / 255.0, a: 0.70 };
    const BASE: Rgba = Rgba { r: 32.0 / 255.0, g: 32.0 / 255.0, b: 32.0 / 255.0, a: 1.0 };

    fn close(a: Rgba, b: Rgba) -> bool {
        [a.r - b.r, a.g - b.g, a.b - b.b, a.a - b.a].iter().all(|d| d.abs() < 1e-4)
    }

    #[test]
    fn acrylic_and_mica_at_zero_show_explorers_own_chrome_layers() {
        for m in [Material::Acrylic, Material::Mica, Material::Windows] {
            assert_eq!(layer(m, None, ROW, false), ROW, "{m:?}");
        }
    }

    #[test]
    fn the_extra_tint_goes_under_the_row_and_is_opaque_at_100() {
        let full = layer(Material::Mica, Some(BASE), ROW, false);
        assert!((full.a - 1.0).abs() < 1e-6);
        // ROW over #202020: 25*0.7 + 32*0.3 = 27.1.
        assert!((full.r * 255.0 - 27.1).abs() < 0.01, "{full:?}");
        let half = layer(Material::Acrylic, Some(Rgba { a: 0.58, ..BASE }), ROW, false);
        assert!((half.a - (0.70 + 0.58 * 0.30)).abs() < 1e-6, "{half:?}");
        // More tint never makes the row more see-through.
        assert!(half.a > ROW.a && half.a < full.a);
    }

    #[test]
    fn the_solid_fallback_is_the_row_over_the_theme_colour_and_oled_is_black() {
        let solid = layer(Material::Acrylic, Some(BASE), ROW, false);
        assert!(close(solid, layer(Material::Windows, Some(BASE), ROW, false)));
        assert_eq!(solid.a, 1.0);
        assert_eq!(layer(Material::Oled, None, ROW, false), Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
        assert_eq!(layer(Material::Transparent, None, ROW, false).a, 0.0);
    }

    /// The brush's mapping ([`crate::win::gfx::Canvas`]): a recipe colour goes through the roles.
    fn painted(p: Paint, roles: &render::style::roles::Roles) -> Rgba {
        match p {
            Paint::Resolved(c) => c,
            Paint::Recipe(c) => {
                let [r, g, b, a] = roles.ink([c.r, c.g, c.b, c.a]);
                Rgba { r, g, b, a }
            }
        }
    }

    #[test]
    fn a_light_high_contrast_palette_paints_its_rows_in_the_window_colour_not_the_text_colour() {
        use render::style::material::{Contrast, Plan, Route};
        use render::style::roles::Roles;
        // Desert, and the palette g1 showed with the High Contrast flag on and Windows' normal
        // colours (window white, text black, highlight #0078D4), and Night sky.
        let desert = Contrast { window: (0xFF, 0xFA, 0xEF), text: (0x3D, 0x3D, 0x3D), highlight: (0x90, 0x39, 0x09), highlight_text: (0xFF, 0xF5, 0xE3) };
        let normal = Contrast { window: (0xFF, 0xFF, 0xFF), text: (0, 0, 0), highlight: (0x00, 0x78, 0xD4), highlight_text: (0xFF, 0xFF, 0xFF) };
        let night = Contrast { window: (0, 0, 0), text: (0xFF, 0xFF, 0xFF), highlight: (0xD6, 0xB4, 0xFD), highlight_text: (0x2B, 0x2B, 0x2B) };
        for hc in [desert, normal, night] {
            let plan = Plan { route: Route::Solid, base: hc.window, alpha: 1.0, keep_active: false, dark: true, accent: 0, contrast: Some(hc) };
            let roles = Roles::of(&plan);
            let (r, g, b) = hc.window;
            let window = Rgba { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a: 1.0 };
            for m in [Material::Windows, Material::Acrylic, Material::Mica, Material::Transparent, Material::Oled] {
                assert_eq!(painted(row(m, Some(window), ROW, true), &roles), window, "{m:?} window {:?}", hc.window);
            }
        }
        // Outside High Contrast the row stays a recipe colour, unchanged by the roles.
        let own = Roles::recipe(true);
        assert_eq!(painted(row(Material::Mica, None, ROW, false), &own), ROW);
    }

    #[test]
    fn high_contrast_rows_are_the_system_window_colour_with_no_tint_row_or_oled() {
        // High Contrast Desert's window colour, opaque, as the window's base layer.
        let window = Rgba { r: 1.0, g: 250.0 / 255.0, b: 239.0 / 255.0, a: 1.0 };
        for m in [Material::Windows, Material::Acrylic, Material::Mica, Material::Transparent, Material::Oled] {
            assert_eq!(layer(m, Some(window), ROW, true), window, "{m:?}");
        }
    }
}
