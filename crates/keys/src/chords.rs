//! Which key does what: the Win chords, the keys of an open Alt+Tab and the guard's escape key.
//! Plain logic, tested on any OS.

use bus::{Command, ShellAction, yielded};

pub const VK_TAB: u32 = 0x09;
pub const VK_RETURN: u32 = 0x0D;
pub const VK_SHIFT: u32 = 0x10;
pub const VK_CTRL: u32 = 0x11;
pub const VK_ALT: u32 = 0x12;
pub const VK_ESC: u32 = 0x1B;
pub const VK_LEFT: u32 = 0x25;
pub const VK_UP: u32 = 0x26;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_DOWN: u32 = 0x28;
pub const VK_DELETE: u32 = 0x2E;
pub const VK_LWIN: u32 = 0x5B;
pub const VK_RWIN: u32 = 0x5C;
pub const VK_F12: u32 = 0x7B;
pub const VK_LSHIFT: u32 = 0xA0;
pub const VK_RSHIFT: u32 = 0xA1;
pub const VK_LCTRL: u32 = 0xA2;
pub const VK_RCTRL: u32 = 0xA3;
pub const VK_LALT: u32 = 0xA4;
pub const VK_RALT: u32 = 0xA5;
pub const VK_A: u32 = 0x41;
pub const VK_COMMA: u32 = 0xBC;

/// dwExtraInfo of the keys the hook injects (masked key ups, the shell's Win+A), so it lets them
/// pass without counting them as typed.
pub const OWN_INPUT: usize = 0x6578_706C;

/// Win+A as the keys host sends it for the shell (`bus::Command::WinA`): (virtual key, key up).
/// Marked `OWN_INPUT`, so the hook passes every event on; unmarked, Win+A is no chord of ours
/// either (`win_chord`), so it would still reach Windows' quick settings host.
pub const WIN_A: [(u32, bool); 4] = [(VK_LWIN, false), (VK_A, false), (VK_A, true), (VK_LWIN, true)];

/// The command a key sends while Win is held, with its argument. Shell actions (Win+R, Win+I and
/// the like) go to explorust's own window as `Command::ShellAction`. Win+Alt chords are Windows'
/// own (Game Bar, HDR, mic mute) except Win+Alt+number, a button's jump list, and Win+Alt+D, the
/// clock's flyout, which is the notification center with its calendar on Windows 11.
pub fn win_chord(vk: u32, ctrl: bool, shift: bool, alt: bool) -> Option<(Command, isize)> {
    let action = |a: ShellAction| (Command::ShellAction, a as isize);
    let slot = (0x30..=0x39).contains(&vk).then(|| if vk == 0x30 { 10 } else { (vk - 0x30) as isize });
    if alt {
        return match slot {
            _ if ctrl || shift => None,
            Some(slot) => Some((Command::TaskbarNthMenu, slot)),
            None => (vk == 0x44).then_some((Command::NotificationCenter, 0)),
        };
    }
    if let Some(slot) = slot {
        let command = match (ctrl, shift) {
            (false, false) => Command::TaskbarNth,
            (false, true) => Command::TaskbarNthNew,
            (true, false) => Command::TaskbarNthRecent,
            (true, true) => Command::TaskbarNthAdmin,
        };
        return Some((command, slot));
    }
    if ctrl {
        return Some(match vk {
            0x44 => (Command::DesktopNew, 0),     // Ctrl+Win+D
            VK_LEFT => (Command::DesktopSwitch, -1), // Ctrl+Win+Left
            VK_RIGHT => (Command::DesktopSwitch, 1), // Ctrl+Win+Right
            0x73 => (Command::DesktopClose, 0),   // Ctrl+Win+F4
            _ => return None,
        });
    }
    if shift {
        return match vk {
            0x4D => Some((Command::DesktopRestore, 0)), // Win+Shift+M
            0x53 => Some(action(ShellAction::ScreenClip)), // Win+Shift+S
            _ => None,
        };
    }
    Some(match vk {
        0x53 | 0x51 => (Command::Search, 0),      // S and Q
        VK_COMMA => (Command::DesktopPeek, 1),
        VK_TAB => (Command::TaskView, 0),         // Tab
        0x4E => (Command::NotificationCenter, 0), // N
        // Win+A stays with Windows' own quick settings host until the notify part answers it.
        0x58 => (Command::WinX, 0),                             // X
        0x54 => (Command::TaskbarFocus, 0),                     // T
        0x42 => (Command::TrayFocus, 0),                        // B
        0x45 => (Command::FilesOpen, 0),                        // E
        0x44 => (Command::ShowDesktop, 0),                     // D
        0x4D => (Command::DesktopMinimize, 0),                 // M
        0x5A => (Command::SnapLayouts, 0),                      // Z
        0x56 => (Command::ClipboardHistory, 0),                 // V
        0xBE | 0xBA => (Command::EmojiPanel, 0),                // . and ;
        0x52 => action(ShellAction::RunDialog),                 // R
        0x49 => action(ShellAction::Settings),                  // I
        0x55 => action(ShellAction::EaseOfAccess),              // U
        0x50 => action(ShellAction::Projection),                // P
        0x4B => action(ShellAction::Connect),                   // K
        0x13 => action(ShellAction::About),                     // Pause
        _ => return None,
    })
}

