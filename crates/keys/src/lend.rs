//! Keys given to a window that does not have the foreground (`Command::LendKeys`). The emoji panel
//! types in the app in front, so it leaves that app there: an app that loses the foreground drops
//! the characters it had not handled yet, and closes the field a file is renamed in. The hook posts
//! the keys to the panel instead (`bus::MSG_LENT_KEY`), and the app sees none of them.

const VK_PACKET: u32 = 0xE7;

/// The modifiers down when a key comes.
#[derive(Clone, Copy, Default)]
pub struct Held {
    pub win: bool,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

/// Whether a key is the panel's. The modifiers go on, so that Windows and the hook know them, and so
/// does what the user means for the shell or the computer: its chords, Alt+Tab, the function and
/// media keys, the keys of an input method.
fn ours(vk: u32, held: Held) -> bool {
    match vk {
        // Shift+F10 is the menu key.
        0x79 => held.shift && !held.ctrl && !held.alt && !held.win,
        // Modifiers and locks, input methods, Print Screen, Win and Sleep, F1 to F24, the locks
        // again, left and right modifiers, browser and media keys.
        0x10..=0x12 | 0x14 | 0x15..=0x1A | 0x1C..=0x1F | 0x2C | 0x5B | 0x5C | 0x5F | 0x70..=0x87 | 0x90 | 0x91 | 0xA0..=0xB7 => false,
        // Ctrl+Alt+Tab, Ctrl+Escape and Ctrl+Shift+Escape.
        0x09 if held.alt => false,
        0x1B if held.ctrl => false,
        // AltGr is Ctrl and Alt.
        _ => !held.win && (held.ctrl || !held.alt),
    }
}

/// What becomes of a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    /// It goes on as if nothing was lent.
    On,
    /// Nobody gets it.
    Nobody,
    Panel { repeat: bool },
}

/// The keys the panel got and that are still down: the app must not see them come up, nor repeat
/// once the panel is closed.
#[derive(Default)]
struct Down(Vec<u32>);

impl Down {
    fn fate(&mut self, vk: u32, down: bool, held: Held, lent: bool) -> Fate {
        if vk == VK_PACKET {
            // A character a program typed: one down and one up each, all with this key.
            return match (lent && ours(vk, held), down) {
                (true, true) => Fate::Panel { repeat: false },
                (true, false) => Fate::Nobody,
                (false, _) => Fate::On,
            };
        }
        let known = self.0.contains(&vk);
        match (down, known) {
            (false, true) => {
                self.0.retain(|k| *k != vk);
                Fate::Nobody
            }
            (false, false) => Fate::On,
            (true, _) if lent && ours(vk, held) => {
                if !known {
                    self.0.push(vk);
                }
                Fate::Panel { repeat: known }
            }
            (true, true) => Fate::Nobody,
            (true, false) => Fate::On,
        }
    }
}

#[cfg(windows)]
pub(crate) use win::*;

#[cfg(windows)]
mod win {
    use super::{Down, Fate, Held};
    use crate::hold;
    use bus::LentKey;
    use std::cell::{Cell, RefCell};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{IsHungAppWindow, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, PostMessageW};

    // The hook thread's own.
    thread_local! {
        /// The window that gets the keys, 0 when none does.
        static WINDOW: Cell<isize> = const { Cell::new(0) };
        static DOWN: RefCell<Down> = RefCell::default();
    }

    fn post(window: isize, msg: u32, (wparam, lparam): (usize, isize)) -> bool {
        let window = HWND(window as _);
        // SAFETY: a query of, then a post to a window that may be gone (then it fails).
        unsafe { !IsHungAppWindow(window).as_bool() && PostMessageW(Some(window), msg, WPARAM(wparam), LPARAM(lparam)).is_ok() }
    }

    /// Gives the keys to `window` from now, or to nobody (0).
    pub fn to(window: isize) {
        let before = WINDOW.replace(window);
        if window == 0 && before != 0 {
            // Its last keys are still on their way to it, and it sends them on: what comes now waits
            // behind them.
            hold::start();
            if !post(before, bus::MSG_LENT_END, (0, 0)) {
                hold::end();
            }
        }
    }

