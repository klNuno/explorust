//! The native panes around the items, and which browser owns them when folder search overlays
//! the items view.

/// The panes `ExplorerBrowser` draws, chosen when it builds its frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Panes {
    pub navigation: bool,
    pub preview: bool,
}

/// The pane on the right of the items, which a new window opens as the last one left it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Right {
    None,
    Details,
    Preview,
}

impl Right {
    /// Windows' own `DetailsContainer` value: details then preview, two little-endian numbers,
    /// 1 for a pane that shows and 2 for one that does not.
    pub fn from_bytes(bytes: &[u8]) -> Right {
        let shown = |at: usize| bytes.get(at..at + 4) == Some(&[1, 0, 0, 0]);
        match (shown(0), shown(4)) {
            (true, _) => Right::Details,
            (_, true) => Right::Preview,
            _ => Right::None,
        }
    }

    pub fn bytes(self) -> [u8; 8] {
        let state = |shown| if shown { 1 } else { 2 };
        [state(self == Right::Details), 0, 0, 0, state(self == Right::Preview), 0, 0, 0]
    }
}

pub fn show_navigation(enabled: bool, results_browser: bool) -> bool {
    enabled && !results_browser
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_right_pane_is_kept_as_windows_keeps_it() {
        for right in [Right::None, Right::Details, Right::Preview] {
            assert_eq!(Right::from_bytes(&right.bytes()), right);
        }
        assert_eq!(Right::Details.bytes(), [1, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(Right::from_bytes(&[]), Right::None);
        assert_eq!(Right::from_bytes(&[2, 0, 0, 0]), Right::None);
    }

    #[test]
    fn navigation_preference_applies_only_to_the_folder_browser() {
        assert!(show_navigation(true, false));
        assert!(!show_navigation(false, false));
        assert!(!show_navigation(true, true));
    }
}
