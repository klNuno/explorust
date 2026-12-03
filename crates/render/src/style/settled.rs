//! What DWM took, window by window. A surface paints from its own window's settled plan
//! ([`material::settle`]): a refused backdrop, or for a framed window a refused frame extension,
//! gives that window alone the solid colour, until a later apply or extension succeeds.

use super::Style;
use super::material::{self, Env, Plan};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub style: Style,
    /// The plan as resolved, before DWM answered.
    pub plan: Plan,
    /// DWM took the backdrop (and a popup's frame extension, or the accent policy).
    pub backdrop: bool,
    /// The latest `DwmExtendFrameIntoClientArea` of a framed window (Files) succeeded.
    pub margins: bool,
}

impl Entry {
    pub fn settled(&self) -> Plan {
        material::settle(self.plan, self.backdrop && self.margins)
    }
}

/// The settled state of every bound window, by HWND.
#[derive(Default)]
pub struct Windows(Vec<(isize, Entry)>);

impl Windows {
    /// Records the plan just applied to `hwnd` and DWM's answer, keeps the window's latest
    /// margin result, and returns what the window paints now.
    pub fn applied(&mut self, hwnd: isize, style: Style, plan: Plan, backdrop: bool) -> Plan {
        let entry = match self.0.iter_mut().find(|(h, _)| *h == hwnd) {
            Some((_, entry)) => entry,
            None => {
                self.0.push((hwnd, Entry { style, plan, backdrop, margins: true }));
                &mut self.0.last_mut().expect("just pushed").1
            }
        };
        *entry = Entry { style, plan, backdrop, ..*entry };
        entry.settled()
    }

    /// Records a framed window's latest frame extension. True when what it paints changed.
    pub fn margins(&mut self, hwnd: isize, ok: bool) -> bool {
        let Some((_, entry)) = self.0.iter_mut().find(|(h, _)| *h == hwnd) else { return false };
        let before = entry.settled();
        entry.margins = ok;
        entry.settled() != before
    }

    pub fn get(&self, hwnd: isize) -> Option<Entry> {
        self.0.iter().find(|(h, _)| *h == hwnd).map(|(_, e)| *e)
    }

    pub fn remove(&mut self, hwnd: isize) {
        self.0.retain(|(h, _)| *h != hwnd);
    }
}

/// Whether a bound window applies its material again: its style or Windows' state changed, or
/// composition changed (DWM may now take what it refused, with an identical [`Env`]).
pub fn reapply(applied: (Style, Env), now: (Style, Env), composition_changed: bool) -> bool {
    composition_changed || applied != now
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Material;
    use crate::style::material::{Kind, Route, plan};

    const DARK: Env = Env { dark: true, transparency: true, battery_saver: false, high_contrast: None };
    const MICA: Style = Style { material: Material::Mica, opacity: 30 };

    fn mica() -> Plan {
        plan(Material::Mica, 30, Kind::Framed, DARK)
    }

    #[test]
    fn two_windows_keep_their_own_dwm_results_and_the_failed_one_recovers() {
        let mut w = Windows::default();
        let (a, b) = (1, 2);
        // A's frame extension fails, then B binds with every call taken.
        w.applied(a, MICA, mica(), true);
        assert!(w.margins(a, false));
        w.applied(b, MICA, mica(), true);
        assert!(!w.margins(b, true));
        assert_eq!(w.get(a).unwrap().settled().route, Route::Solid, "A keeps its own failure");
        assert_eq!(w.get(b).unwrap().settled().route, Route::SystemMica, "B never paints A's failure");
        // The reverse: B's backdrop is refused, A is not touched by it.
        w.applied(b, MICA, mica(), false);
        assert_eq!(w.get(b).unwrap().settled().route, Route::Solid);
        // A's later successful extension (a resize) recovers A alone.
        assert!(w.margins(a, true));
        assert_eq!(w.get(a).unwrap().settled().route, Route::SystemMica);
        assert_eq!(w.get(b).unwrap().settled().route, Route::Solid);
        // B recovers on its next successful apply.
        assert_eq!(w.applied(b, MICA, mica(), true).route, Route::SystemMica);
        // A new apply keeps the latest margin result of a framed window.
        assert!(w.margins(a, false));
        assert_eq!(w.applied(a, MICA, mica(), true).route, Route::Solid);
        w.remove(a);
        assert_eq!(w.get(a), None);
        assert!(!w.margins(a, true), "an unbound window records nothing");
    }

    #[test]
    fn a_composition_change_retries_with_the_same_environment() {
        let now = (MICA, DARK);
        assert!(!reapply(now, now, false));
        assert!(reapply(now, now, true));
        assert!(reapply(now, (MICA, Env { dark: false, ..DARK }), false));
        assert!(reapply(now, (Style { opacity: 40, ..MICA }, DARK), false));
    }
}
