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

/// True when `rect` overlaps none of `monitors`: a window there shows nowhere.
pub fn clear(rect: Rect, monitors: &[Rect]) -> bool {
    !monitors
        .iter()
        .any(|m| rect.left < m.right && m.left < rect.right && rect.top < m.bottom && m.top < rect.bottom)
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
    /// Sets `DWMWA_CLOAK`; true when it took.
    fn cloak(&mut self, on: bool) -> bool;
    /// Moves the bar to its slide spot, shown or hidden; true when it moved.
    fn place(&mut self, show: bool) -> bool;
    /// Hides the bar where it is; true when it did.
    fn hide(&mut self) -> bool;
}

/// Moves the bar from `now` towards `next`. The cloak comes off ahead of a move into view and
/// goes on once the bar left the screen; a hidden bar is cloaked before it shows. Only the calls
/// that worked change the state returned: a failed uncloak is tried again on the next move, a bar
/// that cannot be cloaked out of sight is hidden instead, and a failed move changes nothing after
/// it.
pub fn step(now: Presence, next: Presence, native: &mut impl Native) -> Presence {
    let mut state = now;
    if now.cloaked && !next.cloaked && next.visible && native.cloak(false) {
        state.cloaked = false;
    }
    if !now.visible && next.cloaked && native.cloak(true) {
        state.cloaked = true;
    }
    // A hidden bar that could not be cloaked stays hidden out of sight.
    let show = next.visible && !(next.cloaked && !state.cloaked && !state.visible);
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
    // Hidden out of sight: no cloak left for the next reveal to take off.
    if !state.visible && state.cloaked && !next.cloaked && native.cloak(false) {
        state.cloaked = false;
    }
    state
}

/// The first thing a reveal does while the bar is cloaked out of sight: uncloak it where it is
/// when its real rect is still clear of every monitor (`clear`), else hide it there first (a
/// display came over it, or its last move failed) and uncloak it hidden, so the slide shows it
/// as before cloaking.
pub fn reveal_first(now: Presence, clear: bool, native: &mut impl Native) -> Presence {
    if !now.cloaked {
        return now;
    }
    let mut state = now;
    if !clear {
        if !native.hide() {
            return state;
        }
        state.visible = false;
    }
    if native.cloak(false) {
        state.cloaked = false;
    }
    state
}

/// The last resort once the slide retries ran out with the bar still cloaked in view: hidden,
/// uncloaked, shown again.
pub fn recover(now: Presence, native: &mut impl Native) -> Presence {
    let mut state = now;
    if native.hide() {
        state.visible = false;
    }
    if native.cloak(false) {
        state.cloaked = false;
    }
    if native.place(true) {
        state.visible = true;
    }
    state
}

/// The bar is as the slide wants it; out of sight, hidden counts as cloaked.
pub fn settled(now: Presence, want: Presence, moved: bool) -> bool {
    moved && (now == want || (want != SHOWN && !now.visible))
}

/// Recovery is due once the retries ran out: the bar should be in view but is still cloaked.
pub fn needs_recovery(now: Presence, want: Presence) -> bool {
    want == SHOWN && now.cloaked
}

/// Frames the slide timer keeps running at its target for a window not yet as wanted.
pub const RETRIES: u32 = 8;

/// Whether the slide timer runs on: before its target, or at it while the window is not settled
/// (a failed move or uncloak) for up to [`RETRIES`] frames, `retries` being those already spent.
pub fn keep_sliding(at_target: bool, settled: bool, retries: u32) -> bool {
    !at_target || (!settled && retries < RETRIES)
}

/// A reveal (edge, key, shell surface) is still due: the bar is meant out of sight, or is meant
/// shown but still cloaked.
pub fn reveal_due(want_shown: bool, cloaked: bool) -> bool {
    !want_shown || cloaked
}

/// Whether a request to slide to `show` starts a slide: a change of target with auto-hide on,
/// or any reveal while the bar is still cloaked, whatever the target says.
pub fn rearms(autohide: bool, want_shown: bool, show: bool, cloaked: bool) -> bool {
    (autohide && want_shown != show) || (show && cloaked)
}

