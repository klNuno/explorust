//! The New submenu of a folder's background context menu, with Windows' installed templates.

use super::{FIRST, LAST, classic, read};
use crate::model::Kind;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Shell::{IContextMenu, IShellView, SVGIO_BACKGROUND};
use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, HMENU};

/// Shows New, or invokes its Folder item directly for Ctrl+Shift+N. Returns false if the
/// folder's shell provider does not have the requested command.
pub fn new_item(view: &IShellView, at: POINT, new_label: &str, folder_label: Option<&str>) -> bool {
    unsafe {
        let Ok(owner) = view.GetWindow() else { return false };
        let Ok(context) = view.GetItemObject::<IContextMenu>(SVGIO_BACKGROUND) else { return false };
        let Ok(menu) = CreatePopupMenu() else { return false };
        let shown = (|| {
            context.QueryContextMenu(menu, 0, FIRST, LAST, 0).ok().ok()?;
            let (index, item) = read::entries(&context, menu, FIRST).into_iter().enumerate().find(|(_, item)| {
                item.kind == Kind::Submenu && (item.verb.eq_ignore_ascii_case("new") || item.label == new_label)
            })?;
            let submenu = HMENU(item.submenu as _);
            read::init_popup(&context, submenu, index as u32);
            if let Some(label) = folder_label {
                let item = read::entries(&context, submenu, FIRST).into_iter().find(|item| {
                    item.enabled && item.kind == Kind::Command && item.id >= FIRST
                        && (item.verb.eq_ignore_ascii_case("newfolder") || item.label == label)
                })?;
                super::give_back(owner);
                classic::invoke_with(&context, owner, item.id, FIRST, at, false, false);
            } else {
                classic::run(&context, submenu, owner, at, None, &[]);
            }
            Some(())
        })().is_some();
        let _ = DestroyMenu(menu);
        shown
    }
}