/// The kind of key a Win chord is for another shell program (`bus::yielded`), 0 for the chords none
/// of them answers.
#[cfg(any(windows, test))]
pub(crate) fn yielded_chord(vk: u32, ctrl: bool, shift: bool, alt: bool) -> u32 {
    match vk {
        _ if ctrl || alt => 0,
        0x31..=0x39 => yielded::WIN_CHORDS,
        _ if shift => 0,
        0x42 | 0x51 | 0x53 => yielded::WIN_CHORDS, // B, Q and S
        0x4E => yielded::NOTIFICATIONS,            // N
        0x56 => yielded::CLIPBOARD,                // V
        _ => 0,
    }
}

/// What a key does while Alt+Tab is open.
pub fn switcher_key(vk: u32) -> Option<(Command, isize)> {
    Some(match vk {
        VK_ESC => (Command::SwitcherCancel, 0),
        VK_RETURN => (Command::SwitcherCommit, 0),
        VK_LEFT => (Command::SwitcherMove, 0),
        VK_RIGHT => (Command::SwitcherMove, 1),
        VK_UP => (Command::SwitcherMove, 2),
        VK_DOWN => (Command::SwitcherMove, 3),
        VK_DELETE => (Command::SwitcherClose, 0),
        _ => return None,
    })
}

#[cfg(any(windows, test))]
pub(crate) fn switcher_tab(vk: u32, alt_flag: bool, alt_tracked: bool, ctrl: bool, shift: bool) -> Option<isize> {
    if vk != VK_TAB || !(alt_flag || ctrl && alt_tracked) {
        return None;
    }
    let direction = if shift { bus::SWITCHER_BACK } else { 0 };
    let mode = if ctrl { bus::SWITCHER_PERSISTENT } else { 0 };
    Some(direction | mode)
}

/// Ctrl+Esc, the Start key of a keyboard without a Windows key.
pub fn opens_start(vk: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
    vk == VK_ESC && ctrl && !shift && !alt
}

/// Commands that open Start or Search: keys typed right after the chord are held until Start
/// takes the foreground (or the 1000 ms safety timer ends the hold).
pub fn holds_for_start(cmd: Command) -> bool {
    matches!(cmd, Command::StartToggle | Command::Search)
}

/// Ctrl+Alt+Shift+F12: the guard's escape to plain explorer.
pub fn is_escape(vk: u32, ctrl: bool, alt: bool, shift: bool) -> bool {
    vk == VK_F12 && ctrl && alt && shift
}

