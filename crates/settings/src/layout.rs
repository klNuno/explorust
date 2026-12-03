//! Pure control widths of the Settings pages, so a translated value never clips.

/// Design width of an option dropdown (Taskbar and Start pages), and the room its value text
/// does not get: 10 DIPs on the left, the chevron and its gap on the right.
pub const CHOICE_W: f32 = 250.0;
pub const CHOICE_PAD: f32 = 40.0;
/// The material dropdown of the Appearance page: 144 DIPs, the value from 9 DIPs in to the chevron.
pub const MATERIAL_W: f32 = 144.0;
pub const MATERIAL_PAD: f32 = 30.0;

/// Width of a dropdown whose widest value measures `widest` DIPs (DirectWrite): the design width
/// `base`, or wider so that value fits beside its padding `pad`, never past `max`.
pub fn dropdown_width(widest: f32, pad: f32, base: f32, max: f32) -> f32 {
    (widest.max(0.0).ceil() + pad).max(base).min(max.max(base))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropdown_grows_to_its_widest_value() {
        // "Quand la barre des tâches est pleine" at Segoe UI Variable Text 14 measures about 232 DIPs.
        let w = dropdown_width(232.0, CHOICE_PAD, CHOICE_W, 360.0);
        assert!(w - CHOICE_PAD >= 232.0, "the value gets {} DIPs", w - CHOICE_PAD);
        // "Choisir le matériau" measures about 125 DIPs.
        let m = dropdown_width(125.0, MATERIAL_PAD, MATERIAL_W, 220.0);
        assert!(m - MATERIAL_PAD >= 125.0, "the material gets {} DIPs", m - MATERIAL_PAD);
        // English values keep the design widths, a huge value stops at the cap.
        assert_eq!(dropdown_width(150.0, CHOICE_PAD, CHOICE_W, 360.0), CHOICE_W);
        assert_eq!(dropdown_width(98.0, MATERIAL_PAD, MATERIAL_W, 220.0), MATERIAL_W);
        assert_eq!(dropdown_width(900.0, CHOICE_PAD, CHOICE_W, 360.0), 360.0);
        // A narrow window caps below the design width: the design width wins.
        assert_eq!(dropdown_width(232.0, CHOICE_PAD, 200.0, 150.0), 200.0);
    }
}
