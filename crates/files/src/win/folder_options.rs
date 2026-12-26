//! The folder options of the View menu. They are Windows' own, for every window of every program:
//! extensions, hidden items and check boxes in the shell state, compact view in Explorer's key.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Shell::{
    SHELLSTATEA, SHGetSetSettings, SHSetValueW, SSF_AUTOCHECKSELECT, SSF_MASK, SSF_SHOWALLOBJECTS, SSF_SHOWEXTENSIONS,
};
use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SendNotifyMessageW, WM_SETTINGCHANGE};
use windows_core::{PCWSTR, w};

const ADVANCED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
const COMPACT: PCWSTR = w!("UseCompactMode");
/// The area `WM_SETTINGCHANGE` names when the shell state changed.
pub const AREA: PCWSTR = w!("ShellState");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Compact,
    CheckBoxes,
    Extensions,
    Hidden,
}

impl Choice {
    /// The flag, and its bit in the first or the second bit field of `SHELLSTATE`.
    fn state(self) -> Option<(SSF_MASK, bool, i32)> {
        match self {
            Choice::Compact => None,
            Choice::Hidden => Some((SSF_SHOWALLOBJECTS, false, 1 << 0)),
            Choice::Extensions => Some((SSF_SHOWEXTENSIONS, false, 1 << 1)),
            Choice::CheckBoxes => Some((SSF_AUTOCHECKSELECT, true, 1 << 3)),
        }
    }

    pub fn on(self) -> bool {
        let Some((flag, second, bit)) = self.state() else { return compact() };
        let mut state = SHELLSTATEA::default();
        // SAFETY: fills a local; the bit fields are read through copies, the struct is packed.
        unsafe { SHGetSetSettings(Some(&mut state), flag, false) };
        let field = if second { state._bitfield2 } else { state._bitfield1 };
        field & bit != 0
    }

    pub fn set(self, on: bool) {
        match self.state() {
            Some((flag, second, bit)) => {
                let mut state = SHELLSTATEA::default();
                let field = if on { bit } else { 0 };
                if second {
                    state._bitfield2 = field;
                } else {
                    state._bitfield1 = field;
                }
                // SAFETY: reads a local; only the flag's bit is taken.
                unsafe { SHGetSetSettings(Some(&mut state), flag, true) };
            }
            None => {
                let value = u32::from(on);
                // SAFETY: writes a local's four bytes.
                unsafe {
                    let _ = SHSetValueW(HKEY_CURRENT_USER, ADVANCED, COMPACT, REG_DWORD.0,
                        Some((&value as *const u32).cast()), size_of::<u32>() as u32);
                }
            }
        }
        // SAFETY: a message with a static string, told to every window without waiting.
        unsafe {
            let _ = SendNotifyMessageW(HWND(HWND_BROADCAST.0), WM_SETTINGCHANGE, WPARAM(0), LPARAM(AREA.0 as isize));
        }
    }
}

/// Whether the text of a `WM_SETTINGCHANGE` names the shell state.
pub fn is_change(lp: LPARAM) -> bool {
    // SAFETY: Windows gives null or a string it carried into this process.
    lp.0 != 0 && unsafe { PCWSTR(lp.0 as *const u16).to_string() }.is_ok_and(|area| area == "ShellState")
}

fn compact() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: fills a local of the size given.
    let read = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, ADVANCED, COMPACT, RRF_RT_REG_DWORD, None, Some((&mut value as *mut u32).cast()), Some(&mut size))
    };
    read.is_ok() && value != 0
}
