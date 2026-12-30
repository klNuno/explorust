//! What the command bar's menus read and change in the view, the Win32 popup of the breadcrumb in
//! the dark theme the process asked for, and the clipboard text the edit boxes paste.

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, POINT};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{Interface, PCWSTR};

pub(super) fn popup(hwnd: HWND, items: &[(u32, &str, bool)], at: POINT) -> u32 {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return 0 };
        append_items(m, items);
        let r = track(m, hwnd, at);
        let _ = DestroyMenu(m);
        r
    }
}

fn append_items(menu: HMENU, items: &[(u32, &str, bool)]) {
    for &(id, label, checked) in items {
        unsafe {
            if id == 0 {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            } else {
                let w = shelldata::wide(label);
                let flags = if checked { MF_STRING | MF_CHECKED } else { MF_STRING };
                let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(w.as_ptr()));
            }
        }
    }
}

fn track(menu: HMENU, owner: HWND, at: POINT) -> u32 {
    unsafe { TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN).0, at.x, at.y, owner, None) }.0 as u32
}

const VIEWS: [(FOLDERVIEWMODE, i32); 8] = [
    (FVM_ICON, 256),
    (FVM_ICON, 96),
    (FVM_ICON, 48),
    (FVM_SMALLICON, 16),
    (FVM_LIST, 16),
    (FVM_DETAILS, 16),
    (FVM_TILE, 48),
    (FVM_CONTENT, 32),
];

/// The glyphs of `Strings::views`, in the same order.
pub const VIEW_GLYPHS: [char; 8] =
    ['\u{E91B}', '\u{E8B9}', '\u{E740}', '\u{F0E2}', '\u{EA37}', '\u{E8FD}', '\u{ECA5}', '\u{E8EF}'];

/// The view on screen, as an index of `Strings::views`.
pub fn current_view(v: &IFolderView2) -> Option<usize> {
    let (mut mode, mut size) = (FVM_AUTO, 0);
    unsafe { v.GetViewModeAndIconSize(&mut mode, &mut size) }.ok()?;
    VIEWS.iter().position(|&(m, sz)| m == mode && (m != FVM_ICON || sz == size))
}

pub fn set_view(v: &IFolderView2, index: usize) -> windows_core::Result<()> {
    let Some(&(mode, size)) = VIEWS.get(index) else { return Ok(()) };
    unsafe { v.SetViewModeAndIconSize(mode, size) }
}

/// Selects the items `wanted` keeps, told whether each was selected.
pub fn select(v: &IFolderView2, wanted: impl Fn(bool) -> bool) -> windows_core::Result<()> {
    if !wanted(true) && !wanted(false) {
        // No item, and every other one deselected: one call for the whole folder.
        let view: IShellView = v.cast()?;
        return unsafe { view.SelectItem(std::ptr::null(), SVSI_DESELECTOTHERS.0 as u32) };
    }
    // SAFETY: calls on a live view; the ID list it hands out is freed after its use.
    unsafe {
        for i in 0..v.ItemCount(SVGIO_ALLVIEW)? {
            // Every item, whatever it was: no need to ask what it was.
            let on = wanted(true) && wanted(false) || {
                let item = v.Item(i)?;
                let state = v.GetSelectionState(item);
                CoTaskMemFree(Some(item as _));
                wanted(state.is_ok_and(|state| state & SVSI_SELECT.0 as u32 != 0))
            };
            v.SelectItem(i, if on { SVSI_SELECT } else { SVSI_DESELECT }.0 as u32)?;
        }
    }
    Ok(())
}

const CF_UNICODETEXT: u32 = 13;

pub fn copy_text(hwnd: HWND, text: &str) -> bool {
    let wide = shelldata::wide(text);
    unsafe {
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * size_of::<u16>()) else { return false };
        let ptr = GlobalLock(memory).cast::<u16>();
        if ptr.is_null() {
            let _ = GlobalFree(Some(memory));
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(memory);
        let mut copied = false;
        if OpenClipboard(Some(hwnd)).is_ok() {
            copied = EmptyClipboard().is_ok() && SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))).is_ok();
            let _ = CloseClipboard();
        }
        if !copied {
            let _ = GlobalFree(Some(memory));
        }
        copied
    }
}

/// Unicode text on the clipboard.
pub fn clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let h: HANDLE = GetClipboardData(CF_UNICODETEXT).unwrap_or_default();
        let mut out = None;
        if !h.is_invalid() {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        out.map(|s| s.replace(['\r', '\n'], ""))
    }
}
