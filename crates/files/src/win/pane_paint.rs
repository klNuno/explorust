//! Native panes moved onto the window's backdrop after they paint ([`crate::pane_alpha`]): the
//! items view, its header, the browser frame with the status bar, and the scrollbars.

use crate::pane_alpha::{self, Pane, Paint};
use std::cell::Cell;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GetDC, GetUpdateRect, GetWindowDC, HDC, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::BOOL;

const ID: usize = 0x7061_6E65;

thread_local! {
    /// The Files windows of this thread are on a see-through material.
    static ON: Cell<bool> = const { Cell::new(false) };
    /// Pixel readbacks logged so far (the first few, for the log).
    static LOGGED: Cell<u32> = const { Cell::new(0) };
}

pub fn set_on(on: bool) {
    ON.set(on);
}

fn class(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn encode(p: Pane) -> usize {
    [pane_alpha::ITEMS, pane_alpha::FRAME, pane_alpha::SCROLLBAR, pane_alpha::TREE]
        .iter()
        .position(|&q| q == p)
        .unwrap_or(0)
}

fn decode(i: usize) -> Pane {
    [pane_alpha::ITEMS, pane_alpha::FRAME, pane_alpha::SCROLLBAR, pane_alpha::TREE][i.min(3)]
}

unsafe extern "system" fn attach_child(h: HWND, lp: LPARAM) -> BOOL {
    // SAFETY: `lp` is the counter below, alive for the enumeration.
    let found = unsafe { &mut *(lp.0 as *mut Vec<String>) };
    let parent = unsafe { GetParent(h) }.map(class).unwrap_or_default();
    let class = class(h);
    if let Some(pane) = pane_alpha::pane_of(&class, &parent) {
        unsafe {
            let _ = SetWindowSubclass(h, Some(pane_proc), ID, encode(pane));
        }
        found.push(class);
    }
    true.into()
}

/// Watches the panes under the browser window `root` (new ones too: call it again after a
/// navigation or a view change). Returns the classes watched, for the log.
pub fn attach(root: HWND) -> Vec<String> {
    let mut found = Vec::new();
    unsafe {
        let _ = EnumChildWindows(Some(root), Some(attach_child), LPARAM(&raw mut found as isize));
    }
    found
}

/// Reads `rc` of `hdc` back, moves it onto the backdrop and writes it again.
fn clear_rect(hdc: HDC, rc: RECT, pane: Pane, what: &str) {
    let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
    if w <= 0 || h <= 0 {
        return;
    }
    unsafe {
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
        let mut bits = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(hdc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else { return };
        let mem = CreateCompatibleDC(Some(hdc));
        let old = SelectObject(mem, dib.into());
        if BitBlt(mem, 0, 0, w, h, Some(hdc), rc.left, rc.top, SRCCOPY).is_ok() {
            // SAFETY: the DIB section is w x h 32-bit pixels, top-down.
            let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
            let logged = LOGGED.get();
            if logged < 12 {
                LOGGED.set(logged + 1);
                let (mut zero, mut opaque, mut other) = (0, 0, 0);
                for px in pixels.chunks_exact(4) {
                    match px[3] {
                        0 => zero += 1,
                        255 => opaque += 1,
                        _ => other += 1,
                    }
                }
                let first = &pixels[..4];
                super::log::line(&format!(
                    "pane paint: {what} {w}x{h} {:?}, alpha 0 {zero}, 255 {opaque}, other {other}, first {first:?}",
                    pane.paint
                ));
            }
            pane_alpha::clear_all(pixels, pane);
            let _ = BitBlt(hdc, rc.left, rc.top, w, h, Some(mem), 0, 0, SRCCOPY);
        }
        SelectObject(mem, old);
        let _ = DeleteDC(mem);
        let _ = DeleteObject(dib.into());
    }
}

fn clear_client(h: HWND, rc: RECT, pane: Pane, what: &str) {
    unsafe {
        let hdc = GetDC(Some(h));
        if !hdc.is_invalid() {
            clear_rect(hdc, rc, pane, what);
            ReleaseDC(Some(h), hdc);
        }
    }
}

/// The non-client scrollbars of `h`, in window coordinates.
fn clear_scrollbars(h: HWND, pane: Pane) {
    unsafe {
        let mut win = RECT::default();
        if GetWindowRect(h, &mut win).is_err() {
            return;
        }
        let hdc = GetWindowDC(Some(h));
        if hdc.is_invalid() {
            return;
        }
        for object in [OBJID_VSCROLL, OBJID_HSCROLL] {
            let mut info = SCROLLBARINFO { cbSize: size_of::<SCROLLBARINFO>() as u32, ..Default::default() };
            if GetScrollBarInfo(h, object, &mut info).is_err() || info.rgstate[0] & 0x8000 != 0 {
                continue;
            }
            let r = info.rcScrollBar;
            let rc = RECT { left: r.left - win.left, top: r.top - win.top, right: r.right - win.left, bottom: r.bottom - win.top };
            clear_rect(hdc, rc, pane, "nonclient scrollbar");
        }
        ReleaseDC(Some(h), hdc);
    }
}

fn whole(h: HWND) -> RECT {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut rc);
    }
    rc
}

/// Scrollbars repaint outside `WM_PAINT` too (a scroll, a hover, a new range).
fn redraws_scrollbar(msg: u32) -> bool {
    // WM_NCMOUSELEAVE, WM_MOUSELEAVE.
    [
        WM_PAINT, WM_NCPAINT, WM_VSCROLL, WM_HSCROLL, WM_MOUSEWHEEL, WM_MOUSEHWHEEL, WM_MOUSEMOVE, 0x02A2, 0x02A3,
        WM_NCMOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_TIMER, WM_SIZE,
        WM_WINDOWPOSCHANGED, WM_ENABLE,
    ]
    .contains(&msg)
        // SBM_SETPOS to SBM_SETSCROLLINFO and the rest of the scrollbar messages.
        || (0x00E0..=0x00EA).contains(&msg)
}

unsafe extern "system" fn pane_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, data: usize) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(h, Some(pane_proc), ID);
            return DefSubclassProc(h, msg, wp, lp);
        }
        if !ON.get() {
            return DefSubclassProc(h, msg, wp, lp);
        }
        let pane = decode(data);
        let mut update = RECT::default();
        let painting = msg == WM_PAINT && GetUpdateRect(h, Some(&mut update), false).as_bool();
        let r = DefSubclassProc(h, msg, wp, lp);
        match pane.paint {
            Paint::Gdi if painting => clear_client(h, update, pane, "client"),
            Paint::Themed if pane.nonclient && redraws_scrollbar(msg) => clear_scrollbars(h, pane),
            Paint::Themed if redraws_scrollbar(msg) => clear_client(h, whole(h), pane, "scrollbar"),
            _ => {}
        }
        r
    }
}
