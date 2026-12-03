//! Media and volume keys with explorust as the shell. A key the foreground app leaves unhandled
//! becomes `WM_APPCOMMAND`, then `HSHELL_APPCOMMAND` to the shell hook windows, and the shell acts
//! on it as Explorer does: transport keys go to the current media session (the one Windows'
//! media flyout controls), volume keys change the default output.

/// `FAPPCOMMAND_MASK`: the device bits in the high word of the APPCOMMAND lParam.
const DEVICE_MASK: u16 = 0xf000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    PlayPause,
    Play,
    Pause,
    Next,
    Previous,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Volume {
    Up,
    Down,
    Mute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Media(Media),
    Volume(Volume),
}

/// What the shell does for an `HSHELL_APPCOMMAND` whose lParam is the `WM_APPCOMMAND` lParam
/// (command in the high word, under the device bits). None: not the shell's (browser keys,
/// mail, and so on stay with the app).
pub fn action(lparam: isize) -> Option<Action> {
    let command = ((lparam as usize >> 16) as u16) & !DEVICE_MASK;
    Some(match command {
        8 => Action::Volume(Volume::Mute),
        9 => Action::Volume(Volume::Down),
        10 => Action::Volume(Volume::Up),
        11 => Action::Media(Media::Next),
        12 => Action::Media(Media::Previous),
        13 => Action::Media(Media::Stop),
        14 => Action::Media(Media::PlayPause),
        46 => Action::Media(Media::Play),
        47 => Action::Media(Media::Pause),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// lParam as DefWindowProc builds it: command and device in the high word, keys in the low.
    fn lp(command: u16, device: u16) -> isize {
        (((command | device) as usize) << 16) as isize
    }

    #[test]
    fn transport_keys_go_to_the_media_session() {
        const FAPPCOMMAND_KEY: u16 = 0;
        const FAPPCOMMAND_OEM: u16 = 0x1000;
        assert_eq!(action(lp(14, FAPPCOMMAND_KEY)), Some(Action::Media(Media::PlayPause)));
        assert_eq!(action(lp(14, FAPPCOMMAND_OEM)), Some(Action::Media(Media::PlayPause)));
        assert_eq!(action(lp(11, 0)), Some(Action::Media(Media::Next)));
        assert_eq!(action(lp(12, 0)), Some(Action::Media(Media::Previous)));
        assert_eq!(action(lp(13, 0)), Some(Action::Media(Media::Stop)));
        assert_eq!(action(lp(46, 0)), Some(Action::Media(Media::Play)));
        assert_eq!(action(lp(47, 0)), Some(Action::Media(Media::Pause)));
    }

    #[test]
    fn volume_keys_change_the_default_output() {
        assert_eq!(action(lp(10, 0)), Some(Action::Volume(Volume::Up)));
        assert_eq!(action(lp(9, 0x8000)), Some(Action::Volume(Volume::Down)));
        assert_eq!(action(lp(8, 0)), Some(Action::Volume(Volume::Mute)));
    }

    #[test]
    fn other_commands_stay_with_the_app() {
        assert_eq!(action(lp(1, 0x8000)), None); // APPCOMMAND_BROWSER_BACKWARD from a mouse
        assert_eq!(action(lp(2, 0)), None);
        assert_eq!(action(lp(15, 0)), None); // APPCOMMAND_LAUNCH_MAIL
        assert_eq!(action(0), None);
    }
}
