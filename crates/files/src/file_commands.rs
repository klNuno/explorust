//! Shortcuts for commands handled by the window chrome.

pub fn new_folder_shortcut(in_chrome: bool, ctrl: bool, shift: bool, alt: bool) -> bool {
    in_chrome && ctrl && shift && !alt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_folder_shortcut_leaves_other_modifiers_and_native_items_alone() {
        assert!(new_folder_shortcut(true, true, true, false));
        assert!(!new_folder_shortcut(false, true, true, false));
        assert!(!new_folder_shortcut(true, true, false, false));
        assert!(!new_folder_shortcut(true, true, true, true));
    }
}
