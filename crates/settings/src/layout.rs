//! Pure control widths of the Settings pages, so a translated value never clips.

/// Design width of an option dropdown (Taskbar and Start pages), and the room its value text
/// does not get: 10 DIPs on the left, the chevron and its gap on the right.
pub const CHOICE_W: f32 = 250.0;
pub const CHOICE_PAD: f32 = 40.0;
/// The material dropdown of the Appearance page: 144 DIPs, the value from 9 DIPs in, the chevron
/// box 24 DIPs from the right edge, a 7 DIP gap before it.
pub const MATERIAL_W: f32 = 144.0;
pub const MATERIAL_CHEVRON: f32 = 24.0;
pub const MATERIAL_PAD: f32 = 40.0;
/// Room an open option list keeps around its values: 16 DIPs on the left, 12 on the right.
pub const LIST_PAD: f32 = 28.0;

/// Width of a dropdown whose widest value measures `widest` DIPs (DirectWrite): the design width
/// `base`, or wider so that value fits beside its padding `pad`, never past `max`.
pub fn dropdown_width(widest: f32, pad: f32, base: f32, max: f32) -> f32 {
    (widest.max(0.0).ceil() + pad).max(base).min(max.max(base))
}

/// Widths of an option dropdown and of its open list: the control fits the value it shows, so a
/// long choice that is not selected does not take the row label's room; the list fits every choice.
pub fn choice_widths(shown: f32, widest: f32, base: f32, max: f32) -> (f32, f32) {
    let control = dropdown_width(shown, CHOICE_PAD, base, max);
    (control, (widest.max(0.0).ceil() + LIST_PAD).max(control).max(200.0))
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

    #[test]
    fn the_material_value_stops_before_the_chevron() {
        // The value starts 9 DIPs in; it must end 6 DIPs or more before the chevron box.
        assert!(MATERIAL_W - MATERIAL_PAD + 9.0 <= MATERIAL_W - MATERIAL_CHEVRON - 6.0, "the value runs to {} of {}", MATERIAL_W - MATERIAL_PAD + 9.0, MATERIAL_W - MATERIAL_CHEVRON);
    }

    #[test]
    fn a_long_choice_not_shown_leaves_the_label_its_room() {
        // "Toutes les barres des tâches" (about 172 DIPs) shown, a 330 DIP choice in the list.
        let (control, list) = choice_widths(172.0, 330.0, CHOICE_W, 360.0);
        assert_eq!(control, CHOICE_W, "the control grew for a value it does not show");
        assert!(list - LIST_PAD >= 330.0, "the open list gives the long choice {} DIPs", list - LIST_PAD);
        // The shown value still fits.
        let (control, _) = choice_widths(232.0, 232.0, CHOICE_W, 360.0);
        assert!(control - CHOICE_PAD >= 232.0);
    }
}
