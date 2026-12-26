//! The chrome's right-click menus: a tab's, the places behind Back and Forward, and the window's
//! own. A menu runs a modal loop, so none is opened while the frame is borrowed.

use super::*;
use crate::tab_menu::{Close, closing};
use menu::CommandItem;

const CLOSE_GLYPH: char = '\u{E711}';
const DUPLICATE_GLYPH: char = '\u{E8C8}';
const NO_GLYPH: char = ' ';
/// Explorer's history menu goes no further back.
const PLACES: usize = 10;

/// A right click at client point (`x`, `y`).
pub(super) fn show(hwnd: HWND, x: i32, y: i32) {
    let Some(hit) = with(hwnd, |f| f.hit(x, y)) else { return };
    let mut at = POINT { x, y };
    unsafe { let _ = ClientToScreen(hwnd, &mut at); }
    match hit {
        Hit::Tab(index) | Hit::TabClose(index) => tab(hwnd, index, at),
        Hit::Back => history(hwnd, Move::Back, at),
        Hit::Forward => history(hwnd, Move::Forward, at),
        _ => {}
    }
}

fn tab(hwnd: HWND, index: usize, at: POINT) {
    const COMMANDS: [Option<Close>; 4] = [Some(Close::This), Some(Close::Others), Some(Close::Right), None];
    let Some(Some((id, count, s))) = with(hwnd, |f| Some((f.tabs.get(index)?.id, f.tabs.len(), f.s))) else { return };
    let close_label = format!("{}\tCtrl+W", s.close_tab);
    let labels = [&close_label, s.close_other_tabs, s.close_tabs_right, s.duplicate_tab];
    let glyphs = [CLOSE_GLYPH, NO_GLYPH, NO_GLYPH, DUPLICATE_GLYPH];
    let items: Vec<_> = COMMANDS.iter().zip(labels).zip(glyphs).zip(1..)
        .map(|(((command, label), glyph), id)| {
            if command.is_some_and(|what| closing(what, index, count).is_empty()) {
                CommandItem::Disabled(label.to_owned(), glyph)
            } else {
                CommandItem::Item(id, label.to_owned(), glyph)
            }
        })
        .collect();
    let Some(&command) = menu::track_commands(at, &items, false).and_then(|id| COMMANDS.get(id as usize - 1)) else { return };
    with(hwnd, |f| {
        // The menu let the window go on: the tab may have moved or gone.
        let Some(index) = f.tabs.iter().position(|t| t.id == id) else { return };
        match command {
            Some(what) => {
                if what != Close::This {
                    f.switch(index);
                }
                for i in closing(what, index, f.tabs.len()) {
                    f.close_tab(i);
                }
            }
            None => f.duplicate_tab(index),
        }
        f.draw();
    });
}

fn history(hwnd: HWND, direction: Move, at: POINT) {
    let Some(Some((id, places))) = with(hwnd, |f| {
        let tab = f.tab()?;
        Some((tab.id, tab.history.places(direction).take(PLACES).cloned().collect::<Vec<_>>()))
    }) else { return };
    let items: Vec<_> = places.iter().zip(1..)
        .map(|(place, id)| CommandItem::Item(id, place.title().replace('&', "&&"), NO_GLYPH))
        .collect();
    let Some(index) = menu::track_commands(at, &items, false).map(|id| id as usize - 1) else { return };
    with(hwnd, |f| {
        if f.tab().is_some_and(|t| t.id == id && t.history.places(direction).nth(index) == places.get(index)) {
            f.clear_search();
            let tab = &mut f.tabs[f.active];
            tab.invalidate_address();
            tab.go_to_place(direction, index);
            f.draw();
        }
    });
}

/// The window menu (Alt+Space, a right click on the title bar, the taskbar), at screen point `at`.
/// The frame has no `WS_SYSMENU` (DWM would paint its caption buttons), hence no menu of its own:
/// Windows' localized one is borrowed from a hidden window that has the style.
pub(super) fn system(hwnd: HWND, at: POINT) {
    unsafe {
        let Ok(owner) = CreateWindowExW(
            WINDOW_EX_STYLE(0), w!("STATIC"), PCWSTR::null(), WS_OVERLAPPEDWINDOW, 0, 0, 0, 0, None, None, None, None,
        ) else { return };
        let menu = GetSystemMenu(owner, false);
        let zoomed = IsZoomed(hwnd).as_bool();
        for (command, enabled) in [
            (SC_RESTORE, zoomed), (SC_MOVE, !zoomed), (SC_SIZE, !zoomed),
            (SC_MINIMIZE, true), (SC_MAXIMIZE, !zoomed), (SC_CLOSE, true),
        ] {
            let _ = EnableMenuItem(menu, command, MF_BYCOMMAND | if enabled { MF_ENABLED } else { MF_GRAYED });
        }
        let _ = SetMenuDefaultItem(menu, SC_CLOSE, 0);
        let picked = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, at.x, at.y, hwnd, None).0;
        let _ = DestroyWindow(owner);
        if picked != 0 {
            let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(picked as usize), LPARAM(0));
        }
    }
}

/// The window menu where Alt+Space opens it.
pub(super) fn system_at_corner(hwnd: HWND) {
    let mut at = POINT::default();
    unsafe { let _ = ClientToScreen(hwnd, &mut at); }
    system(hwnd, at);
}

impl Frame {
    /// The same folder in a tab of its own, right after the one it comes from.
    fn duplicate_tab(&mut self, index: usize) {
        let Some(place) = self.tabs.get(index).and_then(|t| t.history.current().cloned()) else { return };
        if let Err(error) = self.add_tab(&place) {
            log::line(&format!("duplicate tab failed: {error}"));
            return;
        }
        if let Some(tab) = self.tabs.pop() {
            self.active = index + 1;
            self.tabs.insert(self.active, tab);
        }
        self.sync_edit();
    }
}
