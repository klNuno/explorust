//! The view mode a new folder view starts in.
//!
//! The browser creates every view with the folder settings it was initialized with (Details).
//! Windows' File Explorer shows This PC as tiles instead: each drive with its capacity bar and
//! its free space line. Only This PC changes; every other folder keeps the mode it was given.

/// A folder view's mode (a `FOLDERVIEWMODE` value) and its icon size in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub view: i32,
    pub icon_size: i32,
}

/// `FVM_TILE` with 48 px icons: what Windows 11 gives This PC by default.
pub const THIS_PC: Mode = Mode { view: 6, icon_size: 48 };

/// A folder view was created in `current` mode: the mode to set on it, if it must change.
pub fn for_new_view(this_pc: bool, current: Mode) -> Option<Mode> {
    (this_pc && current != THIS_PC).then_some(THIS_PC)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DETAILS: Mode = Mode { view: 4, icon_size: 16 };

    #[test]
    fn this_pc_opens_as_tiles() {
        assert_eq!(for_new_view(true, DETAILS), Some(THIS_PC));
    }

    #[test]
    fn this_pc_already_in_tiles_is_left_alone() {
        assert_eq!(for_new_view(true, THIS_PC), None);
    }

    #[test]
    fn other_folders_keep_their_mode() {
        assert_eq!(for_new_view(false, DETAILS), None);
        assert_eq!(for_new_view(false, THIS_PC), None);
    }
}
