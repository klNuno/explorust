//! The colour roles a surface draws with, resolved once from a window's settled plan: the
//! background, the text, the selection pair and the accent. Outside High Contrast each role is
//! the surface's own recipe colour; in High Contrast it is the system colour Windows gives it
//! (`COLOR_WINDOW`, `COLOR_WINDOWTEXT`, `COLOR_HIGHLIGHT`, `COLOR_HIGHLIGHTTEXT`).
//!
//! A surface names the role of what it draws ([`Roles::role_or`], [`Roles::selection`]) and
//! passes that colour straight to its brush. A colour still written in the recipe goes through
//! [`Roles::ink`], which decides its role from the recipe alone ([`classify`]) and never compares
//! it with the system palette: a recipe white over a white High Contrast window is text, not
//! the window colour.

use super::material::{Plan, theme_base};

/// Straight RGBA, channels and alpha in 0..1.
pub type Rgba = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Background,
    Text,
    SelectionBackground,
    SelectionText,
    Accent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roles {
    pub background: Rgba,
    pub text: Rgba,
    pub selection_background: Rgba,
    pub selection_text: Rgba,
    pub accent: Rgba,
    /// High Contrast is on: the roles are the system colours and every recipe colour maps to one.
    pub contrast: bool,
    /// The recipe the surface's own colours were made for (light ink on a dark fill).
    pub dark: bool,
}

fn opaque((r, g, b): (u8, u8, u8)) -> Rgba {
    [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]
}

impl Roles {
    /// The roles of one settled plan.
    pub fn of(plan: &Plan) -> Roles {
        match plan.contrast {
            Some(hc) => Roles {
                background: opaque(hc.window),
                text: opaque(hc.text),
                selection_background: opaque(hc.highlight),
                selection_text: opaque(hc.highlight_text),
                accent: opaque(hc.highlight),
                contrast: true,
                dark: plan.dark,
            },
            None => Roles::recipe(plan.dark),
        }
    }

    /// Windows 11's own colours for a dark or light surface.
    pub fn recipe(dark: bool) -> Roles {
        let (text, accent) = if dark {
            ([1.0, 1.0, 1.0, 1.0], opaque((0x60, 0xCD, 0xFF)))
        } else {
            ([0.0, 0.0, 0.0, 0.896], opaque((0x00, 0x5F, 0xB8)))
        };
        Roles {
            background: opaque(theme_base(dark)),
            text,
            selection_background: opaque((0x00, 0x78, 0xD4)),
            selection_text: [1.0, 1.0, 1.0, 1.0],
            accent,
            contrast: false,
            dark,
        }
    }

    pub fn get(&self, role: Role) -> Rgba {
        match role {
            Role::Background => self.background,
            Role::Text => self.text,
            Role::SelectionBackground => self.selection_background,
            Role::SelectionText => self.selection_text,
            Role::Accent => self.accent,
        }
    }

    /// `role`'s system colour in High Contrast, the surface's own `recipe` colour otherwise.
    /// Already resolved: the caller passes it straight to its brush.
    pub fn role_or(&self, role: Role, recipe: Rgba) -> Rgba {
        if self.contrast { self.get(role) } else { recipe }
    }

    /// The selection's fill and the text drawn on it, resolved: the system selection pair in
    /// High Contrast, the surface's own `fill` and `text` otherwise. Text outside the selection
    /// keeps [`Role::Text`].
    pub fn selection(&self, fill: Rgba, text: Rgba) -> (Rgba, Rgba) {
        (self.role_or(Role::SelectionBackground, fill), self.role_or(Role::SelectionText, text))
    }

    /// A colour written in the surface's recipe, in its role's colour while High Contrast is on
    /// ([`classify`]; a faint overlay is dropped); unchanged otherwise.
    pub fn ink(&self, c: Rgba) -> Rgba {
        if !self.contrast || c[3] <= 0.0 {
            return c;
        }
        match classify(c, self.dark) {
            Some(role) => self.get(role),
            None => [c[0], c[1], c[2], 0.0],
        }
    }
}

