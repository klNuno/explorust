//! What a drag does over the window's chrome. Held on a tab it brings that tab forward, so the
//! drop can go on among its items; dropped on a tab or on a folder of the address it goes into that
//! folder, through the folder's own drop target. The items themselves are the shell view's.

use super::log;
use super::shell::Pidl;
use crate::layout::Hit;
use std::cell::RefCell;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDataObject};
use windows::Win32::System::Ole::{
    DROPEFFECT, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, RegisterDragDrop, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{BHID_SFObject, CLSID_DragDropHelper, IDropTargetHelper, IShellFolder};
use windows_core::{Ref, Result, implement};

/// How long a tab is held before it comes forward.
const HOLD: Duration = Duration::from_millis(500);

pub fn register(hwnd: HWND) {
    // SAFETY: the window is ours, on this OLE thread, and is revoked when it is destroyed.
    let done = unsafe {
        let image = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok();
        let target: IDropTarget = Target { hwnd, image, drag: RefCell::default() }.into();
        RegisterDragDrop(hwnd, &target)
    };
    if let Err(e) = done {
        log::line(&format!("chrome drop target: {e}"));
    }
}

pub fn revoke(hwnd: HWND) {
    // SAFETY: only fails on a window without a target.
    let _ = unsafe { RevokeDragDrop(hwnd) };
}

#[implement(IDropTarget, Agile = false)]
struct Target {
    hwnd: HWND,
    /// Draws the dragged items under the pointer.
    image: Option<IDropTargetHelper>,
    drag: RefCell<Drag>,
}

#[derive(Default)]
struct Drag {
    data: Option<IDataObject>,
    over: Option<Hit>,
    since: Option<Instant>,
    /// The folder under the pointer, already told about the drag.
    folder: Option<IDropTarget>,
}

/// A folder's drop target.
fn target_of(hwnd: HWND, folder: &Pidl) -> Option<IDropTarget> {
    // SAFETY: shell calls on this STA thread.
    unsafe {
        let folder: IShellFolder = folder.item().ok()?.BindToHandler(None, &BHID_SFObject).ok()?;
        folder.CreateViewObject(hwnd).ok()
    }
}

impl Target_Impl {
    /// The pointer moved, or a key changed: what is under it answers with the effect of a drop.
    fn over(&self, keys: MODIFIERKEYS_FLAGS, at: &POINTL, allowed: DROPEFFECT) -> DROPEFFECT {
        let hit = super::frame::dragged_over(self.hwnd, POINT { x: at.x, y: at.y });
        let mut effect = allowed;
        if self.drag.borrow().over == Some(hit) {
            let (folder, held) = {
                let drag = self.drag.borrow();
                (drag.folder.clone(), drag.since.is_some_and(|since| since.elapsed() >= HOLD))
            };
            if held {
                self.drag.borrow_mut().since = None;
                super::frame::drag_held(self.hwnd, hit);
            }
            // SAFETY: a drop target told of this drag by DragEnter below.
            return match folder {
                Some(folder) if unsafe { folder.DragOver(keys, *at, &mut effect) }.is_ok() => effect,
                _ => DROPEFFECT_NONE,
            };
        }
        self.leave_folder();
        let data = self.drag.borrow().data.clone();
        let folder = super::frame::folder_at(self.hwnd, hit).and_then(|folder| target_of(self.hwnd, &folder));
        // SAFETY: the data object lives as long as the drag.
        let folder = folder.zip(data).and_then(|(folder, data)| unsafe {
            folder.DragEnter(&data, keys, *at, &mut effect).is_ok().then_some(folder)
        });
        if folder.is_none() {
            effect = DROPEFFECT_NONE;
        }
        let mut drag = self.drag.borrow_mut();
        drag.over = Some(hit);
        drag.since = matches!(hit, Hit::Tab(_) | Hit::TabClose(_)).then(Instant::now);
        drag.folder = folder;
        effect
    }

    fn leave_folder(&self) {
        let folder = self.drag.borrow_mut().folder.take();
        if let Some(folder) = folder {
            // SAFETY: ends what DragEnter began.
            let _ = unsafe { folder.DragLeave() };
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let data = data.ok()?;
        self.drag.replace(Drag { data: Some(data.clone()), ..Drag::default() });
        // SAFETY: OLE gives a valid effect to read and write.
        unsafe {
            *effect = self.over(keys, at, *effect);
            if let Some(image) = &self.image {
                let _ = image.DragEnter(self.hwnd, data, &POINT { x: at.x, y: at.y }, *effect);
            }
        }
        Ok(())
    }

    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        // SAFETY: as above.
        unsafe {
            *effect = self.over(keys, at, *effect);
            if let Some(image) = &self.image {
                let _ = image.DragOver(&POINT { x: at.x, y: at.y }, *effect);
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.leave_folder();
        self.drag.take();
        super::frame::drag_left(self.hwnd);
        if let Some(image) = &self.image {
            // SAFETY: ends the drawing begun in DragEnter.
            let _ = unsafe { image.DragLeave() };
        }
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let data = data.ok()?;
        let folder = self.drag.take().folder;
        super::frame::drag_left(self.hwnd);
        // SAFETY: as above; the folder was told of this drag.
        unsafe {
            if let Some(image) = &self.image {
                let _ = image.Drop(data, &POINT { x: at.x, y: at.y }, *effect);
            }
            match folder {
                Some(folder) => folder.Drop(data, keys, *at, effect),
                None => {
                    *effect = DROPEFFECT_NONE;
                    Ok(())
                }
            }
        }
    }
}
