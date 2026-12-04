//! How the auto-hidden bar keeps out of sight between reveals.
//!
//! Seen in g1 logs: the bar used to leave `WS_VISIBLE` while out of sight and turned visible on
//! the frame it came into view, while Windows' own auto-hidden taskbar never leaves
//! `WS_VISIBLE` (it keeps 2 px on screen, drawing nothing there). The likely cause of the one
//! frame without its material the owner sees on each reveal: DWM sets up the composition of a
//! window that shows again, its system backdrop or accent included, only once it shows.
//!
//! So the bar parks where it always did (right under its monitor) and, when that spot touches no
//! monitor, stays visible there cloaked and is uncloaked a slide step before it comes into view.
//! Expected, not proven on a session that renders Mica or Acrylic: a cloaked window keeps its
//! composition, so the material is ready by the first frame the bar is on screen. When another
//! monitor covers the spot (a display stacked below), the bar is hidden there as before.

use crate::appbar::Rect;

/// The window state of the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presence {
    /// `WS_VISIBLE`.
    pub visible: bool,
    /// `DWMWA_CLOAK`.
    pub cloaked: bool,
}

pub const SHOWN: Presence = Presence { visible: true, cloaked: false };
/// Out of sight, cloaked on a park that touches no monitor.
pub const CLOAKED: Presence = Presence { visible: true, cloaked: true };
/// Out of sight the way it was before cloaking: hidden.
pub const HIDDEN: Presence = Presence { visible: false, cloaked: false };

/// True when `rect` overlaps none of `monitors`: a window there shows nowhere. Monitors that
/// could not be listed (`None`) count as covering it.
pub fn clear(rect: Rect, monitors: Option<&[Rect]>) -> bool {
    monitors.is_some_and(|all| {
        !all.iter().any(|m| rect.left < m.right && m.left < rect.right && rect.top < m.bottom && m.top < rect.bottom)
    })
}

/// The state the bar wants once the slide sits at `shown` (0 out of sight, 1 in place) on its
/// way to `want_shown`. Out of sight it is cloaked when its park is clear of every monitor
/// (`park_clear`, only asked then), else hidden.
pub fn presence(autohide: bool, want_shown: bool, shown: f32, park_clear: impl FnOnce() -> bool) -> Presence {
    if !(autohide && !want_shown && shown <= 0.0) {
        SHOWN
    } else if park_clear() {
        CLOAKED
    } else {
        HIDDEN
    }
}

/// The native calls the bar's presence needs.
pub trait Native {
    /// The bar's real rect touches no monitor now; false when that cannot be read.
    fn clear(&mut self) -> bool;
    /// Sets `DWMWA_CLOAK`; true when it took.
    fn cloak(&mut self, on: bool) -> bool;
    /// Moves the bar to its slide spot, shown or hidden; true when it moved.
    fn place(&mut self, show: bool) -> bool;
    /// Hides the bar where it is; true when it did.
    fn hide(&mut self) -> bool;
}

/// Takes the cloak off. A visible bar is uncloaked where it is only while its real rect touches
/// no monitor; otherwise, or when that uncloak fails, it takes main's path: hidden first, then
/// uncloaked hidden, so the slide shows it. A bar that cannot be hidden keeps its cloak.
pub fn uncloak(now: Presence, native: &mut impl Native) -> Presence {
    let mut state = now;
    if !state.cloaked || (state.visible && native.clear() && native.cloak(false)) {
        state.cloaked = false;
        return state;
    }
    if state.visible {
        if !native.hide() {
            return state;
        }
        state.visible = false;
    }
    state.cloaked = !native.cloak(false);
    state
}

