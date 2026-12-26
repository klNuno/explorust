//! What a drag does over the bar and over its thumbnails: the window it is held on comes forward,
//! so the drop can go in it, the corner shows the desktop, and a program dropped on the bar is
//! pinned. Files are never dropped on the bar itself.

use super::bar;
use super::log;
use crate::drag_over::{Hold, pinnable};
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IDataObject};
use windows::Win32::System::Ole::{
    DROPEFFECT, DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop, RevokeDragDrop,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{
    BHID_LinkTargetItem, CLSID_DragDropHelper, IDropTargetHelper, IShellItem, IShellItemArray, SHCreateShellItemArrayFromDataObject,
    SIGDN_FILESYSPATH,
};
use windows_core::{Ref, Result, implement};

/// Lets drags act on `window`, the bar `bar` or its thumbnails.
pub fn register(window: HWND, bar: HWND) {
    // SAFETY: OLE for this UI thread, which lives as long as the bar; `window` is ours and is
    // revoked before it is destroyed.
    let done = unsafe {
        let _ = OleInitialize(None);
        let image = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok();
        let target: IDropTarget =
            Target { window, bar, image, hold: RefCell::default(), program: RefCell::default(), effect: Cell::new(DROPEFFECT_NONE) }.into();
        RegisterDragDrop(window, &target)
    };
    if let Err(e) = done {
        log::line(&format!("drop target of {:?}: {e}", window.0));
    }
}

pub fn revoke(window: HWND) {
    // SAFETY: only fails on a window without a target.
    let _ = unsafe { RevokeDragDrop(window) };
}

#[implement(IDropTarget, Agile = false)]
struct Target {
    window: HWND,
    bar: HWND,
    /// Draws the dragged items under the pointer, as they are drawn over any other window.
    image: Option<IDropTargetHelper>,
    hold: RefCell<Hold>,
    /// The program this drag would pin.
    program: RefCell<Option<String>>,
    effect: Cell<DROPEFFECT>,
}

/// The one program a drag holds, itself or through its shortcut.
fn program(data: &IDataObject) -> Option<String> {
    // SAFETY: shell calls on a live data object; the string is freed after the copy.
    unsafe {
        let items: IShellItemArray = SHCreateShellItemArrayFromDataObject(data).ok()?;
        if items.GetCount().ok()? != 1 {
            return None;
        }
        let item = items.GetItemAt(0).ok()?;
        let item = item.BindToHandler::<_, IShellItem>(None, &BHID_LinkTargetItem).unwrap_or(item);
        let raw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as _));
        path.filter(|path| pinnable(path))
    }
}

impl Target_Impl {
    fn rest(&self, at: &POINTL) {
        let at = POINT { x: at.x, y: at.y };
        let over = bar::dragged_over(self.bar, self.window, at);
        // SAFETY: reads the clock.
        let now = unsafe { GetTickCount64() };
        let held = self.hold.borrow_mut().rest(over, now, bar::hover_ms() as u64);
        if let Some(over) = held {
            log::line(&format!("drag held on {over:?}"));
            bar::drag_held(self.bar, over);
        }
    }

    fn leave(&self) {
        self.hold.take();
        self.program.take();
        bar::drag_left(self.bar);
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let data = data.ok()?;
        let program = if self.window == self.bar { program(data) } else { None };
        // SAFETY: OLE gives a valid effect to read and write.
        unsafe {
            let allowed = *effect & DROPEFFECT_LINK;
            self.effect.set(if program.is_some() { allowed } else { DROPEFFECT_NONE });
            *effect = self.effect.get();
            if let Some(image) = &self.image {
                let _ = image.DragEnter(self.window, data, &POINT { x: at.x, y: at.y }, *effect);
            }
        }
        self.program.replace(program);
        self.rest(at);
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        // SAFETY: as above.
        unsafe {
            *effect = self.effect.get();
            if let Some(image) = &self.image {
                let _ = image.DragOver(&POINT { x: at.x, y: at.y }, *effect);
            }
        }
        self.rest(at);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if let Some(image) = &self.image {
            // SAFETY: ends the drawing begun in DragEnter.
            let _ = unsafe { image.DragLeave() };
        }
        self.leave();
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        // SAFETY: as above.
        unsafe {
            *effect = self.effect.get();
            if let (Some(image), Some(data)) = (&self.image, data.as_ref()) {
                let _ = image.Drop(data, &POINT { x: at.x, y: at.y }, *effect);
            }
        }
        if let Some(path) = self.program.take() {
            bar::pin_program(self.bar, path);
        }
        self.leave();
        Ok(())
    }
}
