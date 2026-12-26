//! The command bar's drop-down menus (sort, view, see more), Win32 popup menus in the dark theme
//! the process asked for, and the clipboard text the edit boxes paste.

use crate::panes::Panes;
use crate::text::Strings;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, POINT};
use windows::Win32::Storage::EnhancedStorage::{PKEY_DateModified, PKEY_ItemNameDisplay, PKEY_ItemTypeText, PKEY_Size};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::PCWSTR;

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

pub fn sort(hwnd: HWND, v: &IFolderView2, s: &Strings, at: POINT) -> windows_core::Result<()> {
    let keys = [PKEY_ItemNameDisplay, PKEY_DateModified, PKEY_ItemTypeText, PKEY_Size];
    let mut cur = [SORTCOLUMN::default()];
    let _ = unsafe { v.GetSortColumns(&mut cur) };
    let mut cur = cur[0];
    if !keys.contains(&cur.propkey) {
        cur = SORTCOLUMN { propkey: keys[0], direction: SORT_ASCENDING };
    }
    let mut items: Vec<(u32, &str, bool)> =
        keys.iter().enumerate().map(|(i, k)| (i as u32 + 1, s.sort_by[i], cur.propkey == *k)).collect();
    items.push((0, "", false));
    items.push((10, s.ascending, cur.direction == SORT_ASCENDING));
    items.push((11, s.descending, cur.direction == SORT_DESCENDING));
    let pick = popup(hwnd, &items, at);
    let col = match pick {
        1..=4 => SORTCOLUMN { propkey: keys[pick as usize - 1], direction: cur.direction },
        10 => SORTCOLUMN { direction: SORT_ASCENDING, ..cur },
        11 => SORTCOLUMN { direction: SORT_DESCENDING, ..cur },
        _ => return Ok(()),
    };
    unsafe { v.SetSortColumns(&[col]) }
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

pub enum ViewAction {
    None,
    NavigationPane,
    DetailsPane,
    PreviewPane,
}

pub fn view(hwnd: HWND, v: &IFolderView2, s: &Strings, at: POINT, panes: Panes, details: bool) -> windows_core::Result<ViewAction> {
    let (mut mode, mut size) = (FVM_AUTO, 0);
    let _ = unsafe { v.GetViewModeAndIconSize(&mut mode, &mut size) };
    let current = VIEWS.iter().position(|&(m, sz)| m == mode && (m != FVM_ICON || sz == size));
    let items: Vec<(u32, &str, bool)> =
        (0..VIEWS.len()).map(|i| (i as u32 + 1, s.views[i], current == Some(i))).collect();
    const NAVIGATION: u32 = 20;
    const DETAILS: u32 = 21;
    const PREVIEW: u32 = 22;
    let pick = unsafe {
        let menu = CreatePopupMenu()?;
        append_items(menu, &items);
        if let Ok(show) = CreatePopupMenu() {
            append_items(show, &[
                (NAVIGATION, s.navigation_pane, panes.navigation),
                (DETAILS, s.details_pane, details),
                (PREVIEW, s.preview_pane, panes.preview),
            ]);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let label = shelldata::wide(s.show);
            if AppendMenuW(menu, MF_POPUP, show.0 as usize, PCWSTR(label.as_ptr())).is_err() {
                let _ = DestroyMenu(show);
            }
        }
        let pick = track(menu, hwnd, at);
        let _ = DestroyMenu(menu);
        pick
    };
    match pick {
        NAVIGATION => Ok(ViewAction::NavigationPane),
        DETAILS => Ok(ViewAction::DetailsPane),
        PREVIEW => Ok(ViewAction::PreviewPane),
        _ => {
            if let Some(&(mode, size)) = (pick as usize).checked_sub(1).and_then(|i| VIEWS.get(i)) {
                unsafe { v.SetViewModeAndIconSize(mode, size)? };
            }
            Ok(ViewAction::None)
        }
    }
}

/// See more: select all, select none, properties.
pub fn more(hwnd: HWND, v: &IFolderView2, s: &Strings, at: POINT) -> windows_core::Result<bool> {
    let items = [(1, s.select_all, false), (2, s.select_none, false), (0, "", false), (3, s.properties, false)];
    match popup(hwnd, &items, at) {
        pick @ (1 | 2) => unsafe {
            let n = v.ItemCount(SVGIO_ALLVIEW)?;
            let flag = if pick == 1 { SVSI_SELECT } else { SVSI_DESELECT };
            for i in 0..n {
                v.SelectItem(i, flag.0 as u32)?;
            }
        },
        3 => return Ok(true),
        _ => {}
    }
    Ok(false)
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
