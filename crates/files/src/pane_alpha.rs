//! Windows' dark panes moved onto the Files window's backdrop pixel by pixel.
//!
//! In a frame extended over the whole client, DWM composes the client as premultiplied BGRA.
//! The items view, its column header and the status bar paint their dark theme fill (#191919,
//! #1C1C1C) with GDI, which leaves alpha 0: DWM adds the fill over the material, a lighter list
//! than the chrome. The scrollbars paint an opaque #171717 track. After a pane paints, its
//! pixels are read back and the pane's own fill is taken out of each one ("colour to alpha"):
//! the fill becomes fully transparent, text and the selection keep their colour over whatever
//! the backdrop is, with the alpha that blends them as the theme drew them over the fill. The
//! header band is the same fill drawn opaque, the frame has a darker gutter: both are cleared.

/// How a pane paints, which tells fresh pixels from ones already moved onto the backdrop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    /// GDI fill and text: fresh pixels have alpha 0 and a colour; a moved pixel has alpha or is 0.
    Gdi,
    /// Theme parts (scrollbars): fresh pixels are opaque; a moved pixel is not, or is exact.
    Themed,
}

/// A native pane of the browser and the fill its dark theme paints under everything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pane {
    pub paint: Paint,
    /// The theme's fill as `[blue, green, red]`, the DIB byte order.
    pub fill: [u8; 3],
    /// A second flat colour the pane paints with GDI around its children, cleared outright.
    pub gutter: Option<[u8; 3]>,
    /// The pane's scrollbars sit in its non-client area (the navigation tree).
    pub nonclient: bool,
}

const fn grey(v: u8) -> [u8; 3] {
    [v, v, v]
}

/// DarkMode_ItemsView fill of the items view and its column header.
pub const ITEMS: Pane = Pane { paint: Paint::Gdi, fill: grey(0x19), gutter: None, nonclient: false };
/// The browser frame's fill under the status bar, and around its panes.
pub const FRAME: Pane = Pane { paint: Paint::Gdi, fill: grey(0x1C), gutter: Some(grey(0x13)), nonclient: false };
/// DarkMode_Explorer scrollbar track, a control of its own.
pub const SCROLLBAR: Pane = Pane { paint: Paint::Themed, fill: grey(0x17), gutter: None, nonclient: false };
/// The navigation tree: its client is already on the backdrop (GDI black), its scrollbar is not.
pub const TREE: Pane = Pane { paint: Paint::Themed, fill: grey(0x17), gutter: None, nonclient: true };

/// The pane a child window of the browser is, from its class and its parent's class.
pub fn pane_of(class: &str, parent: &str) -> Option<Pane> {
    match (class, parent) {
        ("DirectUIHWND", "SHELLDLL_DefView") => Some(ITEMS),
        ("DirectUIHWND", "DUIViewWndClassName") => Some(FRAME),
        ("SysHeader32", _) => Some(ITEMS),
        ("ScrollBar", _) => Some(SCROLLBAR),
        ("SysTreeView32", _) => Some(TREE),
        _ => None,
    }
}

/// One pixel `[b, g, r, a]` as the pane painted it, moved onto the backdrop as premultiplied
/// BGRA. Pixels already moved, and pixels the pane drew with alpha of their own (icons), stay.
pub fn clear(px: [u8; 4], pane: Pane) -> [u8; 4] {
    let rgb = [px[0], px[1], px[2]];
    // The fill itself, drawn opaque too (the items view's column header band), and the gutter.
    if (rgb == pane.fill && (px[3] == 0 || px[3] == 255)) || (Some(rgb) == pane.gutter && px[3] == 0) {
        return [0, 0, 0, 0];
    }
    let fresh = match pane.paint {
        Paint::Gdi => px[3] == 0 && px[..3] != [0, 0, 0],
        Paint::Themed => px[3] == 255,
    };
    if !fresh {
        return px;
    }
    // The smallest alpha that explains the pixel as some colour over the fill.
    let mut alpha = 0f32;
    for (&p, &f) in px[..3].iter().zip(&pane.fill) {
        let (p, f) = (p as f32, f as f32);
        let a = if p > f { (p - f) / (255.0 - f) } else if p < f { (f - p) / f } else { 0.0 };
        alpha = alpha.max(a);
    }
    let a8 = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    if a8 == 0 {
        return [0, 0, 0, 0];
    }
    let mut out = [0, 0, 0, a8];
    for i in 0..3 {
        // Premultiplied colour: the pixel minus the fill seen through it, never above alpha.
        let c = px[i] as f32 - (1.0 - alpha) * pane.fill[i] as f32;
        out[i] = (c.round().clamp(0.0, 255.0) as u8).min(a8);
    }
    out
}

