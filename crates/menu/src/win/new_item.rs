//! The New submenu of a folder's background context menu, with Windows' installed templates.

use super::{FIRST, LAST, classic, popup, read};
use crate::model::{CommandItem, Entry, Kind};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Ole::IObjectWithSite;
use windows::Win32::UI::Shell::{IContextMenu, IShellView, SVGIO_BACKGROUND};
use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, HMENU};
use windows_core::Interface;

/// Runs the Folder item of New, for Ctrl+Shift+N. Returns false if the folder's shell provider
/// has no such command.
pub fn new_item(view: &IShellView, at: POINT, new_label: &str, folder_label: &str) -> bool {
    templates(view, new_label, |context, owner, rows| {
        let folder = rows.into_iter().find(|row| {
            row.enabled && row.kind == Kind::Command && row.id >= FIRST
                && (row.verb.eq_ignore_ascii_case("newfolder") || row.label == folder_label)
        })?;
        super::give_back(owner);
        classic::invoke_with(context, owner, folder.id, FIRST, at, false, false);
        Some(())
    })
}

/// Shows New below a command bar button, `at` its middle, and runs the template picked.
pub fn new_menu(view: &IShellView, at: POINT, new_label: &str) -> bool {
    templates(view, new_label, |context, owner, rows| {
        // Explorer's list has no lines between its templates.
        let items: Vec<_> = rows.into_iter().filter(|row| row.kind == Kind::Command && row.enabled).map(|row| {
            let label = row.label.replace('&', "&&");
            match row.bitmap {
                Some(icon) => CommandItem::Icon(row.id, label, icon),
                None => CommandItem::Item(row.id, label, ' '),
            }
        }).collect();
        let picked = popup::track_command_bar(at, &items, true);
        super::give_back(owner);
        if let Some(id) = picked {
            classic::invoke(context, owner, id, FIRST, at);
        }
        Some(())
    })
}

fn templates(view: &IShellView, new_label: &str, act: impl FnOnce(&IContextMenu, HWND, Vec<Entry>) -> Option<()>) -> bool {
    // SAFETY: a menu this thread creates, fills through the handler and destroys.
    unsafe {
        let Ok(owner) = view.GetWindow() else { return false };
        let Ok(context) = view.GetItemObject::<IContextMenu>(SVGIO_BACKGROUND) else { return false };
        // Through its site New selects what it made and starts its renaming, as in Explorer.
        if let Ok(site) = context.cast::<IObjectWithSite>() {
            let _ = site.SetSite(view);
        }
        let Ok(menu) = CreatePopupMenu() else { return false };
        let done = (|| {
            context.QueryContextMenu(menu, 0, FIRST, LAST, 0).ok().ok()?;
            let (index, item) = read::entries(&context, menu, FIRST).into_iter().enumerate().find(|(_, item)| {
                item.kind == Kind::Submenu && (item.verb.eq_ignore_ascii_case("new") || item.label == new_label)
            })?;
            let submenu = HMENU(item.submenu as _);
            read::init_popup(&context, submenu, index as u32);
            act(&context, owner, read::entries(&context, submenu, FIRST))
        })().is_some();
        let _ = DestroyMenu(menu);
        done
    }
}
