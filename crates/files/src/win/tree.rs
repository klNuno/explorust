//! The navigation tree's right and middle clicks. The tree is Windows' own
//! (`INameSpaceTreeControl`), whose menu is the classic one without Explorer around it: this shows
//! the Windows 11 menu of the item instead, and opens it in a tab as Explorer does. It also keeps
//! the tree dark.

use crate::win::{frame, log};
use crate::win::shell::{self, Pidl};
use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Ole::{IObjectWithSite, IOleWindow};
use windows::Win32::UI::Controls::{
    HTREEITEM, NM_RCLICK, NMHDR, TVGN_DROPHILITE, TVHITTESTINFO, TVIF_CHILDREN, TVIF_STATE, TVIS_EXPANDED, TVITEMW, TVM_EDITLABELW, TVM_GETITEMW, TVM_HITTEST,
    TVM_SELECTITEM,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_SHIFT};
use windows::Win32::UI::Shell::{
    BHID_SFUIObject, DefSubclassProc, IContextMenu, INameSpaceTreeControl, IShellItem, NSTCIS_EXPANDED, RemoveWindowSubclass, SIGDN_NORMALDISPLAY, SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GA_ROOT, GetAncestor, GetMessagePos, SendMessageW, WM_CONTEXTMENU, WM_NCDESTROY, WM_NOTIFY,
};
use windows_core::{Interface, PCWSTR, w};

const SUBCLASS_ID: usize = 0x7472_6565;

thread_local! {
    /// The trees of this thread: the control's window, the tree view inside it, the control.
    static TREES: RefCell<Vec<(HWND, HWND, INameSpaceTreeControl)>> = const { RefCell::new(Vec::new()) };
}

/// Makes the menus of `tree` ours, until its window goes away.
pub fn watch(tree: &INameSpaceTreeControl) {
    // SAFETY: the control's windows, subclassed on their thread.
    unsafe {
        let Ok(control) = tree.cast::<IOleWindow>().and_then(|w| w.GetWindow()) else { return };
        if TREES.with(|t| t.borrow().iter().any(|(c, _, _)| *c == control)) {
            return;
        }
        let view = FindWindowExW(Some(control), None, w!("SysTreeView32"), PCWSTR::null()).unwrap_or_default();
        TREES.with(|t| t.borrow_mut().push((control, view, tree.clone())));
        for h in [control, view] {
            if !h.is_invalid() {
                let _ = SetWindowSubclass(h, Some(subclass), SUBCLASS_ID, control.0 as usize);
            }
        }
        log::line(&format!("navigation tree {:#x} watched", control.0 as usize));
    }
}

unsafe extern "system" fn subclass(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, id: usize, data: usize) -> LRESULT {
    let control = HWND(data as _);
    // SAFETY: Windows' own messages to a window this module subclassed.
    unsafe {
        let shown = match msg {
            WM_NOTIFY if (*(lp.0 as *const NMHDR)).code == NM_RCLICK => context_menu(control, Some(point(GetMessagePos() as isize))),
            WM_CONTEXTMENU => context_menu(control, (lp.0 as i32 != -1).then(|| point(lp.0))),
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(h, Some(subclass), id);
                if h == control {
                    let gone = TREES.with(|t| {
                        let mut trees = t.borrow_mut();
                        trees.iter().position(|(c, _, _)| *c == control).map(|i| trees.remove(i))
                    });
                    drop(gone);
                }
                false
            }
            _ => false,
        };
        if shown {
            return LRESULT(1);
        }
        if msg == WM_CONTEXTMENU || msg == WM_NOTIFY && (*(lp.0 as *const NMHDR)).code == NM_RCLICK {
            // The pane's own menu follows this, which the control resets with the apps' theme.
            shell::allow_dark(control);
            shell::allow_dark(h);
        }
        // The control gives the pane the apps' colors at each change of theme, setting or scale.
        DefSubclassProc(h, msg, wp, shell::tree_color(msg).unwrap_or(lp))
    }
}

fn point(lp: isize) -> POINT {
    POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 }
}

/// The tree of `control` and the item at a screen point.
fn hit(control: HWND, at: POINT) -> Option<(INameSpaceTreeControl, IShellItem)> {
    let tree = TREES.with(|t| t.borrow().iter().find(|(c, _, _)| *c == control).map(|(_, _, tree)| tree.clone()))?;
    let mut p = at;
    // SAFETY: the control's own hit test, in its client coordinates.
    let item = unsafe {
        let _ = ScreenToClient(control, &mut p);
        tree.HitTest(&p).ok()?
    };
    Some((tree, item))
}

