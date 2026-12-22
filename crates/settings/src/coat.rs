//! What a material looks like over the wallpaper, for the miniature desktop and the samples: the
//! layer it shows of the wallpaper, then the tints over it. The colours follow the plans of
//! [`render::style::material`], which draw the real surfaces.

use render::kit::Rgba;
use render::style::material::{Kind, kind, surface_dark, theme_base};
use render::style::{Material, Part, Style};

/// What a material shows of the wallpaper under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Under {
    Sharp,
    /// Blurred, as Acrylic does.
    Blurred,
    /// Hardly more than its colours, as Mica does.
    Hue,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coat {
    pub under: Under,
    /// Painted in this order over `under`.
    pub tints: [Rgba; 2],
    /// Its text is white; black over a light one.
    pub dark: bool,
}

impl Coat {
    /// A white ink, turned black over a light surface.
    pub fn ink(&self, c: Rgba) -> Rgba {
        if self.dark { c } else { [0.0, 0.0, 0.0, c[3]] }
    }
}

const CLEAR: Rgba = [0.0; 4];

fn grey((r, g, b): (u8, u8, u8), alpha: f32) -> Rgba {
    [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, alpha]
}

/// `solid`: Windows draws no material at all (transparency effects off, energy saver, High
/// Contrast). `light`: Windows is in its light theme, which the taskbar and the notifications follow.
pub fn coat(part: Part, style: Style, solid: bool, light: bool) -> Coat {
    let tint = f32::from(style.opacity.min(100)) / 100.0;
    let dark = surface_dark(part, style.material, light);
    let base = theme_base(dark);
    // What acrylic and a clear tint are made of.
    let sheet = if dark { (44, 44, 44) } else { (238, 238, 238) };
    // Start and the taskbar have darker recipes than Windows' own materials.
    let deep = dark && matches!(part, Part::Start | Part::Taskbar);
    let of = |under, a, b| Coat { under, tints: [a, b], dark };
    match style.material {
        Material::Oled => of(Under::Nothing, grey((0, 0, 0), 1.0), CLEAR),
        _ if solid => of(Under::Nothing, grey(base, 1.0), CLEAR),
        Material::Transparent => of(Under::Sharp, grey(sheet, tint), CLEAR),
        Material::Acrylic if deep => of(Under::Blurred, grey((13, 13, 13), 0.6), grey((0, 0, 0), tint)),
        Material::Acrylic => of(Under::Blurred, grey(sheet, 0.72), grey(base, tint)),
        Material::Mica if deep => of(Under::Hue, grey(base, 0.8), grey((0, 0, 0), 1.0 - 0.25 * (1.0 - tint))),
        Material::Mica => of(Under::Hue, grey(base, 0.8), grey(base, tint)),
        Material::Windows if kind(part) == Kind::Framed => of(Under::Hue, grey(base, 0.8), CLEAR),
        Material::Windows => of(Under::Blurred, grey(sheet, 0.86), CLEAR),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_five_materials_of_a_surface_look_different() {
        for part in [Part::Taskbar, Part::Start, Part::Notifications, Part::Menus, Part::Switcher] {
            let coats = Material::ALL.map(|material| coat(part, Style { material, opacity: 10 }, false, false));
            for (i, a) in coats.iter().enumerate() {
                for b in &coats[i + 1..] {
                    assert_ne!(a, b, "{part:?}");
                }
            }
        }
    }

    #[test]
    fn the_tint_only_changes_the_materials_that_take_one() {
        for part in Part::ALL {
            for material in Material::ALL {
                let [low, high] = [0, 80].map(|opacity| coat(part, Style { material, opacity }, false, false));
                assert_eq!(low != high, material.can_tint(), "{part:?} {material:?}");
            }
        }
    }

    #[test]
    fn without_transparency_effects_nothing_of_the_wallpaper_shows() {
        for part in Part::ALL {
            for material in Material::ALL {
                let c = coat(part, Style { material, opacity: 0 }, true, false);
                assert_eq!(c.under, Under::Nothing);
                assert_eq!(c.tints[0][3], 1.0);
            }
        }
    }

    #[test]
    fn the_light_theme_brightens_what_the_shell_draws_light() {
        let style = Style { material: Material::Acrylic, opacity: 90 };
        for part in Part::ALL {
            let c = coat(part, style, false, true);
            let follows = matches!(part, Part::Taskbar | Part::Notifications);
            assert_eq!(c.dark, !follows, "{part:?}");
            assert_eq!(c.tints[1][0] > 0.9, follows, "{part:?}");
            assert_eq!(c.ink([1.0, 1.0, 1.0, 0.5])[0] == 0.0, follows, "{part:?}");
        }
        assert!(coat(Part::Taskbar, Style { material: Material::Oled, ..style }, false, true).dark);
    }
}
