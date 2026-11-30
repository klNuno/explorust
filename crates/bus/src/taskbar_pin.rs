//! Start sends an AppsFolder ID to the taskbar's command window.

use crate::{Owner, target};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_COPYDATA,
};

const PIN: usize = 0x45585001;
const UNPIN: usize = 0x45585002;
const MAX_APP_ID: usize = 4096;

pub fn send(sender: HWND, app: &str, pin: bool) -> bool {
    let Some(hwnd) = target(Owner::Taskbar) else {
        return false;
    };
    if app.is_empty() || app.len() > MAX_APP_ID {
        return false;
    }
    let data = COPYDATASTRUCT {
        dwData: if pin { PIN } else { UNPIN },
        cbData: app.len() as u32,
        lpData: app.as_ptr().cast_mut().cast(),
    };
    let mut accepted = 0;
    // SAFETY: WM_COPYDATA marshals the bounded byte slice for the duration of this send.
    unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(sender.0 as usize),
            LPARAM(&data as *const _ as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            200,
            Some(&mut accepted),
        )
    }
    .0 != 0 && accepted == 1
}

/// # Safety
/// Call only while handling WM_COPYDATA, with its original lParam.
pub unsafe fn receive(param: LPARAM) -> Option<(String, bool)> {
    let data = unsafe { (param.0 as *const COPYDATASTRUCT).as_ref()? };
    let pin = match data.dwData {
        PIN => true,
        UNPIN => false,
        _ => return None,
    };
    let len = data.cbData as usize;
    if len == 0 || len > MAX_APP_ID || data.lpData.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data.lpData.cast(), len) };
    let app = std::str::from_utf8(bytes).ok()?;
    (!app.contains('\0')).then(|| (app.to_owned(), pin))
}