/// Moves the bar from `now` towards `next`. The cloak comes off ([`uncloak`]) ahead of a move
/// into view or onto main's hidden path, and goes on once the bar left the screen; a hidden bar
/// is cloaked before it shows. Only the calls that worked change the state returned: a bar that
/// cannot be cloaked out of sight is hidden instead, one still cloaked is not shown from hidden,
/// and a failed move changes nothing after it.
pub fn step(now: Presence, next: Presence, native: &mut impl Native) -> Presence {
    let mut state = if next.cloaked { now } else { uncloak(now, native) };
    if !state.visible && next.cloaked && native.cloak(true) {
        state.cloaked = true;
    }
    let show = next.visible && (state.visible || state.cloaked == next.cloaked);
    if !native.place(show) {
        return state;
    }
    state.visible = show;
    if next.cloaked && !state.cloaked && state.visible {
        if native.cloak(true) {
            state.cloaked = true;
        } else if native.hide() {
            state.visible = false;
        }
    }
    state
}

/// The bar is where and as the slide wants it; out of sight, hidden counts as cloaked.
pub fn settled(now: Presence, want: Presence, moved: bool) -> bool {
    moved && (now == want || (want != SHOWN && !now.visible))
}

/// Whether a request to slide to `show` starts a slide: a change of target with auto-hide on,
/// or a reveal while the bar is not yet as its last slide wanted (`settled`), so a failed reveal
/// is tried again by the next one and a reveal on its way is left alone.
pub fn rearms(autohide: bool, want_shown: bool, show: bool, settled: bool) -> bool {
    (autohide && want_shown != show) || (show && !settled)
}

/// A reveal (edge, key, shell surface) is still due: the bar is meant out of sight, or its
/// reveal did not settle.
pub fn reveal_due(want_shown: bool, settled: bool) -> bool {
    !want_shown || !settled
}