    /// Keeps the key from the app in front when it is the panel's.
    pub fn take(kb: &KBDLLHOOKSTRUCT, down: bool, held: Held) -> bool {
        let window = WINDOW.get();
        let fate = DOWN.with(|d| d.borrow_mut().fate(kb.vkCode, down, held, window != 0));
        let Fate::Panel { repeat } = fate else { return fate == Fate::Nobody };
        let key = LentKey {
            vk: kb.vkCode as u16,
            scan: kb.scanCode as u16,
            extended: kb.flags.contains(LLKHF_EXTENDED),
            repeat,
            shift: held.shift,
            ctrl: held.ctrl,
            alt: held.alt,
        };
        if post(window, bus::MSG_LENT_KEY, key.pack()) {
            return true;
        }
        crate::hook::log_line("lent keys: the window is gone or does not answer, they go on");
        WINDOW.set(0);
        DOWN.with(|d| *d.borrow_mut() = Down::default());
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Held = Held { win: false, shift: false, ctrl: false, alt: false };
    const CTRL: Held = Held { ctrl: true, ..NONE };
    const ALT: Held = Held { alt: true, ..NONE };
    const SHIFT: Held = Held { shift: true, ..NONE };
    const ALT_GR: Held = Held { ctrl: true, ..ALT };

    #[test]
    fn the_panel_gets_what_drives_it_and_what_is_typed() {
        for vk in [0x41, 0x31, 0x20, 0x0D, 0x08, 0x09, 0x1B, 0x25, 0x2E, 0x5D, 0x60, 0xBE, VK_PACKET] {
            assert!(ours(vk, NONE), "{vk:#x}");
        }
        assert!(ours(0x79, SHIFT), "Shift+F10");
        assert!(ours(0x32, ALT_GR), "AltGr+2");
        assert!(ours(0x08, CTRL), "Ctrl+Backspace");
        assert!(ours(0x41, CTRL), "Ctrl+A would select the text the emoji goes in");
    }

    #[test]
    fn the_shell_and_the_computer_keep_their_keys() {
        for vk in [0x10, 0xA0, 0xA2, 0xA5, 0x5B, 0x14, 0x90, 0x2C, 0x79, 0x7B, 0xAE, 0xB3, 0x19] {
            assert!(!ours(vk, NONE), "{vk:#x}");
        }
        assert!(!ours(0x56, Held { win: true, ..NONE }), "Win+V");
        assert!(!ours(0x09, ALT), "Alt+Tab");
        assert!(!ours(0x09, ALT_GR), "Ctrl+Alt+Tab");
        assert!(!ours(0x73, ALT), "Alt+F4");
        assert!(!ours(0x7B, Held { shift: true, ..ALT_GR }), "Ctrl+Alt+Shift+F12");
        assert!(!ours(0x1B, Held { shift: true, ..CTRL }), "Ctrl+Shift+Escape");
    }

    #[test]
    fn a_key_of_the_panel_never_reaches_the_app_in_part() {
        let mut d = Down::default();
        assert_eq!(d.fate(0x1B, true, NONE, true), Fate::Panel { repeat: false });
        assert_eq!(d.fate(0x1B, true, NONE, true), Fate::Panel { repeat: true });
        // It closed the panel and is still held.
        assert_eq!(d.fate(0x1B, true, NONE, false), Fate::Nobody);
        assert_eq!(d.fate(0x1B, false, NONE, false), Fate::Nobody);
        assert_eq!(d.fate(0x1B, true, NONE, false), Fate::On);
        assert_eq!(d.fate(0x1B, false, NONE, false), Fate::On);
    }

    #[test]
    fn a_key_the_app_saw_go_down_comes_up_there() {
        let mut d = Down::default();
        assert_eq!(d.fate(0x41, true, NONE, false), Fate::On);
        assert_eq!(d.fate(0x41, false, NONE, true), Fate::On);
        assert_eq!(d.fate(0xA0, true, NONE, true), Fate::On);
        assert_eq!(d.fate(0xA0, false, SHIFT, true), Fate::On);
    }

    #[test]
    fn typed_characters_come_one_by_one() {
        let mut d = Down::default();
        for _ in 0..2 {
            assert_eq!(d.fate(VK_PACKET, true, NONE, true), Fate::Panel { repeat: false });
        }
        assert_eq!(d.fate(VK_PACKET, false, NONE, true), Fate::Nobody);
        assert_eq!(d.fate(VK_PACKET, true, NONE, false), Fate::On);
    }
}
