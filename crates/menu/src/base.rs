//! The colour the menu fills its base with, from its settled plan: the tint over its acrylic or
//! Mica, its solid colour without transparency or when DWM refused the material, High
//! Contrast's window colour. The plan already holds the role's colour, so it is drawn as it is
//! and never goes through `Roles::ink` again: a light palette's window colour would be read
//! as recipe ink and painted in the text colour.

use render::style::material::Plan;

/// The base fill of `plan` in straight RGBA, `None` when the plan has no base layer.
pub fn fill(plan: &Plan) -> Option<[f32; 4]> {
    let (r, g, b) = plan.base;
    (plan.alpha > 0.0).then(|| [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, plan.alpha])
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::style::Material;
    use render::style::material::{Contrast, Env, Kind, plan, theme_base};

    fn opaque((r, g, b): (u8, u8, u8)) -> [f32; 4] {
        [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]
    }

    #[test]
    fn a_light_high_contrast_palette_fills_the_menu_with_its_window_colour_not_its_text_colour() {
        // Desert, the normal palette g1 had with the flag on, Night sky (dark, for contrast).
        let desert = Contrast { window: (0xFF, 0xFA, 0xEF), text: (0x3D, 0x3D, 0x3D), highlight: (0x90, 0x39, 0x09), highlight_text: (0xFF, 0xF5, 0xE3) };
        let normal = Contrast { window: (0xFF, 0xFF, 0xFF), text: (0, 0, 0), highlight: (0x00, 0x78, 0xD4), highlight_text: (0xFF, 0xFF, 0xFF) };
        let night = Contrast { window: (0, 0, 0), text: (0xFF, 0xFF, 0xFF), highlight: (0xD6, 0xB4, 0xFD), highlight_text: (0x2B, 0x2B, 0x2B) };
        for hc in [desert, normal, night] {
            for dark in [true, false] {
                let env = Env { dark, transparency: true, battery_saver: false, high_contrast: Some(hc) };
                let p = plan(Material::Acrylic, 40, Kind::Popup, env);
                assert_eq!(fill(&p), Some(opaque(hc.window)), "window {:?}, dark {dark}", hc.window);
                assert_ne!(fill(&p), Some(opaque(hc.text)));
            }
        }
        // Outside High Contrast the base is the plan's own: solid without transparency.
        let env = Env { dark: true, transparency: false, battery_saver: false, high_contrast: None };
        assert_eq!(fill(&plan(Material::Acrylic, 40, Kind::Popup, env)), Some(opaque(theme_base(true))));
    }
}