/// The role a recipe colour plays, from the recipe alone. `None`: a faint overlay (hover,
/// pressed, divider, control fill: alpha below 0.2), which no system colour keeps legible (a
/// surface that knows its selection draws [`Roles::selection`] itself). A saturated colour
/// (accent, focus line, close button) is the accent; a colour near the recipe's own fill is the
/// background; any other (text, dimmed or disabled text, glyphs, lines) is the text.
pub fn classify(c: Rgba, dark: bool) -> Option<Role> {
    let [r, g, b, a] = c;
    if a < 0.2 {
        return None;
    }
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    if max - min > 0.25 {
        return Some(Role::Accent);
    }
    let fill = f32::from(theme_base(dark).0) / 255.0;
    Some(if ((r + g + b) / 3.0 - fill).abs() < 0.3 { Role::Background } else { Role::Text })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::material::{Contrast, Env, Kind, plan};
    use crate::style::Material;

    /// High Contrast Desert (light) and Aquatic (dark), Windows 11's own values.
    const DESERT: Contrast = Contrast { window: (0xFF, 0xFA, 0xEF), text: (0x3D, 0x3D, 0x3D), highlight: (0x90, 0x39, 0x09), highlight_text: (0xFF, 0xF5, 0xE3) };
    const AQUATIC: Contrast = Contrast { window: (0x20, 0x20, 0x20), text: (0xFF, 0xFF, 0xFF), highlight: (0x8E, 0xE3, 0xF0), highlight_text: (0x26, 0x3B, 0x50) };
    /// Palettes whose window colour is exactly a recipe's ink: white window and black text (the
    /// dark recipe's white ink), black window and white text (the light recipe's black ink).
    const WHITE: Contrast = Contrast { window: (0xFF, 0xFF, 0xFF), text: (0, 0, 0), highlight: (0x37, 0x00, 0x6E), highlight_text: (0xFF, 0xFF, 0xFF) };
    const BLACK: Contrast = Contrast { window: (0, 0, 0), text: (0xFF, 0xFF, 0xFF), highlight: (0xFF, 0xFF, 0xFF), highlight_text: (0, 0, 0) };

    fn roles(hc: Contrast, dark: bool) -> Roles {
        let env = Env { dark, transparency: true, battery_saver: false, high_contrast: Some(hc) };
        Roles { dark, ..Roles::of(&plan(Material::Acrylic, 40, Kind::Popup, env)) }
    }

    #[test]
    fn recipe_ink_that_equals_a_system_colour_still_takes_its_own_role() {
        // The menu's white ink over a white window is the black window text.
        let white = roles(WHITE, true);
        assert_eq!(white.ink([1.0, 1.0, 1.0, 1.0]), opaque(WHITE.text));
        assert_eq!(white.ink([1.0, 1.0, 1.0, 0.36]), opaque(WHITE.text));
        // The light recipe's black ink over a black window is the white window text.
        let black = roles(BLACK, false);
        assert_eq!(black.ink([0.0, 0.0, 0.0, 0.896]), opaque(BLACK.text));
        assert_eq!(black.ink([0.0, 0.0, 0.0, 1.0]), opaque(BLACK.text));
        // The recipe's own fill is the window colour in both.
        assert_eq!(white.ink(opaque(theme_base(true))), opaque(WHITE.window));
        assert_eq!(black.ink(opaque(theme_base(false))), opaque(BLACK.window));
    }

    #[test]
    fn high_contrast_recolours_text_fills_and_accents_with_the_system_colours() {
        let accent = [96.0 / 255.0, 205.0 / 255.0, 1.0, 1.0];
        let hover = [1.0, 1.0, 1.0, 0.0605];
        let control = [30.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 0.85];
        for hc in [DESERT, AQUATIC, WHITE, BLACK] {
            let dark = roles(hc, true);
            assert_eq!(dark.ink([1.0, 1.0, 1.0, 1.0]), opaque(hc.text));
            assert_eq!(roles(hc, false).ink([0.0, 0.0, 0.0, 0.896]), opaque(hc.text));
            assert_eq!(dark.ink(accent), opaque(hc.highlight));
            assert_eq!(dark.ink(control), opaque(hc.window));
            assert_eq!(dark.ink(hover)[3], 0.0);
            // Disabled text (36 %) stays readable.
            assert_eq!(dark.ink([1.0, 1.0, 1.0, 0.36]), opaque(hc.text));
            assert_eq!(dark.ink([0.5, 0.5, 0.5, 0.0])[3], 0.0);
            // Roles already resolved are what the surface passes straight to its brush.
            assert_eq!(dark.role_or(Role::SelectionText, [1.0; 4]), opaque(hc.highlight_text));
            assert_eq!(dark.role_or(Role::Background, [1.0; 4]), opaque(hc.window));
        }
        // Outside High Contrast every colour is the recipe's own.
        let plain = Roles::recipe(true);
        assert_eq!(plain.ink(accent), accent);
        assert_eq!(plain.role_or(Role::Text, [0.5, 0.5, 0.5, 1.0]), [0.5, 0.5, 0.5, 1.0]);
    }

    #[test]
    fn selected_text_is_the_highlight_text_over_the_highlight() {
        // A black window with white text, a white highlight and black highlight text.
        let black = roles(BLACK, true);
        let (fill, text) = black.selection([0.0, 0.47, 0.83, 0.75], [1.0, 1.0, 1.0, 1.0]);
        assert_eq!((fill, text), (opaque(BLACK.highlight), opaque(BLACK.highlight_text)));
        assert_ne!(fill, text, "selected text is never drawn in its own fill");
        // The rest of the text keeps the window text.
        assert_eq!(black.ink([1.0, 1.0, 1.0, 1.0]), opaque(BLACK.text));
        for hc in [DESERT, AQUATIC, WHITE] {
            assert_eq!(roles(hc, true).selection([0.0; 4], [1.0; 4]), (opaque(hc.highlight), opaque(hc.highlight_text)));
        }
        // Outside High Contrast the surface keeps its own pair.
        let own = ([0.0, 0.47, 0.83, 0.75], [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(Roles::recipe(true).selection(own.0, own.1), own);
    }
}
