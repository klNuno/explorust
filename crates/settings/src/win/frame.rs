//! The window's own title strip: Windows keeps the borders that resize it, the menu of the caption
//! and the snap layouts of the maximize button; the page is drawn up to the top.

use super::*;
use settings::layout::TITLE_H;
use windows::Win32::Graphics::Gdi::ScreenToClient;

/// The strip along the top that resizes the window, in DIPs.
const EDGE: f32 = 5.0;

fn button(code: usize) -> Option<Chrome> {
    match code as u32 {
        HTMINBUTTON => Some(Chrome::Minimize),
        HTMAXBUTTON => Some(Chrome::Maximize),
        HTCLOSE => Some(Chrome::Close),
        _ => None,
    }
}

/// Handles the messages of the window's frame; None leaves the message to the rest.
///
/// # Safety
/// Called by the window procedure, with the message it was given.
pub(super) unsafe fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    // SAFETY: the pointers of WM_NCCALCSIZE are the ones Windows gives with it; the rest are queries
    // and default handling of our own window.
    unsafe {
        Some(match msg {
            WM_NCCALCSIZE if wp.0 != 0 => {
                // Windows' left, right and bottom borders, without its caption.
                let params = lp.0 as *mut NCCALCSIZE_PARAMS;
                let top = (*params).rgrc[0].top;
                let r = DefWindowProcW(hwnd, msg, wp, lp);
                (*params).rgrc[0].top = top;
                if IsZoomed(hwnd).as_bool() {
                    let dpi = GetDpiForWindow(hwnd);
                    // A maximized window hangs over the screen by its border.
                    (*params).rgrc[0].top += GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                }
                r
            }
            // The acrylic stays on behind another window, as in the pages it is chosen from.
            WM_NCACTIVATE => DefWindowProcW(hwnd, msg, WPARAM(1), lp),
            WM_NCHITTEST => {
                let r = DefWindowProcW(hwnd, msg, wp, lp);
                if r.0 != HTCLIENT as isize {
                    return Some(r);
                }
                let mut p = POINT { x: i32::from(lp.0 as i16), y: i32::from((lp.0 >> 16) as i16) };
                let _ = ScreenToClient(hwnd, &mut p);
                let zoomed = IsZoomed(hwnd).as_bool();
                let code = with(|ui| {
                    let (x, y) = (p.x as f32 / ui.scale, p.y as f32 / ui.scale);
                    match ui.hit(x, y).map(|h| h.action) {
                        _ if y < EDGE && !zoomed => HTTOP,
                        Some(Action::Chrome(Chrome::Minimize)) => HTMINBUTTON,
                        Some(Action::Chrome(Chrome::Maximize)) => HTMAXBUTTON,
                        Some(Action::Chrome(Chrome::Close)) => HTCLOSE,
                        None if y < TITLE_H => HTCAPTION,
                        _ => HTCLIENT,
                    }
                });
                LRESULT(code.unwrap_or(HTCLIENT) as isize)
            }
            WM_NCMOUSEMOVE => {
                with(|ui| {
                    ui.track(true);
                    ui.hover(button(wp.0).map(Action::Chrome));
                });
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_NCMOUSELEAVE => {
                with(Window::left);
                LRESULT(0)
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if button(wp.0).is_some() => {
                with(|ui| {
                    ui.model.pressed = button(wp.0).map(Action::Chrome);
                    ui.redraw();
                });
                LRESULT(0)
            }
            WM_NCLBUTTONUP if button(wp.0).is_some() => {
                let action = button(wp.0).map(Action::Chrome);
                let after = with(|ui| if ui.model.pressed.take() == action { ui.activate(action?) } else { None }).flatten();
                input::run(hwnd, after);
                LRESULT(0)
            }
            // The default handling of the button down waits for the up and eats it.
            WM_NCRBUTTONDOWN if wp.0 as u32 == HTCAPTION => LRESULT(0),
            WM_NCRBUTTONUP if wp.0 as u32 == HTCAPTION => {
                menu(hwnd, POINT { x: i32::from(lp.0 as i16), y: i32::from((lp.0 >> 16) as i16) });
                LRESULT(0)
            }
            WM_SYSCOMMAND if wp.0 & 0xfff0 == SC_KEYMENU as usize => {
                // Alt+Space. Alt alone would look for a menu bar and freeze the window until the next key.
                if lp.0 == isize::from(b' ') {
                    let mut r = RECT::default();
                    let _ = GetWindowRect(hwnd, &mut r);
                    let k = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                    menu(hwnd, POINT { x: r.left + (8.0 * k) as i32, y: r.top + (TITLE_H * k) as i32 });
                }
                LRESULT(0)
            }
            _ => return None,
        })
    }
}

/// Dark menus, as the window is in both of Windows' themes: `SetPreferredAppMode`, which uxtheme
/// exports by number since Windows 10 1903.
fn dark_menus() {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
    const FORCE_DARK: i32 = 2;
    // SAFETY: a system library that stays loaded; the export takes a number and returns the old one.
    unsafe {
        let Ok(uxtheme) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        if let Some(set) = GetProcAddress(uxtheme, windows_core::PCSTR(135 as *const u8)) {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, SetPreferredAppMode>(set)(FORCE_DARK);
        }
    }
}

/// The menu a caption has. Windows only gives its own to a window with its own buttons.
fn menu(hwnd: HWND, at: POINT) {
    let fr = french();
    dark_menus();
    // SAFETY: a menu made, shown and freed here; the strings outlive the calls that copy them.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let zoomed = IsZoomed(hwnd).as_bool();
        let items = [
            (SC_RESTORE, tr(fr, "Restore", "Restaurer"), zoomed),
            (SC_MOVE, tr(fr, "Move", "Déplacer"), !zoomed),
            (SC_SIZE, tr(fr, "Size", "Taille"), !zoomed),
            (SC_MINIMIZE, tr(fr, "Minimize", "Réduire"), true),
            (SC_MAXIMIZE, tr(fr, "Maximize", "Agrandir"), !zoomed),
            (SC_CLOSE, tr(fr, "Close\tAlt+F4", "Fermer\tAlt+F4"), true),
        ];
        for (id, text, on) in items {
            let _ = AppendMenuW(menu, if on { MF_STRING } else { MF_STRING | MF_GRAYED }, id as usize, &HSTRING::from(text));
        }
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, None, hwnd, None);
        let _ = DestroyMenu(menu);
        if picked.0 != 0 {
            let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(picked.0 as usize), LPARAM(0));
        }
    }
}
