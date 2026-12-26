//! The columns a folder's view knows, by name: what its items are sorted and grouped by.

use crate::text::Strings;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Storage::EnhancedStorage::{
    PKEY_Author, PKEY_DateCreated, PKEY_DateModified, PKEY_ItemNameDisplay, PKEY_ItemTypeText, PKEY_Keywords, PKEY_Size, PKEY_Title,
};
use windows::Win32::UI::Shell::{CM_COLUMNINFO, CM_ENUM_ALL, CM_ENUM_VISIBLE, CM_MASK_NAME, IColumnManager, IFolderView2};
use windows_core::Interface;

pub struct Column {
    pub key: PROPERTYKEY,
    pub name: String,
}

/// How many are proposed at once; the others are under More.
pub const FIRST: usize = 3;
/// Proposed after the visible ones, as Explorer does in a folder of files.
const OTHERS: [PROPERTYKEY; 4] = [PKEY_DateCreated, PKEY_Author, PKEY_Keywords, PKEY_Title];

pub fn of(view: &IFolderView2, s: &Strings) -> Vec<Column> {
    let found = listed(view).unwrap_or_default();
    if !found.is_empty() {
        return found;
    }
    [PKEY_ItemNameDisplay, PKEY_DateModified, PKEY_ItemTypeText, PKEY_Size].into_iter().zip(s.sort_by)
        .map(|(key, name)| Column { key, name: name.to_owned() })
        .collect()
}

fn listed(view: &IFolderView2) -> windows_core::Result<Vec<Column>> {
    // SAFETY: calls on the view's thread that fill locals.
    unsafe {
        let columns: IColumnManager = view.cast()?;
        let keys = |which| {
            let mut keys = vec![PROPERTYKEY::default(); columns.GetColumnCount(which)? as usize];
            columns.GetColumns(which, &mut keys)?;
            windows_core::Result::Ok(keys)
        };
        let (mut shown, all) = (keys(CM_ENUM_VISIBLE)?, keys(CM_ENUM_ALL)?);
        let same = |a: &PROPERTYKEY, b: &PROPERTYKEY| a.fmtid == b.fmtid && a.pid == b.pid;
        let others: Vec<_> = OTHERS.into_iter()
            .filter(|other| all.iter().any(|key| same(key, other)) && !shown.iter().any(|key| same(key, other)))
            .collect();
        shown.extend(others);
        Ok(shown.into_iter().filter_map(|key| {
            let mut info = CM_COLUMNINFO { cbSize: size_of::<CM_COLUMNINFO>() as u32, dwMask: CM_MASK_NAME.0 as u32, ..Default::default() };
            columns.GetColumnInfo(&key, &mut info).ok()?;
            let name = info.wszName;
            let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            (end > 0).then(|| Column { key, name: String::from_utf16_lossy(&name[..end]) })
        }).collect())
    }
}
