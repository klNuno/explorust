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
    found: Vec<(&'static str, u32)>,
}

impl Verbs {
    /// The commands of `what`: the view's selection, all of its items, or its background.
    pub fn of(view: &IShellView, what: _SVGIO, wanted: &[&'static str]) -> Option<Verbs> {
        // SAFETY: a shell call on this STA thread.
        Verbs::new(unsafe { view.GetItemObject(what) }.ok()?, wanted)
    }

    pub fn new(menu: IContextMenu, wanted: &[&'static str]) -> Option<Verbs> {
        // SAFETY: shell calls on this STA thread; the menu lives as long as the value.
        unsafe {
            let handle = CreatePopupMenu().ok()?;
            let mut verbs = Verbs { menu, handle, found: Vec::with_capacity(wanted.len()) };
            verbs.menu.QueryContextMenu(handle, 0, FIRST, LAST, CMF_NORMAL).ok().ok()?;
            let count = GetMenuItemCount(Some(handle)).max(0);
            for row in 0..count {
                let id = GetMenuItemID(handle, row);
                if !(FIRST..=LAST).contains(&id) {
                    continue;
                }
                let name = menu::verb(&verbs.menu, id - FIRST);
                if let Some(&matched) = wanted.iter().find(|w| name.eq_ignore_ascii_case(w))
                    && !verbs.found.iter().any(|(seen, _)| *seen == matched)
                {
                    verbs.found.push((matched, id));
                    if verbs.found.len() == wanted.len() {
                        break;
                    }
                }
            }
            Some(verbs)
        }
    }

    pub fn has(&self, verb: &str) -> bool {
        self.id(verb).is_some()
    }

    fn id(&self, verb: &str) -> Option<u32> {
        self.found.iter().find(|(name, _)| name.eq_ignore_ascii_case(verb)).map(|(_, id)| *id)
    }

    pub fn run(&self, owner: HWND, verb: &str, at: POINT) -> bool {
        let Some(id) = self.id(verb) else {
            let known: Vec<_> = unsafe {
                (0..GetMenuItemCount(Some(self.handle)).max(0))
                    .map(|row| GetMenuItemID(self.handle, row))
                    .filter(|id| (FIRST..=LAST).contains(id))
                    .map(|id| menu::verb(&self.menu, id - FIRST).to_ascii_lowercase())
                    .filter(|name| !name.is_empty())
                    .collect()
            };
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
