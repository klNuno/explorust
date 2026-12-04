//! What Settings paints under its own layers. Its page and sidebar layers are translucent
//! (0.90 and 0.68) and meant to lie over a material. When no material is drawn under the window
//! (transparency effects off, energy saver, High Contrast, DWM refused the backdrop), its
//! window has no redirection surface and no frame under the client, so those layers would show
//! the windows behind it: Settings fills an opaque base first, as Windows' own fallback does.

use render::style::material::{Plan, Route, theme_base};

/// The opaque base for `plan`, `None` while a material is drawn under the window. Settings
/// only draws light ink, so a light High Contrast window colour gives way to the dark theme
/// colour.
pub fn fill(plan: &Plan) -> Option<[f32; 4]> {
    if plan.route != Route::Solid {
        return None;
    }
    let (r, g, b) = match plan.contrast {
        Some(hc) if !hc.dark() => theme_base(true),
        _ => plan.base,
    };
    Some([f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::style::material::{Contrast, Env, resolve};
    use render::style::{Material, Part, Style};

    const DARK: Env = Env { dark: true, transparency: true, battery_saver: false, high_contrast: None };
    /// The style and rules Settings applies to its window ([`render::style::apply`]).
    const MICA: Style = Style { material: Material::Mica, opacity: 0 };

    fn plan(env: Env) -> Plan {
        resolve(Part::Start, MICA, env)
    }

    #[test]
    fn no_material_under_the_window_gives_an_opaque_base_and_a_material_none() {
        assert_eq!(fill(&plan(DARK)), None, "Mica is drawn: its layers lie over it");
        let light = Env { dark: false, ..DARK };
        let dark_base = Some([32.0 / 255.0, 32.0 / 255.0, 32.0 / 255.0, 1.0]);
        for env in [Env { transparency: false, ..DARK }, Env { battery_saver: true, ..light }, Env { transparency: false, ..light }] {
            assert_eq!(fill(&plan(env)), dark_base, "{env:?}");
        }
        // A backdrop DWM refused settles to the solid plan.
        assert_eq!(fill(&render::style::material::settle(plan(DARK), false)), dark_base);
    }

    #[test]
    fn high_contrast_keeps_a_dark_base_under_the_light_ink() {
        let night = Contrast { window: (0, 0, 0), text: (0xFF, 0xFF, 0xFF), highlight: (0xD6, 0xB4, 0xFD), highlight_text: (0x2B, 0x2B, 0x2B) };
        let white = Contrast { window: (0xFF, 0xFF, 0xFF), text: (0, 0, 0), highlight: (0x00, 0x78, 0xD4), highlight_text: (0xFF, 0xFF, 0xFF) };
        assert_eq!(fill(&plan(Env { high_contrast: Some(night), ..DARK })), Some([0.0, 0.0, 0.0, 1.0]));
        assert_eq!(fill(&plan(Env { high_contrast: Some(white), ..DARK })), Some([32.0 / 255.0, 32.0 / 255.0, 32.0 / 255.0, 1.0]));
    }
}
