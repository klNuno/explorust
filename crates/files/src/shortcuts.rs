//! File Explorer's shortcuts that act on the window rather than on its items.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    /// Ctrl+F, Ctrl+E, F3.
    Search,
    NewTab,
    /// Another window on the same folder.
    NewWindow,
    /// Ctrl+1 to Ctrl+8, counted from 0.
    Tab(usize),
    /// Ctrl+9.
    LastTab,
    FullScreen,
    PreviewPane,
    DetailsPane,
    /// Ctrl+Shift+E: the navigation pane opens down to the current folder.
    RevealInTree,
    /// Alt+Space.
    SystemMenu,
}

/// AltGr is Ctrl+Alt: it types characters (AltGr+E is the euro sign), so no Ctrl chord takes it.
pub fn shortcut(vk: u16, ctrl: bool, shift: bool, alt: bool) -> Option<Shortcut> {
    const F3: u16 = 0x72;
    const F11: u16 = 0x7A;
    const SPACE: u16 = 0x20;
    let key = u8::try_from(vk).ok().map(char::from)?;
    Some(match (ctrl, shift, alt) {
        (false, false, false) if vk == F3 => Shortcut::Search,
        (false, false, false) if vk == F11 => Shortcut::FullScreen,
        (true, false, false) => match key {
            'E' | 'F' => Shortcut::Search,
            'T' => Shortcut::NewTab,
            'N' => Shortcut::NewWindow,
            '1'..='8' => Shortcut::Tab(usize::from(key as u8 - b'1')),
            '9' => Shortcut::LastTab,
            _ => return None,
        },
        (true, true, false) if key == 'E' => Shortcut::RevealInTree,
        (false, false, true) if key == 'P' => Shortcut::PreviewPane,
        (false, true, true) if key == 'P' => Shortcut::DetailsPane,
        (false, false, true) if vk == SPACE => Shortcut::SystemMenu,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: (bool, bool, bool) = (false, false, false);
    const CTRL: (bool, bool, bool) = (true, false, false);
    const CTRL_SHIFT: (bool, bool, bool) = (true, true, false);
    const ALT: (bool, bool, bool) = (false, false, true);
    const ALT_GR: (bool, bool, bool) = (true, false, true);

    fn press(vk: u16, (ctrl, shift, alt): (bool, bool, bool)) -> Option<Shortcut> {
        shortcut(vk, ctrl, shift, alt)
    }

    #[test]
    fn digits_with_ctrl_pick_a_tab_and_nine_the_last_one() {
        assert_eq!(press(b'1'.into(), CTRL), Some(Shortcut::Tab(0)));
        assert_eq!(press(b'8'.into(), CTRL), Some(Shortcut::Tab(7)));
        assert_eq!(press(b'9'.into(), CTRL), Some(Shortcut::LastTab));
        assert_eq!(press(b'0'.into(), CTRL), None);
        assert_eq!(press(b'6'.into(), CTRL_SHIFT), None, "Ctrl+Shift+6 is the view's own Details");
    }

    #[test]
    fn shift_changes_what_a_ctrl_chord_does() {
        assert_eq!(press(b'E'.into(), CTRL), Some(Shortcut::Search));
        assert_eq!(press(b'E'.into(), CTRL_SHIFT), Some(Shortcut::RevealInTree));
        assert_eq!(press(b'T'.into(), CTRL), Some(Shortcut::NewTab));
        assert_eq!(press(b'T'.into(), CTRL_SHIFT), None);
        assert_eq!(press(b'N'.into(), CTRL), Some(Shortcut::NewWindow));
        assert_eq!(press(b'N'.into(), CTRL_SHIFT), None, "Ctrl+Shift+N is a new folder");
    }

    #[test]
    fn panes_full_screen_and_the_window_menu() {
        assert_eq!(press(0x7A, PLAIN), Some(Shortcut::FullScreen));
        assert_eq!(press(b'P'.into(), ALT), Some(Shortcut::PreviewPane));
        assert_eq!(press(b'P'.into(), (false, true, true)), Some(Shortcut::DetailsPane));
        assert_eq!(press(0x20, ALT), Some(Shortcut::SystemMenu));
        assert_eq!(press(b'P'.into(), PLAIN), None);
        assert_eq!(press(0x20, PLAIN), None);
    }

    #[test]
    fn alt_gr_types_its_character() {
        for key in *b"EFTN129P " {
            assert_eq!(press(key.into(), ALT_GR), None, "AltGr+{}", key as char);
        }
    }
}
