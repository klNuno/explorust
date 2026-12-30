//! Which buttons the folder and the selection bring to the command bar.

use super::*;
use crate::contextual;
use crate::win::verbs::Verbs;
use windows::Win32::UI::Shell::BHID_SFUIObject;

/// What the buttons on screen were made for: the browser, its folder, and the selection's age.
pub(super) type Made = (usize, Option<Pidl>, usize);

/// Past this many selected items their kinds are not read, and bring no button.
const READ: usize = 64;

impl Frame {
    pub(super) fn refresh_extras(&mut self) {
        let Some(tab) = self.tab() else { return };
        let made = (tab.browser().id, tab.history.current().cloned(), self.selection_changes);
        if self.extras_for.as_ref() == Some(&made) {
            return;
        }
        let bin = shell::is_recycle_bin(tab.history.current());
        let selected = tab.shell_view().map(|view| shell::selected_names(&view, READ)).unwrap_or(Some(Vec::new()));
        let extras = selected.map(|names| contextual::extras(bin, tab.path.as_deref(), &names)).unwrap_or_default();
        self.extras = extras;
        self.extras_for = Some(made);
        self.extra_spans_width = None;
    }

    /// The buttons the window is too narrow for.
    pub(super) fn extras_without_room(&self) -> Vec<Extra> {
        let shown = |extra: Extra| self.extra_spans.iter().any(|span| span.hit == Hit::Cmd(Cmd::Extra(extra)));
        self.extras.iter().copied().filter(|&extra| !shown(extra)).collect()
    }

    /// The left edge and the width of a command, where its menu opens.
    pub(super) fn command_span(&self, cmd: Cmd) -> (f32, f32) {
        self.stops.iter().find(|stop| stop.hit == Hit::Cmd(cmd)).map_or((0.0, 0.0), |stop| (stop.left, stop.width))
    }

    /// The commands of the folder on screen, as an item of its parent.
    pub(super) fn folder_verbs(&self, wanted: &[&'static str]) -> Option<Verbs> {
        let item = self.tab()?.history.current()?.item().ok()?;
        // SAFETY: a shell call on this STA thread.
        Verbs::new(unsafe { item.BindToHandler(None, &BHID_SFUIObject) }.ok()?, wanted)
    }

    pub(super) fn on_this_pc(&self) -> bool {
        self.tab().and_then(|tab| tab.history.current()) == shell::this_pc().as_ref()
    }

    pub(super) fn show_properties(&mut self, view: &IShellView, selected: bool) {
        let Some(tab) = self.tab() else { return };
        let items = if selected {
            shell::selection(view).unwrap_or_default()
        } else {
            tab.history.current().cloned().into_iter().collect()
        };
        if !items.is_empty() {
            self.submit_operation(tab.id, operations::Action::Properties(items));
        }
    }
}
