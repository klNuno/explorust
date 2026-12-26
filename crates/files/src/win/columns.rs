//! The columns a folder's view knows, by name: what its items are sorted and grouped by.

use crate::text::Strings;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Storage::EnhancedStorage::{PKEY_DateModified, PKEY_ItemNameDisplay, PKEY_ItemTypeText, PKEY_Size};
use windows::Win32::UI::Shell::{CM_COLUMNINFO, CM_ENUM_ALL, CM_ENUM_FLAGS, CM_ENUM_VISIBLE, CM_MASK_NAME, IColumnManager, IFolderView2};
use windows_core::Interface;

pub struct Column {
    pub key: PROPERTYKEY,
    pub name: String,
}

/// How many are proposed at once; the others are under More.
pub const FIRST: usize = 3;
/// A view with more columns than this lists every property of Windows: only its visible ones are
/// proposed.
const MOST: usize = 24;

pub fn of(view: &IFolderView2, s: &Strings) -> Vec<Column> {
    let all = listed(view, CM_ENUM_ALL).unwrap_or_default();
    let found = if all.is_empty() || all.len() > MOST { listed(view, CM_ENUM_VISIBLE).unwrap_or_default() } else { all };
    if !found.is_empty() {
        return found;
    }
    [PKEY_ItemNameDisplay, PKEY_DateModified, PKEY_ItemTypeText, PKEY_Size].into_iter().zip(s.sort_by)
        .map(|(key, name)| Column { key, name: name.to_owned() })
        .collect()
}

fn listed(view: &IFolderView2, which: CM_ENUM_FLAGS) -> windows_core::Result<Vec<Column>> {
    // SAFETY: calls on the view's thread that fill locals.
    unsafe {
        let columns: IColumnManager = view.cast()?;
        let mut keys = vec![PROPERTYKEY::default(); columns.GetColumnCount(which)? as usize];
        super::log::line(&format!("columns {which:?}: {}", keys.len()));
        columns.GetColumns(which, &mut keys)?;
        Ok(keys.into_iter().filter_map(|key| {
            let mut info = CM_COLUMNINFO { cbSize: size_of::<CM_COLUMNINFO>() as u32, dwMask: CM_MASK_NAME.0 as u32, ..Default::default() };
            columns.GetColumnInfo(&key, &mut info).ok()?;
            let name = info.wszName;
            let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            (end > 0).then(|| Column { key, name: String::from_utf16_lossy(&name[..end]) })
        }).collect())
    }
}
