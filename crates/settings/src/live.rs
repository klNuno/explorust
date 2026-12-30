//! What a wallpaper app (Wallpaper Engine, Lively, frame-rust) draws on the desktop now: no file
//! holds it, so it is copied from the screen's own composition of the desktop.

use settings::blur::Picture;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    GdiFlush, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, FindWindowW, GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, SM_CXSCREEN,
    SM_CYSCREEN,
};
use windows_core::{BOOL, w};

/// The window as DWM composes it, DirectX included; without it such windows come out black.
const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);

/// The desktop of the primary display, its icons included, when a wallpaper app has a window in it.
pub fn desktop() -> Option<Picture> {
    // SAFETY: window queries, then a bitmap this function makes, draws into and frees.
    unsafe {
        let desktop = FindWindowW(w!("Progman"), None).ok()?;
        if !has_guest(desktop) {
            return None;
        }
        // It covers every display, and the primary one starts at 0, 0 of the same coordinates.
        let mut at = RECT::default();
        GetWindowRect(desktop, &mut at).ok()?;
        let (w, h) = (at.right - at.left, at.bottom - at.top);
        let (x, y) = (-at.left, -at.top);
        let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        if x < 0 || y < 0 || width <= 0 || height <= 0 || x + width > w || y + height > h {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let mut picture = None;
        if let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(dc, bitmap.into());
            if PrintWindow(desktop, dc, PW_RENDERFULLCONTENT).as_bool() {
                let _ = GdiFlush();
                let stride = w as usize * 4;
                let all = std::slice::from_raw_parts(bits as *const u8, stride * h as usize);
                let (left, line) = (x as usize * 4, width as usize * 4);
                let mut bgra = Vec::with_capacity(line * height as usize);
                for row in all.chunks_exact(stride).skip(y as usize).take(height as usize) {
                    bgra.extend_from_slice(&row[left..left + line]);
                }
                // Nothing but black: the app's window could not be copied.
                if bgra.as_chunks::<4>().0.iter().any(|px| px[..3] != [0; 3]) {
                    picture = Some(Picture { width: width as u32, height: height as u32, bgra });
                }
            }
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
        }
        let _ = DeleteDC(dc);
        picture
    }
}

/// Another process shows a window inside the desktop.
fn has_guest(desktop: HWND) -> bool {
    unsafe extern "system" fn look(window: HWND, state: LPARAM) -> BOOL {
        // SAFETY: `state` is the pair below, alive for the whole enumeration.
        let (own, found) = unsafe { &mut *(state.0 as *mut (u32, bool)) };
        // SAFETY: plain queries; a stale handle only fails them.
        *found = unsafe { owner(window) != *own && IsWindowVisible(window).as_bool() };
        (!*found).into()
    }
    // SAFETY: as above.
    unsafe {
        let mut state = (owner(desktop), false);
        let _ = EnumChildWindows(Some(desktop), Some(look), LPARAM(&raw mut state as isize));
        state.1
    }
}

unsafe fn owner(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: a plain query.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}
