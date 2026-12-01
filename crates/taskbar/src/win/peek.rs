//! DWM live preview of an existing window, without moving or activating it.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_core::{BOOL, HRESULT, PCSTR, w};

type ActivateLivePreview = unsafe extern "system" fn(BOOL, HWND, HWND, u32, usize) -> HRESULT;
const ACTIVATE_LIVE_PREVIEW: PCSTR = PCSTR(113 as *const u8);
const PEEK_WINDOW: u32 = 3;

pub(super) fn set(popup: HWND, window: Option<HWND>) -> bool {
    // SAFETY: dwmapi is already loaded by the thumbnail renderer. Ordinal 113 is
    // DwmpActivateLivePreview on Windows 11; this interface is optional.
    unsafe {
        let Ok(dwm) = GetModuleHandleW(w!("dwmapi.dll")) else { return false };
        let Some(export) = GetProcAddress(dwm, ACTIVATE_LIVE_PREVIEW) else { return false };
        let preview: ActivateLivePreview = std::mem::transmute(export);
        preview(window.is_some().into(), window.unwrap_or_default(), popup, PEEK_WINDOW, 0).is_ok()
    }
}
