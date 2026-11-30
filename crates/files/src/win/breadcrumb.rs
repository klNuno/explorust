//! Folder targets for the address bar's breadcrumb menus.

use super::{menus, shell::{self, Pidl}};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::*;

pub fn children(parent: &Pidl) -> Vec<(String, Pidl)> {
    let Ok(item) = parent.item() else { return Vec::new() };
    unsafe {
        let Ok(folder) = item.BindToHandler::<_, IShellFolder>(None, &BHID_SFObject) else { return Vec::new() };
        let mut enumerator = None;
        if folder.EnumObjects(HWND::default(), SHCONTF_FOLDERS.0 as u32, &mut enumerator).is_err() {
            return Vec::new();
        }
        let Some(enumerator) = enumerator else { return Vec::new() };
        let mut children = Vec::new();
        loop {
            let mut ids = [std::ptr::null_mut(); 1];
            let mut fetched = 0;
            if enumerator.Next(&mut ids, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let item = SHCreateItemWithParent::<_, IShellItem>(Some(parent.as_ptr()), &folder, ids[0]);
            CoTaskMemFree(Some(ids[0].cast()));
            if let Ok(item) = item {
                let label = shell::name(&item, SIGDN_NORMALDISPLAY);
                if !label.is_empty() && let Some(id) = Pidl::of(&item) {
                    children.push((label, id));
                }
            }
        }
        children.sort_by_cached_key(|(label, _)| label.to_lowercase());
        children
    }
}

pub fn choose(hwnd: HWND, entries: &[(String, Pidl)], at: POINT) -> Option<&Pidl> {
    let labels: Vec<_> = entries.iter().map(|(label, _)| label.replace('&', "&&")).collect();
    let items: Vec<_> = labels.iter().enumerate().map(|(i, label)| (i as u32 + 1, label.as_str(), false)).collect();
    if items.is_empty() {
        return None;
    }
    let pick = menus::popup(hwnd, &items, at).checked_sub(1)? as usize;
    entries.get(pick).map(|(_, folder)| folder)
}