/// Whether this press of the escape is left to the guard's own hotkey, which decides if it was the
/// welcome's rehearsal. `asked`: the welcome asks for one. `left`: when a press was last left.
/// `held`: when F12 was last seen down in such a press, 0 once it is up. In milliseconds.
///
/// Any program can ask, and the guard's hotkey may be dead: a second press is never left.
pub fn left_to_guard(asked: bool, left: u64, held: u64, now: u64) -> bool {
    // The key repeats, a second after it went down at most: still the same press.
    let repeats = held != 0 && now.saturating_sub(held) <= 1_000;
    repeats || asked && (left == 0 || now.saturating_sub(left) >= 10_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_shell_program_only_gets_the_chords_it_answers() {
        let plain = |c: char| yielded_chord(c as u32, false, false, false);
        for c in ['1', '9', 'B', 'Q', 'S'] {
            assert_eq!(plain(c), yielded::WIN_CHORDS, "Win+{c}");
        }
        assert_eq!((plain('N'), plain('V')), (yielded::NOTIFICATIONS, yielded::CLIPBOARD));
        for c in ['0', 'A', 'D', 'E', 'I', 'M', 'R', 'T', 'X', 'Z'] {
            assert_eq!(plain(c), 0, "Win+{c} stays ours");
        }
        let with = |c: char, ctrl, shift, alt| yielded_chord(c as u32, ctrl, shift, alt);
        assert_eq!(with('3', false, true, false), yielded::WIN_CHORDS, "Win+Shift+3");
        for chord in [with('3', true, false, false), with('3', false, false, true), with('S', false, true, false), with('V', true, false, false)] {
            assert_eq!(chord, 0, "Ctrl, Alt and Win+Shift+S");
        }
    }

    #[test]
    fn desktop_chords_distinguish_toggle_minimize_and_restore() {
        assert_eq!(win_chord(0x44, false, false, false), Some((Command::ShowDesktop, 0)));
        assert_eq!(win_chord(0x4D, false, false, false), Some((Command::DesktopMinimize, 0)));
        assert_eq!(win_chord(0x4D, false, true, false), Some((Command::DesktopRestore, 0)));
    }

    #[test]
    fn modified_taskbar_numbers_address_the_same_slot() {
        assert_eq!(win_chord(0x35, false, true, false), Some((Command::TaskbarNthNew, 5)));
        assert_eq!(win_chord(0x35, true, false, false), Some((Command::TaskbarNthRecent, 5)));
        assert_eq!(win_chord(0x35, true, true, false), Some((Command::TaskbarNthAdmin, 5)));
        assert_eq!(win_chord(0x35, false, true, true), None);
        assert_eq!(win_chord(0x30, true, false, false), Some((Command::TaskbarNthRecent, 10)));
        assert_eq!(win_chord(0x32, false, false, true), Some((Command::TaskbarNthMenu, 2)));
        assert_eq!(win_chord(0x30, false, false, true), Some((Command::TaskbarNthMenu, 10)));
        assert_eq!(win_chord(0x32, true, false, true), None);
    }

    #[test]
    fn ctrl_esc_alone_opens_start() {
        assert!(opens_start(VK_ESC, true, false, false));
        assert!(!opens_start(VK_ESC, false, false, false));
        assert!(!opens_start(VK_ESC, true, true, false), "Ctrl+Shift+Esc is the Task Manager");
        assert!(!opens_start(VK_ESC, true, false, true));
        assert!(!opens_start(VK_TAB, true, false, false));
    }

    #[test]
    fn ctrl_alt_tab_uses_tracked_alt_and_requests_a_persistent_switcher() {
        assert_eq!(switcher_tab(VK_TAB, true, true, false, false), Some(0));
        assert_eq!(switcher_tab(VK_TAB, false, true, true, true), Some(3));
        assert_eq!(switcher_tab(VK_TAB, false, false, true, false), None);
    }

    #[test]
    fn shell_actions_go_to_the_shell() {
        assert_eq!(win_chord(0x52, false, false, false), Some((Command::ShellAction, ShellAction::RunDialog as isize)));
        assert_eq!(win_chord(0x49, false, false, false), Some((Command::ShellAction, ShellAction::Settings as isize)));
        assert_eq!(win_chord(0x53, false, true, false), Some((Command::ShellAction, ShellAction::ScreenClip as isize)));
        for vk in 0..=0xFF {
            for (ctrl, shift) in [(false, false), (true, false), (false, true)] {
                if let Some((Command::ShellAction, a)) = win_chord(vk, ctrl, shift, false) {
                    assert!(ShellAction::from_isize(a).is_some(), "Win+{vk:#x} sends an unknown action {a}");
                }
            }
        }
    }

    #[test]
    fn chords() {
        assert_eq!(win_chord(0x53, false, false, false), Some((Command::Search, 0)));
        assert_eq!(win_chord(0x51, false, false, false), Some((Command::Search, 0)));
        assert_eq!(win_chord(VK_COMMA, false, false, false), Some((Command::DesktopPeek, 1)));
        assert_eq!(win_chord(0x45, false, false, false), Some((Command::FilesOpen, 0)));
        assert_eq!(win_chord(0x35, false, false, false), Some((Command::TaskbarNth, 5)));
        assert_eq!(win_chord(VK_LEFT, true, false, false), Some((Command::DesktopSwitch, -1)));
        assert_eq!(win_chord(0x41, false, false, false), None, "Win+A stays with Windows");
        assert_eq!(win_chord(0x45, false, true, false), None);
        assert_eq!(win_chord(0x44, false, false, true), Some((Command::NotificationCenter, 0)), "Win+Alt+D is the clock flyout");
        assert_eq!(win_chord(0x44, false, false, false), Some((Command::ShowDesktop, 0)));
        assert_eq!(win_chord(0x42, false, false, true), None, "Win+Alt+B stays with Windows");
        assert_eq!(switcher_key(VK_DELETE), Some((Command::SwitcherClose, 0)));
        assert_eq!(switcher_key(0x41), None);
    }

    #[test]
    fn the_shells_win_a_is_win_down_a_tap_win_up_and_no_chord_of_ours() {
        assert_eq!(WIN_A.map(|(vk, _)| vk), [VK_LWIN, VK_A, VK_A, VK_LWIN]);
        assert_eq!(WIN_A.map(|(_, up)| up), [false, false, true, true]);
        assert_eq!(win_chord(VK_A, false, false, false), None);
    }

    #[test]
    fn start_and_search_commands_hold_early_keys() {
        assert!(holds_for_start(Command::StartToggle));
        assert!(holds_for_start(Command::Search));
        assert!(!holds_for_start(Command::FilesOpen));
        assert!(!holds_for_start(Command::TaskbarNth));
        assert!(!holds_for_start(Command::SwitcherNext));
    }

    #[test]
    fn escape_needs_all_three() {
        assert!(is_escape(VK_F12, true, true, true));
        assert!(!is_escape(VK_F12, true, true, false));
        assert!(!is_escape(0x7A, true, true, true));
    }

    #[test]
    fn one_press_at_most_is_left_to_the_guard() {
        assert!(!left_to_guard(false, 0, 0, 50_000), "nobody asks");
        assert!(left_to_guard(true, 0, 0, 50_000));
        assert!(left_to_guard(false, 50_000, 50_000, 50_900), "the same press, held down");
        assert!(!left_to_guard(true, 50_000, 0, 50_300), "a second press");
        assert!(!left_to_guard(true, 50_000, 50_000, 51_001), "a second press, the key up was lost");
        assert!(left_to_guard(true, 50_000, 0, 60_000));
    }
}
