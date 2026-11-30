//! Native item state that needs to survive rebuilding a folder view.

use super::shell::Pidl;
use windows::Win32::UI::Shell::{IEnumIDList, IFolderView, IShellView, SVGIO_SELECTION, SVSI_FOCUSED, SVSI_SELECT};
use windows_core::{Interface, Result};

pub struct ItemState {
    selected: Vec<Pidl>,
    focused: Option<Pidl>,
}

impl ItemState {
    pub fn capture(view: &IShellView) -> Result<Self> {
        let folder_view = view.cast::<IFolderView>()?;
        let mut selected = Vec::new();
        unsafe {
            if folder_view.ItemCount(SVGIO_SELECTION)? > 0 {
                // Keep the view's relative IDs, which also work in virtual folders.
                let items = folder_view.Items::<IEnumIDList>(SVGIO_SELECTION)?;
                loop {
                    let mut ids = [std::ptr::null_mut()];
                    let mut fetched = 0;
                    items.Next(&mut ids, Some(&mut fetched)).ok()?;
                    if fetched == 0 {
                        break;
                    }
                    selected.push(Pidl::take(ids[0]).ok_or_else(windows_core::Error::empty)?);
                }
            }
            let focused = folder_view.GetFocusedItem().ok()
                .and_then(|index| folder_view.Item(index).ok())
                .and_then(Pidl::take);
            Ok(Self { selected, focused })
        }
    }

    pub fn restore(&self, view: &IShellView) -> Result<()> {
        unsafe {
            if let Some(item) = &self.focused {
                view.SelectItem(item.as_ptr(), SVSI_FOCUSED.0 as u32)?;
            }
            if !self.selected.is_empty() {
                let items: Vec<_> = self.selected.iter().map(Pidl::as_ptr).collect();
                view.cast::<IFolderView>()?.SelectAndPositionItems(
                    items.len() as u32, items.as_ptr(), None, SVSI_SELECT.0 as u32,
                )?;
            }
        }
        Ok(())
    }
}
