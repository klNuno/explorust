//! The details pane's colours and when it draws again. The pane is a layer of its own over the
//! frame: it paints with the frame's colour roles (the same settled plan as the chrome), so High
//! Contrast's window and text pair reach it too, and it stays opaque.

use render::style::roles::{Rgba, Roles};

/// What the pane paints with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub fill: Rgba,
    /// The 1 px line along its left edge.
    pub line: Rgba,
    pub text: Rgba,
    /// Property labels.
    pub dim: Rgba,
}

const fn grey(v: u8) -> Rgba {
    let c = v as f32 / 255.0;
    [c, c, c, 1.0]
}

/// The pane's own dark palette, or in High Contrast the frame's window colour under its window
/// text (line and labels too). Always opaque.
pub fn look(roles: &Roles) -> Look {
    let own = Look { fill: grey(31), line: grey(53), text: grey(240), dim: grey(182) };
    if !roles.contrast {
        return own;
    }
    let opaque = |[r, g, b, _]: Rgba| [r, g, b, 1.0];
    Look { fill: opaque(roles.background), line: opaque(roles.text), text: opaque(roles.text), dim: opaque(roles.text) }
}

/// What the pane last drew: the selection count, the item, and the frame's palette.
#[derive(Clone, Debug, PartialEq)]
pub struct Key<I> {
    pub selected: i32,
    pub item: I,
    pub roles: Roles,
}

/// Whether the pane draws again: a new selection, item or palette.
pub fn redraw<I: PartialEq>(last: Option<&Key<I>>, now: &Key<I>) -> bool {
    last != Some(now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::style::material::{Contrast, Plan, Route};

    const NIGHT_SKY: Contrast = Contrast { window: (0, 0, 0), text: (0xFF, 0xFF, 0xFF), highlight: (0xD6, 0xB4, 0xFD), highlight_text: (0x2B, 0x2B, 0x2B) };
    const DESERT: Contrast = Contrast { window: (0xFF, 0xFA, 0xEF), text: (0x3D, 0x3D, 0x3D), highlight: (0x90, 0x39, 0x09), highlight_text: (0xFF, 0xF5, 0xE3) };

    fn roles(contrast: Option<Contrast>) -> Roles {
        let base = contrast.map_or((0x20, 0x20, 0x20), |hc| hc.window);
        let plan = Plan { route: Route::Solid, base, alpha: 1.0, keep_active: false, dark: true, accent: 0, contrast };
        Roles::of(&plan)
    }

    #[test]
    fn the_details_pane_follows_the_frames_palette_and_stays_opaque() {
        for hc in [NIGHT_SKY, DESERT] {
            let l = look(&roles(Some(hc)));
            let rgb = |(r, g, b): (u8, u8, u8)| [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0];
            assert_eq!((l.fill, l.text, l.dim, l.line), (rgb(hc.window), rgb(hc.text), rgb(hc.text), rgb(hc.text)));
        }
        let own = look(&roles(None));
        assert_eq!((own.fill, own.text), (grey(31), grey(240)));
        for l in [own, look(&roles(Some(DESERT)))] {
            assert!([l.fill, l.line, l.text, l.dim].iter().all(|c| c[3] == 1.0), "opaque");
        }
    }

    #[test]
    fn a_palette_change_redraws_the_same_selection() {
        let before = Key { selected: 1, item: Some(7), roles: roles(None) };
        assert!(redraw(None, &before));
        assert!(!redraw(Some(&before), &before.clone()));
        let contrast = Key { roles: roles(Some(DESERT)), ..before.clone() };
        assert!(redraw(Some(&before), &contrast), "High Contrast turned on");
        let other = Key { roles: roles(Some(NIGHT_SKY)), ..contrast.clone() };
        assert!(redraw(Some(&contrast), &other), "another palette");
        assert!(redraw(Some(&before), &Key { selected: 2, ..before.clone() }));
    }
}