/// The shell's start check: the bar is up once it is on screen, or once it drew while out of
/// sight. A visible but cloaked bar has not shown anything yet.
pub fn ready_at_start(visible: bool, cloaked: bool, painted: bool) -> bool {
    (visible && !cloaked) || painted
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
        assert!(clear(PARK, &[PRIMARY]));
        assert!(clear(PARK, &[PRIMARY, Rect::new(1280, 0, 3200, 1080)]));
        // A display stacked below: main's path, hidden, and the park stays main's spot.
        assert!(!clear(PARK, &[PRIMARY, LOWER]));
        assert!(!clear(PARK, &[PRIMARY, Rect::new(-640, 800, 640, 1520)]));
        assert_eq!(presence(true, false, 0.0, || clear(PARK, &[PRIMARY, LOWER])), HIDDEN);
    }

    /// Records the native calls, failing the ones asked.
    #[derive(Default)]
    struct Fake {
        calls: Vec<&'static str>,
        fail_cloak: bool,
        fail_uncloak: bool,
        fail_place: bool,
    }

    impl Native for Fake {
        fn cloak(&mut self, on: bool) -> bool {
            self.calls.push(if on { "cloak" } else { "uncloak" });
            !(if on { self.fail_cloak } else { self.fail_uncloak })
        }
        fn place(&mut self, show: bool) -> bool {
            self.calls.push(if show { "place shown" } else { "place hidden" });
            !self.fail_place
        }
        fn hide(&mut self) -> bool {
            self.calls.push("hide");
            true
        }
    }

    fn run(f: impl FnOnce(&mut Fake) -> Presence, fake: Fake) -> (Presence, Vec<&'static str>) {
        let mut fake = fake;
        let p = f(&mut fake);
        (p, fake.calls)
    }

    #[test]
    fn a_reveal_uncloaks_before_the_bar_moves_in() {
        // The reveal uncloaks the bar where it waits, its rect still clear, without moving it.
        assert_eq!(run(|n| reveal_first(CLOAKED, true, n), Fake::default()), (SHOWN, vec!["uncloak"]));
        assert_eq!(run(|n| step(SHOWN, SHOWN, n), Fake::default()), (SHOWN, vec!["place shown"]));
        // Hiding cloaks once the bar left the screen.
        assert_eq!(run(|n| step(SHOWN, CLOAKED, n), Fake::default()), (CLOAKED, vec!["place shown", "cloak"]));
        // At start the bar is still hidden: cloaked first, then shown out of sight.
        assert_eq!(run(|n| step(HIDDEN, CLOAKED, n), Fake::default()), (CLOAKED, vec!["cloak", "place shown"]));
        // Main's path: hidden out of sight, shown on the first slide step.
        assert_eq!(run(|n| step(SHOWN, HIDDEN, n), Fake::default()), (HIDDEN, vec!["place hidden"]));
        assert_eq!(run(|n| step(HIDDEN, SHOWN, n), Fake::default()), (SHOWN, vec!["place shown"]));
        // A display came over the cloaked park before a reflow: hidden there, uncloaked.
        assert_eq!(run(|n| step(CLOAKED, HIDDEN, n), Fake::default()), (HIDDEN, vec!["place hidden", "uncloak"]));
    }

    #[test]
    fn a_display_over_the_park_hides_the_bar_before_it_uncloaks() {
        // Cloaked at y=800, then a display came below and the move to the new spot failed: the
        // real rect is not clear, so the bar is hidden before the cloak comes off.
        let (now, calls) = run(|n| reveal_first(CLOAKED, false, n), Fake::default());
        assert_eq!((now, calls), (HIDDEN, vec!["hide", "uncloak"]));
        // The first slide step fails to move: the bar stays hidden, nothing shows on that display.
        let (now, calls) = run(|n| step(now, SHOWN, n), Fake { fail_place: true, ..Fake::default() });
        assert_eq!((now, calls), (HIDDEN, vec!["place shown"]));
        assert!(!settled(now, SHOWN, false));
        assert_eq!(run(|n| step(now, SHOWN, n), Fake::default()), (SHOWN, vec!["place shown"]));
    }

    #[test]
    fn only_the_native_calls_that_worked_change_the_state() {
        // A failed uncloak keeps the bar cloaked, and the next move tries it again.
        let (now, _) = run(|n| reveal_first(CLOAKED, true, n), Fake { fail_uncloak: true, ..Fake::default() });
        assert_eq!(now, CLOAKED);
        let (now, calls) = run(|n| step(now, SHOWN, n), Fake { fail_uncloak: true, ..Fake::default() });
        assert_eq!((now, calls), (CLOAKED, vec!["uncloak", "place shown"]));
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
    fn an_uncloak_that_keeps_failing_ends_in_a_hide_and_show() {
        assert!(keep_sliding(false, true, 0));
        assert!(!keep_sliding(true, true, 0));
        assert!(keep_sliding(true, false, RETRIES - 1));
        assert!(!keep_sliding(true, false, RETRIES));
        assert!(needs_recovery(CLOAKED, SHOWN));
        assert!(!needs_recovery(SHOWN, SHOWN));
        assert!(!needs_recovery(CLOAKED, CLOAKED));
        assert_eq!(run(|n| recover(CLOAKED, n), Fake::default()), (SHOWN, vec!["hide", "uncloak", "place shown"]));
        // Still stuck: a fresh reveal (edge, key, surface) starts the slide again, whatever the
        // target says, and the edge keeps being watched.
        assert!(rearms(true, true, true, true));
        assert!(rearms(false, true, true, true));
        assert!(!rearms(true, true, true, false));
        assert!(rearms(true, false, true, false));
        assert!(!rearms(false, false, true, false));
        assert!(reveal_due(true, true));
        assert!(reveal_due(false, false));
        assert!(!reveal_due(true, false));
    }

    #[test]
    fn a_cloaked_bar_is_ready_once_it_drew() {
        assert!(ready_at_start(true, false, false));
        assert!(!ready_at_start(true, true, false));
        assert!(ready_at_start(true, true, true));
        assert!(ready_at_start(false, false, true));
        assert!(!ready_at_start(false, false, false));
    }
}
