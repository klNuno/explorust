//! The panes around the items: navigation and preview are the browser's own, details is ours.

use super::*;
use crate::panes::{Panes, Right};

/// A branch of the tree fills on another thread: the folder is asked for again until it is there.
const REVEAL_TRIES: usize = 30;
const REVEAL_WAIT_MS: u32 = 60;

impl Frame {
    fn toggle_details(&mut self) -> windows_core::Result<()> {
        if let Some(pane) = self.details.as_ref() {
            self.canvas.remove_layer(&pane.canvas)?;
            self.details = None;
        } else {
            // One pane at a time on the right, as in File Explorer.
            if self.panes.preview {
                self.set_panes(Panes { preview: false, ..self.panes })?;
            }
            self.details = Some(Pane::new(&self.canvas, self.detail_rect(), self.scale())?);
        }
        self.details_for = None;
        if let Some(tab) = self.tab() {
            tab.set_rect(self.view_rect());
        }
        Ok(())
    }

    pub(super) fn right_pane(&self) -> Right {
        match (self.details.is_some(), self.panes.preview) {
            (true, _) => Right::Details,
            (_, true) => Right::Preview,
            _ => Right::None,
        }
    }

    /// Shows or hides the details pane, in this window and the next ones.
    pub(super) fn choose_details(&mut self) -> windows_core::Result<()> {
        self.toggle_details().map(|()| shell::set_right_pane(self.right_pane()))
    }

    /// Shows or hides the preview pane, in this window and the next ones.
    pub(super) fn choose_preview(&mut self) -> windows_core::Result<()> {
        self.toggle_preview().map(|()| shell::set_right_pane(self.right_pane()))
    }

    /// Opens the window with the panes the last one was left with. A window prepared ahead may
    /// have been built before that choice.
    pub(super) fn restore_panes(&mut self) {
        let navigation = shell::navigation_pane_visible();
        if navigation != self.panes.navigation && let Err(error) = self.set_panes(Panes { navigation, ..self.panes }) {
            log::line(&format!("navigation pane {navigation}: {error}"));
        }
        let (now, wanted) = (self.right_pane(), shell::right_pane());
        let done = match wanted {
            _ if wanted == now => Ok(()),
            Right::Details => self.toggle_details(),
            Right::Preview => self.toggle_preview(),
            Right::None if now == Right::Details => self.toggle_details(),
            Right::None => self.toggle_preview(),
        };
        if let Err(error) = done {
            log::line(&format!("right pane {wanted:?}: {error}"));
        }
    }

    fn toggle_preview(&mut self) -> windows_core::Result<()> {
        if self.details.is_some() {
            self.toggle_details()?;
        }
        self.set_panes(Panes { preview: !self.panes.preview, ..self.panes })
    }

    pub(super) fn toggle_navigation_pane(&mut self) -> windows_core::Result<()> {
        self.set_panes(Panes { navigation: !self.panes.navigation, ..self.panes })?;
        shell::set_navigation_pane_visible(self.panes.navigation);
        Ok(())
    }

    /// Every tab gets a browser with these panes: it chooses them when it builds its frames.
    fn set_panes(&mut self, panes: Panes) -> windows_core::Result<()> {
        self.drain_navigation();
        let focused = unsafe { GetFocus() };
        let focused_view = self.tab().is_some_and(|tab| tab.focused_items(focused).is_some());
        let hosts = self.tabs.iter().map(|tab| tab.browser_with(panes)).collect::<windows_core::Result<Vec<_>>>()?;
        for (index, (tab, host)) in self.tabs.iter_mut().zip(hosts).enumerate() {
            tab.replace_browser(host, panes, index == self.active);
        }
        if focused_view {
            self.focus_view();
        }
        self.panes = panes;
        Ok(())
    }

    /// Opens the navigation tree down to the current folder.
    pub(super) fn reveal_in_tree(&mut self) {
        // SAFETY: a timer of our own window.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_REVEAL) };
        let Some(shown) = self.tab().map(Tab::reveal_in_tree) else { return };
        self.reveal_tries += 1;
        match shown {
            Ok(()) => {}
            Err(_) if self.reveal_tries < REVEAL_TRIES => {
                // SAFETY: as above.
                unsafe { SetTimer(Some(self.hwnd), TIMER_REVEAL, REVEAL_WAIT_MS, None) };
            }
            Err(error) => log::line(&format!("navigation pane: cannot show the current folder: {error}")),
        }
    }
}
