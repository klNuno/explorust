//! Which monitors get a bar of their own (`MMTaskbarEnabled`), which bar takes which monitor after
//! a display change, and which windows each bar shows (`MMTaskbarMode`). Pure logic.

use crate::appbar::Rect;
use crate::settings::MultiMode;

/// The width of the notification center at 100 %.
const CENTER_WIDTH: i32 = 360;

/// A monitor: its handle and its bounds in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Display {
    pub id: isize,
    pub bounds: Rect,
}

/// The monitors besides `primary` that get a bar, left to right then top to bottom.
pub fn secondary(primary: Rect, all: &[Display], enabled: bool) -> Vec<Display> {
    let mut out: Vec<Display> = Vec::new();
    for d in all.iter().filter(|d| enabled && d.bounds != primary) {
        // A duplicated monitor shows the same pixels: one bar for both.
        if !out.iter().any(|o| o.bounds == d.bounds) {
            out.push(*d);
        }
    }
    out.sort_by_key(|d| (d.bounds.left, d.bounds.top));
    out
}

/// For each wanted monitor, the index of the open bar that takes it: the one already there (same
/// handle, else same bounds), else one whose monitor is gone. None: open a bar. A bar no monitor
/// takes closes.
pub fn assign(bars: &[Display], wanted: &[Display]) -> Vec<Option<usize>> {
    let mut taken = vec![false; bars.len()];
    let mut out = vec![None; wanted.len()];
    let same: [fn(&Display, &Display) -> bool; 3] = [|a, b| a.id == b.id, |a, b| a.bounds == b.bounds, |_, _| true];
    for same in same {
        for (w, slot) in wanted.iter().zip(&mut out).filter(|(_, slot)| slot.is_none()) {
            *slot = (0..bars.len()).find(|&i| !taken[i] && same(&bars[i], w));
            if let Some(i) = *slot {
                taken[i] = true;
            }
        }
    }
    out
}

/// What a secondary bar leaves of its monitor: everything above the strip it reserves. AppBars of
/// other programs dock on the primary monitor only.
pub fn work_area(monitor: Rect, strip: Rect) -> Rect {
    Rect { bottom: monitor.bottom.min(strip.top), ..monitor }
}

/// Where Windows puts the notification center on a monitor: a column on its right side, down to the
/// bar. `safe` is the height above the bar.
pub fn center(monitor: Rect, safe: i32, scale: f64) -> Rect {
    let width = (f64::from(CENTER_WIDTH) * scale).round() as i32;
    Rect { left: monitor.right - width, bottom: monitor.top + safe, ..monitor }
}

/// Where the notification center must be put to be on `monitor`. Windows only moves it when the
/// place it asks for changes, and sends it to the primary one after a display change: a panel
/// already on `monitor` stays, any other goes to `place`.
pub fn put_back(now: Rect, monitor: Rect, place: Rect) -> Option<Rect> {
    let on = now.left < monitor.right && now.right > monitor.left && now.top < monitor.bottom && now.bottom > monitor.top;
    (!on).then_some(place)
}

/// The fullscreen window of each monitor once `front` came forward, from those known `before`. Like
/// Windows, an app keeps its monitor while the user works on another one, and loses it to a window
/// that comes forward there. `over`: the monitors `front` covers. `on`: the one it is on, None for
/// the desktop or nothing. `still`: whether the window still covers the monitor. `top`: the
/// monitors whose top window covers them, for an app that came back without coming forward or that
/// nothing hides any more.
pub fn covers<M: Copy + PartialEq, W: Copy + PartialEq>(before: &[(M, W)], front: W, over: &[M], on: Option<M>, still: impl Fn(M, W) -> bool, top: &[(M, W)]) -> Vec<(M, W)> {
    let mut out: Vec<_> = over.iter().map(|&m| (m, front)).collect();
    for &(m, w) in before.iter().filter(|&&(m, w)| still(m, w)).chain(top) {
        if w != front && Some(m) != on && !out.iter().any(|&(taken, _)| taken == m) {
            out.push((m, w));
        }
    }
    out
}

/// Whether a bar on monitor `bar` shows the button of a window on monitor `window`.
pub fn shows(mode: MultiMode, primary_bar: bool, bar: isize, window: isize) -> bool {
    match mode {
        MultiMode::All => true,
        MultiMode::MainAndWhereOpen => primary_bar || bar == window,
        MultiMode::WhereOpen => bar == window,
    }
}

