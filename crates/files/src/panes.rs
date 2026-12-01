//! Which browser owns the navigation pane when folder search overlays the items view.

pub fn show_navigation(enabled: bool, results_browser: bool) -> bool {
    enabled && !results_browser
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_preference_applies_only_to_the_folder_browser() {
        assert!(show_navigation(true, false));
        assert!(!show_navigation(false, false));
        assert!(!show_navigation(true, true));
    }
}
