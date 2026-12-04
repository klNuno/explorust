//! How the auto-hidden bar keeps out of sight between reveals.
//!
//! Seen in g1 logs: the bar used to leave `WS_VISIBLE` while out of sight and turned visible on
//! the frame it came into view, while Windows' own auto-hidden taskbar never leaves
//! `WS_VISIBLE` (it keeps 2 px on screen, drawing nothing there). The likely cause of the one
//! frame without its material the owner sees on each reveal: DWM sets up the composition of a
//! window that shows again, its system backdrop or accent included, only once it shows.
//!
//! So this bar stays visible too, cloaked while out of sight, parked on a spot that touches no
//! monitor, and is uncloaked there a slide step before it comes into view. Expected, not proven
//! on a session that renders Mica or Acrylic: a cloaked window keeps its composition, so the
//! material is ready by the first frame the bar is on screen.

use crate::appbar::Rect;

/// The window state of the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presence {
    /// `WS_VISIBLE`.
    pub visible: bool,
    /// `DWMWA_CLOAK`.
    pub cloaked: bool,
}

/// The state the bar wants once the slide sits at `shown` (0 out of sight, 1 in place) on its
/// way to `want_shown`.
pub fn presence(autohide: bool, want_shown: bool, shown: f32) -> Presence {
    let out = autohide && !want_shown && shown <= 0.0;
    Presence { visible: true, cloaked: out }
}

/// Where the bar waits out of sight: `top`, and whether it slides from there into view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Park {
    pub top: i32,
    pub slides: bool,
}