/// Whether a bar shows the pins that have no window on it: like Windows, another display's bar only
/// does when every bar shows everything.
pub fn shows_idle_pins(mode: MultiMode, primary_bar: bool) -> bool {
    primary_bar || mode == MultiMode::All
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{geom, presence, settings};

    const PRIMARY: Rect = Rect { left: 0, top: 0, right: 3840, bottom: 2160 };
    /// Portrait, on the left, its rows run past the primary bar's.
    const PORTRAIT: Rect = Rect { left: -1440, top: -200, right: 0, bottom: 2360 };
    /// On the right and lower than the primary.
    const LOWER: Rect = Rect { left: 3840, top: 1000, right: 6400, bottom: 2440 };
    const BELOW: Rect = Rect { left: 960, top: 2160, right: 2880, bottom: 3240 };

    fn d(id: isize, bounds: Rect) -> Display {
        Display { id, bounds }
    }

    /// A bar's window rect on `monitor` at `dpi`, shown.
    fn bar(monitor: Rect, dpi: u32, all: &[Rect]) -> Rect {
        let top = monitor.bottom - geom::bar_height_px(dpi);
        let (left, right) = geom::bar_span(monitor, top, all);
        Rect::new(left, top, right, monitor.bottom)
    }

    #[test]
    fn a_fullscreen_app_keeps_its_monitor_while_the_user_works_on_another() {
        let (video, editor, desktop) = (10, 20, 30);
        let still = |_, _| true;
        let playing = covers(&[], video, &[2], Some(2), still, &[]);
        assert_eq!(playing, [(2, video)]);
        assert_eq!(covers(&playing, editor, &[], Some(1), still, &[]), playing, "a click on monitor 1 uncovered monitor 2");
        assert_eq!(covers(&playing, desktop, &[], None, still, &[]), playing, "the desktop spans every monitor");
        assert_eq!(covers(&playing, editor, &[1], Some(1), still, &[]), [(1, editor), (2, video)], "one app on each");
        assert_eq!(covers(&playing, editor, &[], Some(2), still, &[]), [], "a window over the video");
        assert_eq!(covers(&playing, video, &[], Some(2), still, &[]), [], "the video left fullscreen");
        assert_eq!(covers(&playing, editor, &[], Some(1), |_, _| false, &[]), [], "minimized or closed");
        assert_eq!(covers(&playing, editor, &[2], Some(2), still, &[]), [(2, editor)], "another app took it");
    }

    #[test]
    fn a_fullscreen_app_gets_its_monitor_back_without_coming_forward() {
        let (video, editor, popup) = (10, 20, 30);
        let top = [(2, video)];
        let covers = |before: &[(i32, i32)], front, on| covers(before, front, &[], on, |_, _| true, &top);
        assert_eq!(covers(&[], editor, Some(1)), top, "restored by a second Win+D, or the window over it closed");
        assert_eq!(covers(&[], popup, Some(2)), [], "a window in front there");
        assert_eq!(covers(&[(2, popup)], editor, Some(1)), [(2, popup)], "one app per monitor");
        assert_eq!(covers(&top, editor, Some(1)), top, "once");
    }

    #[test]
    fn each_other_monitor_gets_one_bar_when_enabled() {
        let all = [d(1, PRIMARY), d(2, LOWER), d(3, PORTRAIT), d(4, BELOW), d(5, LOWER)];
        let ids = |v: Vec<Display>| v.iter().map(|d| d.id).collect::<Vec<_>>();
        assert_eq!(ids(secondary(PRIMARY, &all, true)), [3, 4, 2], "left to right, the duplicate once");
        assert!(secondary(PRIMARY, &all, false).is_empty());
        assert!(secondary(PRIMARY, &all[..1], true).is_empty(), "one monitor only");
    }

    #[test]
    fn bars_stay_inside_their_monitor_in_mixed_dpi_layouts() {
        let all = [PRIMARY, PORTRAIT, LOWER, BELOW];
        // 200 % primary, 100 % portrait, 150 % right, 125 % below.
        assert_eq!(bar(PRIMARY, 192, &all), Rect::new(1, 2064, 3839, 2160), "both neighbours share its rows");
        assert_eq!(bar(PORTRAIT, 96, &all), Rect::new(-1440, 2312, 0, 2360), "the primary ends above its rows");
        assert_eq!(bar(LOWER, 144, &all), Rect::new(3840, 2368, 6400, 2440));
        assert_eq!(bar(BELOW, 120, &all), Rect::new(960, 3180, 2880, 3240));
        assert_eq!(bar(PRIMARY, 96, &[PRIMARY]), Rect::new(0, 2112, 3840, 2160));
        let level = Rect::new(-1440, -400, 0, 2160);
        assert_eq!(bar(level, 96, &[PRIMARY, level]), Rect::new(-1440, 2112, -1, 2160), "its right edge is shared");
    }

    #[test]
    fn a_secondary_bar_leaves_the_rest_of_its_monitor() {
        let strip = |m: Rect, height| Rect { top: m.bottom - height, ..m };
        for m in [PORTRAIT, LOWER, BELOW] {
            assert_eq!(work_area(m, strip(m, 48)), Rect { bottom: m.bottom - 48, ..m });
            assert_eq!(work_area(m, strip(m, 0)), m, "auto-hide reserves nothing");
        }
    }

    #[test]
    fn a_hidden_bar_waits_out_of_sight_of_every_monitor() {
        let all = [PRIMARY, PORTRAIT, LOWER, BELOW];
        let clear = |m: Rect| presence::clear(Rect::new(m.left, m.bottom, m.right, m.bottom + 48), Some(&all));
        assert!(!clear(PRIMARY), "the stacked monitor starts right there");
        assert!(clear(PORTRAIT) && clear(LOWER) && clear(BELOW));
    }

    #[test]
    fn only_the_edge_under_the_pointer_reveals_its_bar() {
        let all = [PRIMARY, PORTRAIT, LOWER, BELOW];
        let revealed = |x, y| all.iter().filter(|m| settings::at_reveal_edge(**m, x, y)).copied().collect::<Vec<_>>();
        assert_eq!(revealed(-700, 2359), [PORTRAIT]);
        assert_eq!(revealed(1500, 2159), [PRIMARY]);
        assert_eq!(revealed(1500, 3239), [BELOW]);
        assert_eq!(revealed(5000, 2439), [LOWER]);
        assert_eq!(revealed(5000, 2159), []);
    }

    #[test]
    fn a_display_change_keeps_moves_opens_and_closes_bars() {
        let bars = [d(2, PORTRAIT), d(3, LOWER)];
        assert_eq!(assign(&bars, &bars), [Some(0), Some(1)]);
        let rotated = d(2, Rect::new(-2560, 0, 0, 1440));
        assert_eq!(assign(&bars, &[d(3, LOWER), rotated]), [Some(1), Some(0)], "rotated or moved: same bar");
        assert_eq!(assign(&bars, &[d(9, LOWER)]), [Some(1)], "a new handle for the same place");
        assert_eq!(assign(&bars, &[d(9, BELOW), d(3, LOWER)]), [Some(0), Some(1)], "a bar left over moves");
        assert_eq!(assign(&bars[..1], &[d(3, LOWER), d(2, PORTRAIT)]), [None, Some(0)], "one opens");
        assert_eq!(assign(&bars, &[]), [], "all close");
    }

    #[test]
    fn a_center_left_elsewhere_goes_back_to_the_clicked_display() {
        let at = center(PORTRAIT, 2500, 1.25);
        assert_eq!(at, Rect::new(-450, -200, 0, 2300), "against the right side, down to the bar");
        assert_eq!(put_back(at, PORTRAIT, at), None, "already there");
        assert_eq!(put_back(at, PRIMARY, center(PRIMARY, 2112, 1.0)), Some(Rect::new(3480, 0, 3840, 2112)), "on another one");
        let gone = Rect::new(9000, 0, 9360, 1392);
        assert_eq!(put_back(gone, PORTRAIT, at), Some(at), "outside every display");
    }

    #[test]
    fn the_mode_picks_the_windows_of_each_bar() {
        use MultiMode::*;
        let on = |mode| [shows(mode, true, 1, 1), shows(mode, true, 1, 2), shows(mode, false, 2, 1), shows(mode, false, 2, 2)];
        assert_eq!(on(All), [true, true, true, true]);
        assert_eq!(on(MainAndWhereOpen), [true, true, false, true]);
        assert_eq!(on(WhereOpen), [true, false, false, true]);
        let pins = |mode| [shows_idle_pins(mode, true), shows_idle_pins(mode, false)];
        assert_eq!([pins(All), pins(MainAndWhereOpen), pins(WhereOpen)], [[true, true], [true, false], [true, false]]);
    }
}