/// The shell's start check: the bar is up once it is on screen, or once it drew while out of
/// sight. A visible bar that is cloaked, or whose cloak could not be read (`None`), has not
/// shown anything yet.
pub fn ready_at_start(visible: bool, cloaked: Option<bool>, painted: bool) -> bool {
    (visible && cloaked == Some(false)) || painted
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: Rect = Rect { left: 0, top: 0, right: 1280, bottom: 800 };
    /// Where main parks the 48 px bar of `PRIMARY`.
    const PARK: Rect = Rect { left: 0, top: 800, right: 1280, bottom: 848 };
    const LOWER: Rect = Rect { left: 0, top: 800, right: 1280, bottom: 1600 };

    #[test]
    fn the_hidden_bar_stays_a_visible_window_cloaked() {
        // In g1 the old bar left WS_VISIBLE while out of sight; Windows' own bar never does.
        assert_eq!(presence(true, false, 0.0, || true), CLOAKED);
        for (want, shown) in [(true, 0.0), (true, 0.5), (true, 1.0), (false, 0.5), (false, 1.0)] {
            assert_eq!(presence(true, want, shown, || panic!("asked in view")), SHOWN, "want {want} at {shown}");
        }
        assert_eq!(presence(false, true, 1.0, || true), SHOWN);
        // Auto-hide just turned off while the bar was out of sight: it slides back in, uncloaked.
        assert_eq!(presence(false, true, 0.0, || true), SHOWN);
    }

    #[test]
    fn a_park_on_another_monitor_is_hidden_as_before() {
        assert!(clear(PARK, Some(&[PRIMARY])));
        assert!(clear(PARK, Some(&[PRIMARY, Rect::new(1280, 0, 3200, 1080)])));
        // A display stacked below: main's path, hidden, and the park stays main's spot.
        assert!(!clear(PARK, Some(&[PRIMARY, LOWER])));
        assert!(!clear(PARK, Some(&[PRIMARY, Rect::new(-640, 800, 640, 1520)])));
        assert_eq!(presence(true, false, 0.0, || clear(PARK, Some(&[PRIMARY, LOWER]))), HIDDEN);
        // The monitors could not be listed: not known to be clear, so hidden as before.
        assert!(!clear(PARK, None));
    }

    /// Records the native calls, failing the ones asked.
    #[derive(Default)]
    struct Fake {
        calls: Vec<&'static str>,
        /// The real rect touches a monitor.
        covered: bool,
        fail_cloak: bool,
        /// Uncloak calls left to fail.
        fail_uncloak: u8,
        fail_place: bool,
        fail_hide: bool,
    }

    impl Native for Fake {
        fn clear(&mut self) -> bool {
            !self.covered
        }
        fn cloak(&mut self, on: bool) -> bool {
            self.calls.push(if on { "cloak" } else { "uncloak" });
            if on {
                return !self.fail_cloak;
            }
            let fails = self.fail_uncloak > 0;
            self.fail_uncloak = self.fail_uncloak.saturating_sub(1);
            !fails
        }
        fn place(&mut self, show: bool) -> bool {
            self.calls.push(if show { "place shown" } else { "place hidden" });
            !self.fail_place
        }
        fn hide(&mut self) -> bool {
            self.calls.push("hide");
            !self.fail_hide
        }
    }

    fn run(f: impl FnOnce(&mut Fake) -> Presence, fake: Fake) -> (Presence, Vec<&'static str>) {
        let mut fake = fake;
        let p = f(&mut fake);
        (p, fake.calls)
    }

    const COVERED: Fake = Fake { calls: Vec::new(), covered: true, fail_cloak: false, fail_uncloak: 0, fail_place: false, fail_hide: false };

    #[test]
    fn a_reveal_uncloaks_before_the_bar_moves_in() {
        // The reveal uncloaks the bar where it waits, its rect still clear, without moving it.
        assert_eq!(run(|n| uncloak(CLOAKED, n), Fake::default()), (SHOWN, vec!["uncloak"]));
        assert_eq!(run(|n| step(SHOWN, SHOWN, n), Fake::default()), (SHOWN, vec!["place shown"]));
        // Hiding cloaks once the bar left the screen.
        assert_eq!(run(|n| step(SHOWN, CLOAKED, n), Fake::default()), (CLOAKED, vec!["place shown", "cloak"]));
        // At start the bar is still hidden: cloaked first, then shown out of sight.
        assert_eq!(run(|n| step(HIDDEN, CLOAKED, n), Fake::default()), (CLOAKED, vec!["cloak", "place shown"]));
        // Main's path: hidden out of sight, shown on the first slide step.
        assert_eq!(run(|n| step(SHOWN, HIDDEN, n), Fake::default()), (HIDDEN, vec!["place hidden"]));
        assert_eq!(run(|n| step(HIDDEN, SHOWN, n), Fake::default()), (SHOWN, vec!["place shown"]));
        // A display came over the cloaked park before a reflow: hidden there, then uncloaked.
        assert_eq!(run(|n| step(CLOAKED, HIDDEN, n), COVERED), (HIDDEN, vec!["hide", "uncloak", "place hidden"]));
    }

    #[test]
    fn a_display_over_the_park_hides_the_bar_before_it_uncloaks() {
        // Cloaked at y=800, then a display came below: the real rect is not clear, so the bar is
        // hidden before the cloak comes off, and the slide shows it as on main.
        assert_eq!(run(|n| uncloak(CLOAKED, n), COVERED), (HIDDEN, vec!["hide", "uncloak"]));
        // The hide fails: the cloak stays, at the reveal and on a slide step whose move fails too.
        let (now, calls) = run(|n| uncloak(CLOAKED, n), Fake { fail_hide: true, ..COVERED });
        assert_eq!((now, calls), (CLOAKED, vec!["hide"]));
        let (now, calls) = run(|n| step(now, SHOWN, n), Fake { fail_hide: true, fail_place: true, ..COVERED });
        assert_eq!((now, calls), (CLOAKED, vec!["hide", "place shown"]));
        assert!(!settled(now, SHOWN, false));
        // Auto-hide turned off while parked reaches the same step: checked there too.
        assert_eq!(run(|n| step(CLOAKED, SHOWN, n), COVERED), (SHOWN, vec!["hide", "uncloak", "place shown"]));
        assert_eq!(run(|n| step(CLOAKED, SHOWN, n), Fake { fail_hide: true, ..COVERED }), (CLOAKED, vec!["hide", "place shown"]));
    }

    #[test]
    fn only_the_native_calls_that_worked_change_the_state() {
        // A failed uncloak falls back at once to main's path: hidden, uncloaked, shown by the slide.
        let (now, calls) = run(|n| uncloak(CLOAKED, n), Fake { fail_uncloak: 1, ..Fake::default() });
        assert_eq!((now, calls), (HIDDEN, vec!["uncloak", "hide", "uncloak"]));
        assert_eq!(run(|n| step(now, SHOWN, n), Fake::default()), (SHOWN, vec!["place shown"]));
        // Not even hidden does the cloak come off: the bar stays hidden, and the next move tries again.
        let stuck = Presence { visible: false, cloaked: true };
        assert_eq!(run(|n| uncloak(CLOAKED, n), Fake { fail_uncloak: 2, ..Fake::default() }).0, stuck);
        let (now, calls) = run(|n| step(stuck, SHOWN, n), Fake { fail_uncloak: 1, ..Fake::default() });
        assert_eq!((now, calls), (stuck, vec!["uncloak", "place hidden"]));
        assert!(!settled(now, SHOWN, true));
        assert_eq!(run(|n| step(now, SHOWN, n), Fake::default()), (SHOWN, vec!["uncloak", "place shown"]));
        // A bar that cannot be cloaked out of sight is hidden instead, which counts as out of sight.
        let (now, calls) = run(|n| step(SHOWN, CLOAKED, n), Fake { fail_cloak: true, ..Fake::default() });
        assert_eq!((now, calls), (HIDDEN, vec!["place shown", "cloak", "hide"]));
        assert!(settled(now, CLOAKED, true));
        // At start, a bar that cannot be cloaked stays hidden.
        assert_eq!(run(|n| step(HIDDEN, CLOAKED, n), Fake { fail_cloak: true, ..Fake::default() }), (HIDDEN, vec!["cloak", "place hidden"]));
        // A failed move does not cloak the bar where it still is.
        let (now, calls) = run(|n| step(SHOWN, CLOAKED, n), Fake { fail_place: true, ..Fake::default() });
        assert_eq!((now, calls), (SHOWN, vec!["place shown"]));
        assert!(!settled(now, CLOAKED, false));
    }

    #[test]
    fn a_reveal_that_did_not_settle_is_tried_again_by_the_next() {
        // The last show failed (hidden) or the move failed after the uncloak took: not settled.
        let (now, _) = run(|n| step(HIDDEN, SHOWN, n), Fake { fail_place: true, ..Fake::default() });
        assert!(!settled(now, SHOWN, false));
        let (now, _) = run(|n| step(CLOAKED, SHOWN, n), Fake { fail_place: true, ..Fake::default() });
        assert_eq!(now, SHOWN);
        assert!(!settled(now, SHOWN, false));
        // A fresh reveal (edge, key, surface) slides again, auto-hide on or off, and the edge is
        // still watched.
        assert!(rearms(true, true, true, false));
        assert!(rearms(false, true, true, false));
        assert!(reveal_due(true, false));
        // A reveal on its way is left alone, so holding the pointer at the edge does not restart it.
        assert!(!rearms(true, true, true, true));
        assert!(!reveal_due(true, true));
        // Out of sight, as on main.
        assert!(rearms(true, false, true, true));
        assert!(!rearms(false, false, true, true));
        assert!(reveal_due(false, true));
    }

    #[test]
    fn a_cloaked_bar_is_ready_once_it_drew() {
        assert!(ready_at_start(true, Some(false), false));
        assert!(!ready_at_start(true, Some(true), false));
        assert!(ready_at_start(true, Some(true), true));
        // The cloak could not be read: it waits for the drawing too.
        assert!(!ready_at_start(true, None, false));
        assert!(ready_at_start(true, None, true));
        assert!(ready_at_start(false, Some(false), true));
        assert!(!ready_at_start(false, Some(false), false));
    }
}
