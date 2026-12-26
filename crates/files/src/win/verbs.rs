//! A context menu's commands by name, for the buttons that run one without the menu.

use super::log;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{CMF_NORMAL, IContextMenu, IShellView, _SVGIO};
use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemID, HMENU};

const FIRST: u32 = 1;
const LAST: u32 = 0x7fff;

pub struct Verbs {
    menu: IContextMenu,
    handle: HMENU,
    found: Vec<(String, u32)>,
}

impl Verbs {
    /// The commands of `what`: the view's selection, all of its items, or its background.
    pub fn of(view: &IShellView, what: _SVGIO) -> Option<Verbs> {
        // SAFETY: a shell call on this STA thread.
        Verbs::new(unsafe { view.GetItemObject(what) }.ok()?)
    }

    pub fn new(menu: IContextMenu) -> Option<Verbs> {
        // SAFETY: shell calls on this STA thread; the menu lives as long as the value.
        unsafe {
            let handle = CreatePopupMenu().ok()?;
            let mut verbs = Verbs { menu, handle, found: Vec::new() };
            verbs.menu.QueryContextMenu(handle, 0, FIRST, LAST, CMF_NORMAL).ok().ok()?;
            verbs.found = (0..GetMenuItemCount(Some(handle)).max(0))
                .map(|row| GetMenuItemID(handle, row))
                .filter(|id| (FIRST..=LAST).contains(id))
                .map(|id| (menu::verb(&verbs.menu, id - FIRST).to_ascii_lowercase(), id))
                .collect();
            Some(verbs)
        }
    }

    pub fn has(&self, verb: &str) -> bool {
        self.id(verb).is_some()
    }

    fn id(&self, verb: &str) -> Option<u32> {
        self.found.iter().find(|(name, _)| name == verb).map(|(_, id)| *id)
    }

    pub fn run(&self, owner: HWND, verb: &str, at: POINT) -> bool {
        let Some(id) = self.id(verb) else {
            let known: Vec<_> = self.found.iter().map(|(name, _)| name.as_str()).filter(|name| !name.is_empty()).collect();
            log::line(&format!("verb {verb} not found among {known:?}"));
            return false;
        };
        menu::invoke(&self.menu, owner, id, FIRST, at);
        true
    }
}

impl Drop for Verbs {
    fn drop(&mut self) {
        // SAFETY: the menu made above.
        let _ = unsafe { DestroyMenu(self.handle) };
    }
}