/// The menu of the item at `at`, or of the selected one from the keyboard. False leaves it to
/// the control.
fn context_menu(control: HWND, at: Option<POINT>) -> bool {
    let found = match at {
        Some(at) => hit(control, at).map(|(tree, item)| (tree, item, at)),
        None => selected(control),
    };
    let Some((tree, item, at)) = found else { return false };
    // SAFETY: COM calls on the control's thread, window calls on our own windows.
    unsafe {
        let root = GetAncestor(control, GA_ROOT);
        let Ok(cm) = item.BindToHandler::<_, IContextMenu>(None, &BHID_SFUIObject) else { return false };
        let site = cm.cast::<IObjectWithSite>().ok();
        if let Some(site) = &site {
            let _ = site.SetSite(&tree);
        }
        let picked = Arc::new(Mutex::new(None));
        let pick = Arc::clone(&picked);
        let route: menu::OwnerRoute = Arc::new(move |verb| {
            let ours = matches!(verb, menu::OwnerVerb::Open | menu::OwnerVerb::NewTab | menu::OwnerVerb::Branch | menu::OwnerVerb::Rename);
            if ours {
                *pick.lock().unwrap() = Some(verb);
            }
            ours
        });
        highlight(control, Some(at));
        let branch = view_of(control).and_then(|view| branch(view, at));
        menu::show_for_branch(control, &cm, at, frame::key_down(VK_SHIFT), &route, branch);
        highlight(control, None);
        if let Some(site) = &site {
            let _ = site.SetSite(None);
        }
        let picked = picked.lock().unwrap().take();
        match picked {
            Some(menu::OwnerVerb::Rename) => {
                // The control has no call for it: its tree view edits the row, as F2 does there.
                // The row is looked for again: the tree may have moved while the menu was open.
                if let (Some(view), Ok(at)) = (view_of(control), tree.GetItemRect(&item).map(in_row)) {
                    let _ = SetFocus(Some(view));
                    SendMessageW(view, TVM_EDITLABELW, None, Some(row_at(view, at)));
                }
            }
            Some(menu::OwnerVerb::Branch) => {
                let state = if branch == Some(true) { 0 } else { NSTCIS_EXPANDED.0 as u32 };
                if let Err(error) = tree.SetItemState(&item, NSTCIS_EXPANDED.0 as u32, state) {
                    log::line(&format!("navigation tree: cannot open or close a branch: {error}"));
                }
            }
            Some(verb) => {
                if let Some(place) = shell::folder_target(&item) {
                    open(root, &item, place, verb == menu::OwnerVerb::NewTab);
                }
            }
            None => {}
        }
    }
    true
}

fn open(root: HWND, item: &IShellItem, place: Pidl, tab: bool) {
    log::line(&format!("navigation tree: {:?} opens in {}", shell::name(item, SIGDN_NORMALDISPLAY), if tab { "a new tab" } else { "its tab" }));
    if tab {
        frame::open_behind(root, &[place]);
    } else {
        frame::open_here(root, &place);
    }
}

/// The selected item and the point under its row, for a menu opened from the keyboard.
fn selected(control: HWND) -> Option<(INameSpaceTreeControl, IShellItem, POINT)> {
    let tree = TREES.with(|t| t.borrow().iter().find(|(c, _, _)| *c == control).map(|(_, _, tree)| tree.clone()))?;
    // SAFETY: COM calls on the control's thread.
    unsafe {
        let item = tree.GetSelectedItems().ok()?.GetItemAt(0).ok()?;
        let at = in_row(tree.GetItemRect(&item).ok()?);
        Some((tree, item, at))
    }
}

/// A screen point on the name of a row.
fn in_row(r: RECT) -> POINT {
    POINT { x: r.left + (r.right - r.left) / 4, y: (r.top + r.bottom) / 2 }
}

/// Marks the row at a screen point while its menu is open, as the tree does for its own.
fn highlight(control: HWND, at: Option<POINT>) {
    let Some(view) = view_of(control) else { return };
    // SAFETY: a tree view message to a window of this thread.
    unsafe {
        let row = at.map_or(LPARAM(0), |at| row_at(view, at));
        SendMessageW(view, TVM_SELECTITEM, Some(WPARAM(TVGN_DROPHILITE as usize)), Some(row));
    }
}

fn view_of(control: HWND) -> Option<HWND> {
    TREES.with(|t| t.borrow().iter().find(|(c, _, _)| *c == control).map(|(_, v, _)| *v))
}

/// The tree view's row at a screen point, as a message parameter.
fn row_at(view: HWND, mut at: POINT) -> LPARAM {
    // SAFETY: a hit test in a window of this thread, into a structure that outlives the call.
    unsafe {
        let _ = ScreenToClient(view, &mut at);
        let mut test = TVHITTESTINFO { pt: at, ..Default::default() };
        SendMessageW(view, TVM_HITTEST, None, Some(LPARAM(&raw mut test as isize)));
        LPARAM(test.hItem.0)
    }
}

/// Whether the branch of the row at a screen point is open; none for a row without one.
fn branch(view: HWND, at: POINT) -> Option<bool> {
    let row = row_at(view, at);
    let mut item = TVITEMW { mask: TVIF_CHILDREN | TVIF_STATE, hItem: HTREEITEM(row.0), stateMask: TVIS_EXPANDED, ..Default::default() };
    // SAFETY: reads a row of a tree view of this thread into a structure that outlives the call.
    let read = row.0 != 0 && unsafe { SendMessageW(view, TVM_GETITEMW, None, Some(LPARAM(&raw mut item as isize))) }.0 != 0;
    (read && item.cChildren.0 != 0).then(|| item.state.0 & TVIS_EXPANDED.0 != 0)
}

/// Whether a tree view is the navigation pane's of one of our tabs.
pub fn is_ours(view: HWND) -> bool {
    TREES.with(|t| t.borrow().iter().any(|(_, v, _)| *v == view))
}

/// A middle click on a folder of a tree view at a screen point opens it in a tab behind.
pub fn middle_click(view: HWND, at: POINT) -> bool {
    let Some(control) = TREES.with(|t| t.borrow().iter().find(|(_, v, _)| *v == view).map(|(c, _, _)| *c)) else { return false };
    let Some((_, item)) = hit(control, at) else { return false };
    let Some(place) = shell::folder_target(&item) else { return false };
    // SAFETY: the root of a window of this thread.
    open(unsafe { GetAncestor(control, GA_ROOT) }, &item, place, true);
    true
}