/// `below` is the bar right under its monitor, where the slide starts. When that spot overlaps
/// another monitor (one stacked below), the bar would show there while it waits and while it
/// slides: it waits under the whole virtual screen instead and comes into place without a slide.
pub fn park(below: Rect, monitors: &[Rect]) -> Park {
    if !monitors.iter().any(|m| overlaps(below, *m)) {
        return Park { top: below.top, slides: true };
    }
    let bottom = monitors.iter().map(|m| m.bottom).max().unwrap_or(below.top);
    Park { top: bottom.max(below.top), slides: false }
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// The bar's top at eased slide position `k` (0 out of sight, 1 in place): parked at 0, else on
/// the slide (`sliding_top`), or in place (`shown_top`) when it does not slide from its park.
pub fn top(park: Park, shown_top: i32, sliding_top: i32, k: f32) -> i32 {
    if k <= 0.0 {
        park.top
    } else if park.slides {
        sliding_top
    } else {
        shown_top
    }
}

/// The native calls one move of the bar needs.
pub trait Native {
    /// Sets `DWMWA_CLOAK`; true when it took.
    fn cloak(&mut self, on: bool) -> bool;
    /// Moves the bar to its spot, showing it when `show`; true when it moved.
    fn place(&mut self, show: bool) -> bool;
    /// Hides the bar; true when it did.
    fn hide(&mut self) -> bool;
}

/// Moves the bar from `now` towards `next`. The cloak comes off ahead of a move into view and
/// goes on once the bar left the screen; a hidden bar is cloaked before it shows. Only the calls
/// that worked change the state returned: a failed uncloak is tried again on the next move, a bar
/// that cannot be cloaked out of sight is hidden instead (as before cloaking), and a failed move
/// leaves the cloak for the next one.
pub fn step(now: Presence, next: Presence, native: &mut impl Native) -> Presence {
    let mut state = now;
    let before = match (now.cloaked, next.cloaked) {
        (true, false) => Some(false),
        (false, true) if !now.visible => Some(true),
        _ => None,
    };
    if let Some(on) = before
        && native.cloak(on)
    {
        state.cloaked = on;
    }
    let show = next.visible && !(next.cloaked && !state.cloaked && !state.visible);
    if !native.place(show) {
        return state;
    }
    state.visible |= show;
    if next.cloaked && !state.cloaked && state.visible {
        if native.cloak(true) {
            state.cloaked = true;
        } else if native.hide() {
            state.visible = false;
        }
    }
    state
}

/// The bar is as the slide wants it; hidden counts as out of sight.
pub fn settled(now: Presence, want: Presence, moved: bool) -> bool {
    moved && (now == want || (want.cloaked && !now.visible))
}

/// Frames the slide timer keeps running at its target for a window not yet as wanted.
pub const RETRIES: u32 = 8;

/// Whether the slide timer runs on: before its target, or at it while the window is not settled
/// (a failed move or uncloak) for up to [`RETRIES`] frames, `retries` being those already spent.
pub fn keep_sliding(at_target: bool, settled: bool, retries: u32) -> bool {
    !at_target || (!settled && retries < RETRIES)
}

/// The shell's start check: the bar is up once it is on screen, or once it drew while out of
/// sight. A visible but cloaked bar has not shown anything yet.
pub fn ready_at_start(visible: bool, cloaked: bool, painted: bool) -> bool {
    (visible && !cloaked) || painted
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOWN: Presence = Presence { visible: true, cloaked: false };
    const OUT: Presence = Presence { visible: true, cloaked: true };
    const HIDDEN: Presence = Presence { visible: false, cloaked: false };

    #[test]
    fn the_hidden_bar_stays_a_visible_window_cloaked() {
        // In g1 the old bar left WS_VISIBLE while out of sight; Windows' own bar never does.
        assert_eq!(presence(true, false, 0.0), OUT);
        for (want, shown) in [(true, 0.0), (true, 0.5), (true, 1.0), (false, 0.5), (false, 1.0)] {
            assert_eq!(presence(true, want, shown), SHOWN, "want {want} at {shown}");
        }
        assert_eq!(presence(false, true, 1.0), SHOWN);
        // Auto-hide just turned off while the bar was out of sight: it slides back in, uncloaked.
        assert_eq!(presence(false, true, 0.0), SHOWN);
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

    #[test]
    fn a_reveal_uncloaks_before_the_bar_moves_in() {
        let mut n = Fake::default();
        assert_eq!(step(OUT, presence(true, true, 0.0), &mut n), SHOWN);
        assert_eq!(n.calls, ["uncloak", "place shown"]);
        // Hiding cloaks once the bar left the screen, never while it is still in view.
        let mut n = Fake::default();
        assert_eq!(step(SHOWN, presence(true, false, 0.2), &mut n), SHOWN);
        assert_eq!(n.calls, ["place shown"]);
        let mut n = Fake::default();
        assert_eq!(step(SHOWN, presence(true, false, 0.0), &mut n), OUT);
        assert_eq!(n.calls, ["place shown", "cloak"]);
        // At start the bar is still hidden: cloaked first, then shown out of sight.
        let mut n = Fake::default();
        assert_eq!(step(HIDDEN, presence(true, false, 0.0), &mut n), OUT);
        assert_eq!(n.calls, ["cloak", "place shown"]);
    }

    #[test]
    fn only_the_native_calls_that_worked_change_the_state() {
        // A failed uncloak keeps the bar cloaked, so the next move tries it again.
        let mut n = Fake { fail_uncloak: true, ..Fake::default() };
        let now = step(OUT, presence(true, true, 0.0), &mut n);
        assert_eq!(now, OUT);
        assert!(!settled(now, SHOWN, true));
        n.fail_uncloak = false;
        n.calls.clear();
        assert_eq!(step(now, presence(true, true, 0.3), &mut n), SHOWN);
        assert_eq!(n.calls, ["uncloak", "place shown"]);
        // A bar that cannot be cloaked out of sight is hidden instead, which counts as out of sight.
        let mut n = Fake { fail_cloak: true, ..Fake::default() };
        let now = step(SHOWN, OUT, &mut n);
        assert_eq!(now, HIDDEN);
        assert_eq!(n.calls, ["place shown", "cloak", "hide"]);
        assert!(settled(now, OUT, true));
        // At start, a bar that cannot be cloaked stays hidden.
        let mut n = Fake { fail_cloak: true, ..Fake::default() };
        assert_eq!(step(HIDDEN, OUT, &mut n), HIDDEN);
        assert_eq!(n.calls, ["cloak", "place hidden"]);
        // A failed move does not cloak the bar where it still is.
        let mut n = Fake { fail_place: true, ..Fake::default() };
        let now = step(SHOWN, OUT, &mut n);
        assert_eq!(now, SHOWN);
        assert_eq!(n.calls, ["place shown"]);
        assert!(!settled(now, OUT, false));
    }

    #[test]
    fn the_slide_retries_an_unsettled_window_for_a_few_frames() {
        assert!(keep_sliding(false, true, 0));
        assert!(!keep_sliding(true, true, 0));
        assert!(keep_sliding(true, false, 0));
        assert!(keep_sliding(true, false, RETRIES - 1));
        assert!(!keep_sliding(true, false, RETRIES));
    }

    #[test]
    fn the_park_touches_no_monitor() {
        let primary = Rect::new(0, 0, 1280, 800);
        let below = Rect::new(0, 800, 1280, 848);
        // Alone, or a neighbour to the right: right under the monitor, sliding in from there.
        assert_eq!(park(below, &[primary]), Park { top: 800, slides: true });
        assert_eq!(park(below, &[primary, Rect::new(1280, 0, 3200, 1080)]), Park { top: 800, slides: true });
        // A display stacked below: the bar waits under the whole virtual screen and does not
        // slide across the lower display.
        let lower = Rect::new(0, 800, 1280, 1600);
        assert_eq!(park(below, &[primary, lower]), Park { top: 1600, slides: false });
        // Partly below, offset.
        let offset = Rect::new(-640, 800, 640, 1520);
        assert_eq!(park(below, &[primary, offset, Rect::new(1280, -200, 2560, 600)]), Park { top: 1520, slides: false });
    }

    #[test]
    fn the_bar_moves_from_its_park() {
        let slides = Park { top: 800, slides: true };
        assert_eq!(top(slides, 752, 800, 0.0), 800);
        assert_eq!(top(slides, 752, 776, 0.5), 776);
        // Not sliding: parked out of sight, then straight in place.
        let jumps = Park { top: 1600, slides: false };
        assert_eq!(top(jumps, 752, 800, 0.0), 1600);
        assert_eq!(top(jumps, 752, 776, 0.5), 752);
        assert_eq!(top(jumps, 752, 752, 1.0), 752);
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
