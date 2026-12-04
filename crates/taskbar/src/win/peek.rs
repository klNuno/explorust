//! DWM live preview of an existing window, without moving or activating it.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_EXCLUDED_FROM_PEEK, DwmSetWindowAttribute};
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

/// Keeps one of our windows on screen through a live preview. DWM fades every top-level window
/// except the previewed one, the shell window and the windows marked `DWMWA_EXCLUDED_FROM_PEEK`;
/// explorust's shell window is the immersive host's hidden window, so the bar and the thumbnail
/// flyout are marked when they are created (as Cairo's ManagedShell does for its appbars and its
/// thumbnail window). Other popups (tray overflow, tooltips, toolbar tips) are not: they fade.
pub(super) fn keep(hwnd: HWND) {
    let on = BOOL::from(true);
    // SAFETY: our own window; the attribute is a BOOL read during the call.
    let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_EXCLUDED_FROM_PEEK, (&raw const on).cast(), size_of::<BOOL>() as u32) };
}
