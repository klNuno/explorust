//! Explorer-compatible tray bounds and space for windows parented to Shell_TrayWnd.

use crate::appbar::Rect;
use crate::geom;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::w;

#[derive(Default)]
pub struct Embedded {
    tray: HWND,
    bounds: Option<Rect>,
    /// Handle retained for destroy and reparent events, which can arrive after it left the bar.
    leftmost: Option<(HWND, i32)>,
}

impl Embedded {
    pub fn new(bar: HWND, instance: HINSTANCE) -> windows_core::Result<Self> {
        let class = w!("TrayNotifyWnd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_proc),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        };
        // SAFETY: this thread owns the parent, which also owns the hidden child's lifetime.
        let tray = unsafe {
            RegisterClassW(&wc);
            CreateWindowExW(WINDOW_EX_STYLE(0), class, None, WS_CHILD, 0, 0, 0, 0, Some(bar), None, Some(instance), None)?
        };
        Ok(Self { tray, bounds: None, leftmost: None })
    }

    pub fn place_tray(&mut self, bar: HWND, left: f32, scale: f32) {
        if self.tray.is_invalid() {
            return;
        }
        let mut client = RECT::default();
        // SAFETY: reads the bar client area and moves its hidden child on their owning thread.
        unsafe {
            if GetClientRect(bar, &mut client).is_err() {
                return;
            }
            let r = geom::tray_bounds(left, scale, client.right, client.bottom);
            if self.bounds != Some(r) && SetWindowPos(
                self.tray, None, r.left, r.top, r.right - r.left, r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            ).is_ok() {
                self.bounds = Some(r);
            }
        }
    }

    pub fn tracks(&self, hwnd: HWND) -> bool {
        self.leftmost.is_some_and(|(child, _)| child == hwnd)
    }

    pub fn limit(&self, tray_left: f32, scale: f32) -> f32 {
        geom::task_limit(tray_left, self.leftmost.map(|(_, x)| x), scale)
    }

    pub fn refresh(&mut self, bar: HWND) {
        let mut origin = POINT::default();
        let mut client = RECT::default();
        let mut leftmost = None;
        // SAFETY: reads window state into locals. A child that vanished is skipped.
        unsafe {
            if !ClientToScreen(bar, &mut origin).as_bool() || GetClientRect(bar, &mut client).is_err() {
                return;
            }
            let client = Rect { left: 0, top: 0, right: client.right, bottom: client.bottom };
            let mut after = None;
            while let Ok(child) = FindWindowExW(Some(bar), after, None, None) {
                after = Some(child);
                // Check the child's own visibility flag so auto-hide doesn't discard its space.
                if child == self.tray || GetWindowLongW(child, GWL_STYLE) as u32 & WS_VISIBLE.0 == 0 {
                    continue;
                }
                let mut r = RECT::default();
                if GetWindowRect(child, &mut r).is_ok() {
                    let (x, y) = (r.left - origin.x, r.top - origin.y);
                    let inside = Rect { left: x, top: y, right: r.right - origin.x, bottom: r.bottom - origin.y };
                    if !geom::overlaps(inside, client) {
                        continue;
                    }
                    if leftmost.is_none_or(|(_, previous)| x < previous) {
                        leftmost = Some((child, x));
                    }
                }
            }
        }
        self.leftmost = leftmost;
    }
}

pub fn is_child(bar: HWND, hwnd: HWND) -> bool {
    // SAFETY: GA_PARENT queries the parent without returning the owner of a popup.
    unsafe { GetAncestor(hwnd, GA_PARENT) == bar }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: called by Windows with the parameters for this window message.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
