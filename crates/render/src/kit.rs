//! The look shared by explorust's own panels (Start, clipboard history, emoji): a dark ground, one
//! raised pane, and a single highlight in the user's accent colour. Sizes are in DIPs.

/// Straight RGBA, channels and alpha in 0..1.
pub type Rgba = [f32; 4];

const fn white(alpha: f32) -> Rgba {
    [1.0, 1.0, 1.0, alpha]
}

pub const TEXT: Rgba = white(1.0);
/// A second line, a path, a glyph at rest.
pub const TEXT_SECOND: Rgba = white(0.72);
/// Group headings, placeholders.
pub const TEXT_FAINT: Rgba = white(0.52);
/// The pane that holds the content, over the window's material.
pub const PANE: Rgba = white(0.055);
/// The page shown, in a rail of pages.
pub const CURRENT: Rgba = white(0.09);

/// What floats over the content: a button's name, a list of choices. Opaque, to stay readable on it.
pub const FLOATING: Rgba = [0.17, 0.17, 0.18, 1.0];
pub const FLOATING_EDGE: Rgba = white(0.1);

pub const PANE_RADIUS: f32 = 10.0;
pub const CARD_RADIUS: f32 = 10.0;
pub const ROW_RADIUS: f32 = 8.0;
/// Between the window's edge and the pane.
pub const INSET: f32 = 8.0;

pub const UI_FONT: &str = "Segoe UI Variable Text";
pub const DISPLAY_FONT: &str = "Segoe UI Variable Display";
pub const ICON_FONT: &str = "Segoe Fluent Icons";

/// The highlight's fill for an accent colour. The same share of any accent over the dark ground
/// keeps white text readable on it, a yellow one included.
pub fn highlight((r, g, b): (u8, u8, u8)) -> Rgba {
    let channel = |c: u8| f32::from(c) / 255.0;
    [channel(r), channel(g), channel(b), 0.44]
}

/// `COLORREF` order (`0xAABBGGRR`), as Windows stores the accent colour.
pub const fn accent_from_abgr(v: u32) -> (u8, u8, u8) {
    (v as u8, (v >> 8) as u8, (v >> 16) as u8)
}

/// The accent colour the user picked in Settings, Windows' blue by default.
#[cfg(windows)]
pub fn accent() -> (u8, u8, u8) {
    accent_from_abgr(crate::style::accent_setting().unwrap_or(0xFFD4_7800))
}

/// "Animation effects" in Settings > Accessibility: off, surfaces move at once.
#[cfg(windows)]
pub fn animations() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut on = windows_core::BOOL(1);
    // SAFETY: writes a BOOL into a local.
    let read = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    read.is_err() || on.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast of white text over `fill` on the panel's dark ground.
    fn contrast_with_white(fill: Rgba) -> f32 {
        let ground = 8.0 / 255.0;
        let linear = |c: f32| if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        let mix = |c: f32| linear(c * fill[3] + ground * (1.0 - fill[3]));
        let light = 0.2126 * mix(fill[0]) + 0.7152 * mix(fill[1]) + 0.0722 * mix(fill[2]);
        1.05 / (light + 0.05)
    }

    #[test]
    fn white_text_stays_readable_on_every_windows_accent() {
        for accent in [(0x00, 0x78, 0xD4), (0xFF, 0xB9, 0x00), (0x6B, 0x69, 0xD6), (0x10, 0x89, 0x3E), (0xFF, 0xFF, 0xFF)] {
            let ratio = contrast_with_white(highlight(accent));
            assert!(ratio >= 4.5, "{accent:?}: {ratio:.1}");
        }
    }

    #[test]
    fn the_accent_is_read_in_colorref_order() {
        assert_eq!(accent_from_abgr(0xFFD4_7800), (0x00, 0x78, 0xD4));
    }
}
