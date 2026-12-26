//! The tooltips of the tabs, navigation buttons and command bar.

use super::*;
use crate::contextual::Extra;

/// How long the pointer rests before a tooltip, as Windows' own.
const DELAY_MS: u32 = 500;
/// Between the control and its tooltip, in DIPs.
const GAP: f32 = 6.0;

impl Frame {
    /// The pointer moved to another control.
    pub(super) fn tip_pointer_moved(&mut self) {
        self.hide_tip();
        if !matches!(self.hover, Hit::None | Hit::Caption) {
            // SAFETY: a timer of our own window; the same one is restarted.
            unsafe { SetTimer(Some(self.hwnd), TIMER_TIP, DELAY_MS, None) };
        }
    }

    pub(super) fn hide_tip(&mut self) {
        // SAFETY: a timer of our own window, there or not.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_TIP) };
        if let Some(tip) = &mut self.tip {
            tip.hide();
        }
    }

    /// The pointer rested on the hovered control.
    pub(super) fn show_tip(&mut self) {
        // SAFETY: a timer of our own window.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_TIP) };
        if self.pressed != Hit::None || self.tear.is_some() {
            return;
        }
        let Some(text) = self.tip_text() else { return };
        let Some((left, top, width)) = self.tip_place() else { return };
        let k = self.scale();
        let mut at = POINT { x: ((left + width / 2.0) * k) as i32, y: ((top - GAP) * k) as i32 };
        // SAFETY: converts a point of our own window.
        let _ = unsafe { ClientToScreen(self.hwnd, &mut at) };
        if self.tip.is_none() {
            self.tip = menu::TrackingTip::new(self.hwnd);
        }
        if let Some(tip) = &mut self.tip {
            tip.show_above(&text, at.x, at.y);
        }
    }

    /// The hovered control's left, top and width.
    fn tip_place(&self) -> Option<(f32, f32, f32)> {
        if let Hit::TabClose(tab) = self.hover {
            let tab = self.stops.iter().find(|stop| stop.hit == Hit::Tab(tab))?;
            return Some((tab.left + tab.width - 32.0, tab.top, 32.0));
        }
        // A disabled control is no stop, and Explorer gives it no tooltip.
        self.stops.iter().find(|stop| stop.hit == self.hover).map(|stop| (stop.left, stop.top, stop.width))
    }

    fn tip_text(&self) -> Option<String> {
        let tips = &self.s.tips;
        let tab = self.tab()?;
        let place = |m| tab.history.places(m).next().map(Pidl::title);
        let named = |text: &str, name: String| Some(text.replace("{}", &name));
        match self.hover {
            Hit::Back => named(tips.back, place(Move::Back)?),
            Hit::Forward => named(tips.forward, place(Move::Forward)?),
            Hit::Up => named(tips.up, tab.crumbs.iter().rev().nth(1)?.0.clone()),
            Hit::Refresh => named(tips.refresh, tab.title.clone()),
            Hit::TabClose(_) => Some(tips.close_tab.to_owned()),
            Hit::NewTab => Some(tips.new_tab.to_owned()),
            Hit::Tab(i) => self.tabs.get(i).map(|tab| tab.title.clone()),
            Hit::Cmd(Cmd::Extra(Extra::SetBackground)) => Some(tips.background.to_owned()),
            Hit::Cmd(Cmd::Extra(_) | Cmd::More) => None,
            Hit::Cmd(cmd) => Some(tips.commands[cmd_index(cmd)?].to_owned()),
            _ => None,
        }
    }
}

/// A command's place in `text::Tips::commands`.
fn cmd_index(cmd: Cmd) -> Option<usize> {
    [Cmd::New, Cmd::Cut, Cmd::Copy, Cmd::Paste, Cmd::Rename, Cmd::Share, Cmd::Delete, Cmd::Sort, Cmd::View, Cmd::Details]
        .into_iter()
        .position(|known| known == cmd)
}
