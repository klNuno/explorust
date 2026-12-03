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

/// `row` (Explorer's layer for that row) over the window's backdrop. `base`: the style's tint
/// layer ([`render::style::base_color`]): the theme colour at the opacity slider's alpha, opaque
/// in the solid fallback, `None` when nothing is added.
pub fn layer(material: Material, base: Option<Rgba>, row: Rgba) -> Rgba {
    match (material, base) {
        (Material::Oled, _) => Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 },
        (_, Some(base)) => over(row, base),
        // The accent policy paints the tint itself.
        (Material::Transparent, None) => Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 },
        (_, None) => row,
    }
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
            assert_eq!(layer(m, None, ROW), ROW, "{m:?}");
        }
    }

    #[test]
    fn the_extra_tint_goes_under_the_row_and_is_opaque_at_100() {
        let full = layer(Material::Mica, Some(BASE), ROW);
        assert!((full.a - 1.0).abs() < 1e-6);
        // ROW over #202020: 25*0.7 + 32*0.3 = 27.1.
        assert!((full.r * 255.0 - 27.1).abs() < 0.01, "{full:?}");
        let half = layer(Material::Acrylic, Some(Rgba { a: 0.58, ..BASE }), ROW);
        assert!((half.a - (0.70 + 0.58 * 0.30)).abs() < 1e-6, "{half:?}");
        // More tint never makes the row more see-through.
        assert!(half.a > ROW.a && half.a < full.a);
    }

    #[test]
    fn the_solid_fallback_is_the_row_over_the_theme_colour_and_oled_is_black() {
        let solid = layer(Material::Acrylic, Some(BASE), ROW);
        assert!(close(solid, layer(Material::Windows, Some(BASE), ROW)));
        assert_eq!(solid.a, 1.0);
        assert_eq!(layer(Material::Oled, None, ROW), Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
        assert_eq!(layer(Material::Transparent, None, ROW).a, 0.0);
    }
}
