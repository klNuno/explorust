//! When a window that Windows' input flyout asked for in a shell band is made again in the
//! desktop band, and which of its windows opens a flyout. Pure, so the rules are tested on any
//! host; `win::input_switch_band` applies them.

/// `ZBID_DESKTOP`, the band every application window gets.
pub const DESKTOP_BAND: u32 = 1;
/// ERROR_ACCESS_DENIED: user32 keeps the shell bands for explorer.
const ACCESS_DENIED: u32 = 5;
/// ERROR_INVALID_PARAMETER: a child asked in a shell band under a parent in another band.
const INVALID_PARAMETER: u32 = 87;
const WS_CHILD: u32 = 0x4000_0000;

/// Whether a failed `CreateWindowInBand(band)` with this style and error is retried in the
/// desktop band: a top-level window the band was refused to, and a child whose parent got the
/// desktop band in its place (its band must match the parent's). Anything else fails as asked.
pub fn retry(band: u32, style: u32, error: u32) -> bool {
    if band == DESKTOP_BAND {
        return false;
    }
    error == ACCESS_DENIED || (error == INVALID_PARAMETER && style & WS_CHILD != 0)
}

/// Whether this `CreateWindowInBand(band)` opens a flyout (the click's, or Win+Space's popup), on
/// whose thread XAML is about to run: a top-level window in a shell band.
pub fn opens_flyout(band: u32, style: u32) -> bool {
    band > DESKTOP_BAND && style & WS_CHILD == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_top_level_window_in_a_shell_band_opens_a_flyout() {
        assert!(opens_flyout(3, 0x8000_0000));
        assert!(!opens_flyout(3, 0x4200_0000));
        assert!(!opens_flyout(DESKTOP_BAND, 0x8000_0000));
        assert!(!opens_flyout(0, 0x8000_0000));
    }

    #[test]
    fn a_refused_shell_band_moves_to_the_desktop_band() {
        assert!(retry(3, 0x8000_0000, ACCESS_DENIED));
    }

    #[test]
    fn a_child_of_a_moved_window_follows_its_parent() {
        assert!(retry(3, 0x4200_0000, INVALID_PARAMETER));
    }

    #[test]
    fn a_bad_top_level_window_still_fails() {
        assert!(!retry(3, 0x8000_0000, INVALID_PARAMETER));
    }

    #[test]
    fn a_desktop_band_failure_is_not_retried() {
        assert!(!retry(DESKTOP_BAND, 0x8000_0000, ACCESS_DENIED));
        assert!(!retry(DESKTOP_BAND, 0x4000_0000, INVALID_PARAMETER));
    }

    #[test]
    fn other_errors_are_left_alone() {
        assert!(!retry(3, 0x4000_0000, 1410));
        assert!(!retry(3, 0x8000_0000, 8));
    }
}
