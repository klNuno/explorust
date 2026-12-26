//! Shortcuts for commands handled by the window chrome.

/// Ctrl+Shift+N, with the N already matched. The view answers it itself in Explorer, not when it is
/// hosted; the box an item is renamed in keeps its keys.
pub fn new_folder_shortcut(renaming: bool, ctrl: bool, shift: bool, alt: bool) -> bool {
    !renaming && ctrl && shift && !alt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_folder_shortcut_leaves_other_modifiers_and_a_rename_alone() {
        assert!(new_folder_shortcut(false, true, true, false));
        assert!(!new_folder_shortcut(true, true, true, false));
        assert!(!new_folder_shortcut(false, true, false, false));
        assert!(!new_folder_shortcut(false, true, true, true));
    }
}