/// [`clear`] over a buffer of BGRA pixels.
pub fn clear_all(pixels: &mut [u8], pane: Pane) {
    for px in pixels.chunks_exact_mut(4) {
        let out = clear([px[0], px[1], px[2], px[3]], pane);
        px.copy_from_slice(&out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What DWM shows for a premultiplied pixel over a backdrop colour.
    fn over(px: [u8; 4], backdrop: u8) -> [u8; 3] {
        let a = px[3] as f32 / 255.0;
        [0, 1, 2].map(|i| (px[i] as f32 + backdrop as f32 * (1.0 - a)).round().min(255.0) as u8)
    }

    #[test]
    fn the_theme_fill_shows_the_backdrop_exactly() {
        for (pane, fill) in [(ITEMS, 0x19), (FRAME, 0x1C)] {
            assert_eq!(clear([fill, fill, fill, 0], pane), [0, 0, 0, 0]);
            for backdrop in [0x20, 0x54, 0xD3] {
                assert_eq!(over(clear([fill, fill, fill, 0], pane), backdrop), [backdrop; 3]);
            }
        }
        assert_eq!(clear([0x17, 0x17, 0x17, 255], SCROLLBAR), [0, 0, 0, 0]);
        assert_eq!(clear([0x17, 0x17, 0x17, 255], TREE), [0, 0, 0, 0]);
    }

    #[test]
    fn white_text_stays_white_and_its_edges_blend_like_the_theme_drew_them() {
        assert_eq!(clear([255, 255, 255, 0], ITEMS), [255, 255, 255, 255]);
        // Half covered: halfway between the fill and white.
        let half = clear([140, 140, 140, 0], ITEMS);
        assert_eq!(half[3], 128);
        // Over the fill itself the theme's own look comes back.
        assert_eq!(over(half, 0x19), [140, 140, 140]);
        // Over a lighter material the edge is lighter too, not a dark halo.
        assert!(over(half, 0x54)[0] > 140);
    }

    #[test]
    fn the_selection_fill_keeps_its_colour_over_the_fill() {
        // A blue-grey selection rectangle drawn by GDI over the items view.
        let sel = clear([0x77, 0x5A, 0x40, 0], ITEMS);
        assert!(sel[3] > 0);
        let back = over(sel, 0x19);
        for (got, want) in back.iter().zip([0x77, 0x5A, 0x40]) {
            assert!(got.abs_diff(want) <= 1, "{back:?}");
        }
    }

    #[test]
    fn icons_and_pixels_already_moved_stay_as_they_are() {
        // An icon pixel drawn with its own alpha.
        assert_eq!(clear([10, 200, 30, 255], ITEMS), [10, 200, 30, 255]);
        assert_eq!(clear([5, 100, 15, 128], ITEMS), [5, 100, 15, 128]);
        // A second pass changes nothing.
        for px in [[0x19, 0x19, 0x19, 0], [140, 140, 140, 0], [255, 255, 255, 0], [0x77, 0x5A, 0x40, 0]] {
            let once = clear(px, ITEMS);
            assert_eq!(clear(once, ITEMS), once, "{px:?}");
        }
        for px in [[0x17, 0x17, 0x17, 255], [0x60, 0x60, 0x60, 255], [255, 255, 255, 255]] {
            let once = clear(px, SCROLLBAR);
            assert_eq!(clear(once, SCROLLBAR), once, "{px:?}");
        }
    }

    #[test]
    fn a_scrollbar_thumb_stays_visible() {
        let thumb = clear([0x60, 0x60, 0x60, 255], SCROLLBAR);
        assert!(thumb[3] > 0);
        assert_eq!(over(thumb, 0x17), [0x60; 3]);
    }

    #[test]
    fn panes_are_told_apart_by_their_class_and_parent() {
        assert_eq!(pane_of("DirectUIHWND", "SHELLDLL_DefView"), Some(ITEMS));
        assert_eq!(pane_of("DirectUIHWND", "DUIViewWndClassName"), Some(FRAME));
        assert_eq!(pane_of("SysHeader32", "CtrlNotifySink"), Some(ITEMS));
        assert_eq!(pane_of("ScrollBar", "CtrlNotifySink"), Some(SCROLLBAR));
        assert_eq!(pane_of("SysTreeView32", "NamespaceTreeControl"), Some(TREE));
        assert_eq!(pane_of("CtrlNotifySink", "DirectUIHWND"), None);
        assert_eq!(pane_of("Edit", "SysTreeView32"), None);
    }

    #[test]
    fn the_column_header_fill_drawn_opaque_shows_the_backdrop_too() {
        // The items view draws its header band as opaque #191919 (g1 readback, 924 x 24 opaque).
        assert_eq!(clear([0x19, 0x19, 0x19, 255], ITEMS), [0, 0, 0, 0]);
        // Other opaque pixels are the pane's own art (icons, the divider) and stay.
        assert_eq!(clear([0x2B, 0x2B, 0x2B, 255], ITEMS), [0x2B, 0x2B, 0x2B, 255]);
    }

    #[test]
    fn the_frame_gutter_beside_the_navigation_pane_is_cleared_too() {
        // The frame paints #131313 around its panes and #1C1C1C under the status bar.
        assert_eq!(clear([0x13, 0x13, 0x13, 0], FRAME), [0, 0, 0, 0]);
        assert_eq!(clear([0x1C, 0x1C, 0x1C, 0], FRAME), [0, 0, 0, 0]);
    }

    #[test]
    fn a_buffer_is_cleared_pixel_by_pixel() {
        let mut buf = [0x19, 0x19, 0x19, 0, 255, 255, 255, 0];
        clear_all(&mut buf, ITEMS);
        assert_eq!(buf, [0, 0, 0, 0, 255, 255, 255, 255]);
    }
}
