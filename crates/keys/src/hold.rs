//! Keys held back for a moment (`Command::HoldKeys`). A panel that closes gives the foreground back
//! to the app before it: what the user types meanwhile is meant for that app, and would reach
//! nobody. The hook keeps those keys and sends them again, in order, once the foreground is where
//! they belong, or by itself after `LIMIT_MS`.

/// The longest a key waits.
#[cfg(windows)]
const LIMIT_MS: u32 = 1000;

const HOOK_UP: u32 = 0x80;

/// Whether a key held back ends the hold: the way out (Ctrl+Alt+Shift+F12) cannot wait, and its
/// modifiers may be held back too, so any F12 sends all of them on.
fn ends(vk: u32, flags: u32) -> bool {
    vk == crate::chords::VK_F12 && flags & HOOK_UP == 0
}

/// What types a key of the hook again (`KBDLLHOOKSTRUCT` to `KEYBDINPUT`): virtual key, scan code
/// and flags.
fn again(vk: u32, scan: u32, flags: u32) -> (u16, u16, u32) {
    const HOOK_EXTENDED: u32 = 0x01;
    const EXTENDED: u32 = 0x01;
    const UP: u32 = 0x02;
    const UNICODE: u32 = 0x04;
    /// A character typed by a program: the scan code is the character, and there is no key.
    const PACKET: u32 = 0xE7;
    let up = if flags & HOOK_UP != 0 { UP } else { 0 };
    if vk == PACKET {
        return (0, scan as u16, UNICODE | up);
    }
    (vk as u16, scan as u16, up | if flags & HOOK_EXTENDED != 0 { EXTENDED } else { 0 })
}

#[cfg(windows)]
pub(crate) use win::*;

#[cfg(windows)]
mod win {
    use super::{LIMIT_MS, again, ends};
    use std::cell::{Cell, RefCell};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, SendInput, VIRTUAL_KEY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{KBDLLHOOKSTRUCT, KillTimer, SetTimer};

    // The hook thread's own.
    thread_local! {
        /// The timer that ends the hold; 0 when no key is held back.
        static TIMER: Cell<usize> = const { Cell::new(0) };
        static KEYS: RefCell<Vec<INPUT>> = const { RefCell::new(Vec::new()) };
        /// Retained scratch buffer swapped with `KEYS` on `end()` so both keep capacity across
        /// cycles and `take()` inside WH_KEYBOARD_LL never allocates.
        static SCRATCH: RefCell<Vec<INPUT>> = const { RefCell::new(Vec::new()) };
    }

    const INITIAL_CAPACITY: usize = 32;

    /// Keeps the key when keys are held back.
    pub fn take(kb: &KBDLLHOOKSTRUCT) -> bool {
        if TIMER.get() == 0 {
            return false;
        }
        let (vk, scan, flags) = again(kb.vkCode, kb.scanCode, kb.flags.0);
        KEYS.with(|k| k.borrow_mut().push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: KEYBD_EVENT_FLAGS(flags), ..Default::default() } },
        }));
        if ends(kb.vkCode, kb.flags.0) {
            // Posted: this hook must return before its key can be typed again.
            crate::hook::hold_keys(false);
        }
        true
    }

    /// Whether `timer` is the end of the hold.
    pub fn over(timer: usize) -> bool {
        timer != 0 && timer == TIMER.get()
    }

    pub fn start() {
        KEYS.with(|k| {
            let mut k = k.borrow_mut();
            if k.capacity() < INITIAL_CAPACITY {
                let need = INITIAL_CAPACITY.saturating_sub(k.len());
                k.reserve(need);
            }
        });
        // SAFETY: a timer of this thread, set again when it already runs.
        TIMER.set(unsafe { SetTimer(None, TIMER.get(), LIMIT_MS, None) });
        if TIMER.get() == 0 {
            // Nothing would end this hold: the keys of the one before go on now.
            end();
        }
    }

    /// Ends the hold and types the keys again. They come back through the hook, which now lets
    /// them do what they always do.
    pub fn end() {
        let timer = TIMER.replace(0);
        if timer != 0 {
            // SAFETY: the timer set above.
            let _ = unsafe { KillTimer(None, timer) };
        }
        let empty = KEYS.with(|k| k.borrow().is_empty());
        if empty {
            return;
        }
        // Swap out of `KEYS` before `SendInput` so `KEYS` is unborrowed if anything re-enters.
        SCRATCH.with(|s| {
            let mut scratch = s.borrow_mut();
            scratch.clear();
            KEYS.with(|k| std::mem::swap(&mut *k.borrow_mut(), &mut *scratch));
            // SAFETY: a slice of initialised inputs.
            let sent = unsafe { SendInput(&scratch, size_of::<INPUT>() as i32) };
            if sent as usize != scratch.len() {
                crate::hook::log_line(&format!("held keys: {sent} of {} events sent on", scratch.len()));
            }
            scratch.clear();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{again, ends};

    #[test]
    fn a_held_key_is_typed_again_as_it_was() {
        assert_eq!(again(0x0D, 0x1C, 0x00), (0x0D, 0x1C, 0), "Enter down");
        assert_eq!(again(0x0D, 0x1C, 0x80), (0x0D, 0x1C, 2), "Enter up");
        assert_eq!(again(0x27, 0x4D, 0x01), (0x27, 0x4D, 1), "the right arrow, not the 6 of the keypad");
        assert_eq!(again(0x27, 0x4D, 0x11), (0x27, 0x4D, 1), "typed by a program");
        assert_eq!(again(0xE7, 0xE9, 0x10), (0, 0xE9, 4), "a character without a key");
        assert_eq!(again(0xE7, 0xE9, 0x90), (0, 0xE9, 6));
    }

    #[test]
    fn the_way_out_does_not_wait_for_the_end_of_the_hold() {
        assert!(ends(0x7B, 0x00));
        assert!(ends(0x7B, 0x20), "with Alt down");
        assert!(!ends(0x7B, 0x80), "F12 up");
        assert!(!ends(0x41, 0x00));
    }
}
