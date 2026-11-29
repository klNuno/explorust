//! The view mode a new folder view starts in.
//!
//! Windows' File Explorer shows This PC as tiles: each drive with its capacity bar and its
//! free space line. The browser carries the previous view's mode into the next folder, so This
//! PC gets tiles when its view is created and the next folder gets back the mode the browser
//! had before This PC: the detour leaves the other folders' views as they were.

/// A folder view's mode (a `FOLDERVIEWMODE` value) and its icon size in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub view: i32,
    pub icon_size: i32,
}

/// `FVM_TILE` with 48 px icons: what Windows 11 gives This PC by default.
pub const THIS_PC: Mode = Mode { view: 6, icon_size: 48 };

/// The mode a tab's browser had before it showed This PC.
#[derive(Default)]
pub struct Carry(Option<Mode>);

impl Carry {
    /// A folder view was created in `current` mode: the mode to set on it, if it must change.
    pub fn view_created(&mut self, this_pc: bool, current: Mode) -> Option<Mode> {
        if this_pc {
            self.0.get_or_insert(current);
            return (current != THIS_PC).then_some(THIS_PC);
        }
        self.0.take().filter(|&before| before != current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DETAILS: Mode = Mode { view: 4, icon_size: 16 };
    const LARGE: Mode = Mode { view: 1, icon_size: 96 };

    #[test]
    fn this_pc_opens_as_tiles() {
        let mut carry = Carry::default();
        assert_eq!(carry.view_created(true, DETAILS), Some(THIS_PC));
    }

    #[test]
    fn this_pc_already_in_tiles_is_left_alone() {
        let mut carry = Carry::default();
        assert_eq!(carry.view_created(true, THIS_PC), None);
    }

    #[test]
    fn the_next_folder_gets_back_the_mode_before_this_pc() {
        let mut carry = Carry::default();
        carry.view_created(true, LARGE);
        // The browser carried the tiles into the next folder.
        assert_eq!(carry.view_created(false, THIS_PC), Some(LARGE));
        // Once restored, folders keep whatever the browser gives them.
        assert_eq!(carry.view_created(false, DETAILS), None);
    }

    #[test]
    fn a_folder_the_browser_did_not_carry_tiles_into_is_left_alone() {
        let mut carry = Carry::default();
        carry.view_created(true, DETAILS);
        assert_eq!(carry.view_created(false, DETAILS), None);
    }

    #[test]
    fn showing_this_pc_twice_keeps_the_first_mode() {
        let mut carry = Carry::default();
        carry.view_created(true, DETAILS);
        carry.view_created(true, THIS_PC);
        assert_eq!(carry.view_created(false, THIS_PC), Some(DETAILS));
    }

    #[test]
    fn other_folders_are_never_changed() {
        let mut carry = Carry::default();
        assert_eq!(carry.view_created(false, DETAILS), None);
        assert_eq!(carry.view_created(false, THIS_PC), None);
    }
}
