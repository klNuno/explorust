//! The language of explorust's own texts, and the notice of its change.

#[path = "../../lang.rs"]
mod shared;
pub use shared::*;

/// LANGIDs of the languages explorust ships.
pub const FRENCH: u16 = 0x040C;
pub const ENGLISH: u16 = 0x0409;

/// The area `WM_SETTINGCHANGE` names when the choice changed: every window hears that message
/// already, for the theme. One that keeps its texts reads them again.
pub const AREA: &str = "explorust.Language";

/// The language to draw in, as a LANGID.
#[cfg(windows)]
pub fn ui_language() -> u16 {
    if french() { FRENCH } else { ENGLISH }
}

/// Whether the text of a `WM_SETTINGCHANGE` names the language.
#[cfg(windows)]
pub fn is_change(lp: windows::Win32::Foundation::LPARAM) -> bool {
    // SAFETY: Windows gives null or a string it carried into this process.
    lp.0 != 0 && unsafe { windows::core::PCWSTR(lp.0 as *const u16).to_string() }.is_ok_and(|area| area == AREA)
}
