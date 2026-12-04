//! Bar geometry in DIPs (96 DPI units), measured on Windows 11's bar at 100%, and its scale.

pub const BAR_H: f32 = 48.0;
pub const SLOT: f32 = 44.0;
pub const ICON: f32 = 24.0;
pub const ICON_TOP: f32 = 12.0;
/// Button background: x offset from the slot center, top, width, height.
pub const BUTTON_BG: (f32, f32, f32, f32) = (-20.0, 4.0, 40.0, 40.0);
pub const BUTTON_RADIUS: f32 = 4.0;
pub const INDICATOR_Y: f32 = 40.0;
pub const INDICATOR_H: f32 = 3.0;
pub const RUNNING_W: f32 = 6.0;
pub const ACTIVE_W: f32 = 16.0;
/// Indicator of a button in the attention state (measured on the owner's bar).
pub const ATTENTION_W: f32 = 20.0;
/// Taskbar progress bar width (ITaskbarList3), drawn where the indicator is; not measured.
pub const PROGRESS_W: f32 = 28.0;
/// How far an overlay badge sticks out past the icon's bottom-right corner; not measured.
pub const OVERLAY_OUT: f32 = 4.0;
/// Start logo: four squares and a 1 px gap.
pub const START_SQ: f32 = 11.0;
pub const START_TOP: f32 = 13.0;
/// Clock: right edge of the text from the bar's right end, baselines from the top.
pub const CLOCK_RIGHT: f32 = 19.0;
pub const LINE1_BASELINE: f32 = 20.0;
pub const LINE2_BASELINE: f32 = 36.0;
pub const TEXT_PX: f32 = 12.0;
/// Width of the clock's click area from the bar's right end.
pub const CLOCK_HIT_W: f32 = 100.0;
/// Quick settings glyphs (16 px Segoe Fluent Icons) and the chevron: their baselines.
pub const GLYPH_BASELINE: f32 = 32.0;
pub const CHEVRON_PX: f32 = 12.0;
pub const CHEVRON_BASELINE: f32 = 30.0;
/// Pointer-over fade, XAML ControlFasterAnimationDuration (83 ms) in, 167 ms out.
pub const HOVER_IN_MS: f32 = 83.0;
pub const HOVER_OUT_MS: f32 = 167.0;
/// Pressed icon scale.
pub const PRESS_SCALE: f32 = 0.86;

/// The bar's left and right screen x on `monitor`: the monitor's width, less 1 px at each edge
/// another monitor of `all` shares within the bar's rows (`top` down to the monitor's bottom).
///
/// Measured on a three-monitor desktop: a window with a system acrylic backdrop flush against an
/// edge a neighbour shares shows DWM's flat grey fill instead of its backdrop for a frame each
/// time a window shows or hides on that neighbour (55 grey frames in 3 s), and none 1 px off it.
/// Its other edges stay flush, like Windows' bar.
pub fn bar_span(monitor: crate::appbar::Rect, top: i32, all: &[crate::appbar::Rect]) -> (i32, i32) {
    let rows = |o: &&crate::appbar::Rect| **o != monitor && o.top < monitor.bottom && o.bottom > top;
    let left = monitor.left + all.iter().filter(rows).any(|o| o.right == monitor.left) as i32;
    let right = monitor.right - all.iter().filter(rows).any(|o| o.left == monitor.right) as i32;
    (left, right)
}

/// Bar height in physical pixels at `dpi`.
pub fn bar_height_px(dpi: u32) -> i32 {
    ((BAR_H * dpi as f32) / 96.0).round() as i32
}

/// TrayNotifyWnd's bounds relative to the taskbar client area, in physical pixels.
pub(crate) fn tray_bounds(left: f32, scale: f32, width: i32, height: i32) -> crate::appbar::Rect {
    crate::appbar::Rect {
        left: ((left * scale).round() as i32).clamp(0, width),
        top: 0,
        right: width,
        bottom: height,
    }
}

/// The first occupied position to the right of the buttons, expressed in DIPs.
pub(crate) fn task_limit(tray_left: f32, child_left_px: Option<i32>, scale: f32) -> f32 {
    child_left_px.map_or(tray_left, |left| tray_left.min(left as f32 / scale)).max(0.0)
}

/// A child takes space from the buttons only while some of it is inside the
/// bar's client area; one parked off the bar keeps its spot but takes none.
pub(crate) fn overlaps(child: crate::appbar::Rect, client: crate::appbar::Rect) -> bool {
    child.left < child.right
        && child.top < child.bottom
        && child.left < client.right
        && child.right > client.left
        && child.top < client.bottom
        && child.bottom > client.top
}

/// The slot keyboard focus lands on once only `buttons` slots show: a slot an
/// embedded window now hides falls back to the last one still shown.
pub(crate) fn shown_focus(slot: usize, buttons: usize) -> Option<usize> {
    buttons.checked_sub(1).map(|last| slot.min(last))
}

/// The visible button slots (Start is slot 0).
#[derive(Clone, Copy, Debug)]
pub struct Row {
    width: f32,
    pub buttons: usize,
    x0: f32,
}

/// Left of the first slot when the buttons are left-aligned (not measured on a real bar).
pub const LEFT_MARGIN: f32 = 2.0;

impl Row {
    pub fn new(width: f32, buttons: usize, left: bool, limit: f32) -> Self {
        let limit = limit.clamp(0.0, width);
        let margin = if left { LEFT_MARGIN } else { 0.0 };
        let buttons = buttons.min(((limit - margin) / SLOT) as usize);
        let span = buttons as f32 * SLOT;
        let x0 = if left { margin } else { ((width - span) / 2.0).round().min(limit - span) };
        Self { width, buttons, x0 }
    }

    pub fn x0(&self) -> f32 {
        self.x0
    }

    pub fn cx(&self, i: usize) -> f32 {
        self.x0() + SLOT / 2.0 + SLOT * i as f32
    }

    /// The slot under `x`, None outside the row.
    pub fn at(&self, x: f32) -> Option<usize> {
        let rel = x - self.x0();
        (rel >= 0.0 && rel < self.buttons as f32 * SLOT).then(|| (rel / SLOT) as usize)
    }

    /// The slot's rect (left, top, right, bottom), the area Windows animates minimized windows to.
    pub fn slot_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let l = self.x0() + SLOT * i as f32;
        (l, 0.0, l + SLOT, BAR_H)
    }

    pub fn in_clock(&self, x: f32) -> bool {
        x >= self.width - CLOCK_HIT_W && x < self.width
    }
}

/// Hover or press fade: moves `v` toward `target` for `dt_ms`; true while still moving.
pub fn fade(v: &mut f32, target: f32, dt_ms: f32) -> bool {
    let dur = if target > *v { HOVER_IN_MS } else { HOVER_OUT_MS };
    let step = dt_ms / dur;
    if target > *v {
        *v = (*v + step).min(target)
    } else {
        *v = (*v - step).max(target)
    }
    (*v - target).abs() > f32::EPSILON
}

/// Give even a click shorter than one frame a visible release animation.
#[cfg(any(windows, test))]
pub(crate) fn acknowledge_launch(press: &mut f32) {
    *press = press.max(0.5);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_keeps_off_an_edge_a_neighbour_shares_within_its_rows() {
        use crate::appbar::Rect;
        let primary = Rect::new(0, 0, 3840, 2160);
        let left = Rect::new(-1440, -263, 0, 2297);
        let right_high = Rect::new(3840, 481, 6400, 1921);
        let top = 2160 - 48;
        assert_eq!(bar_span(primary, top, &[primary]), (0, 3840), "alone: flush");
        assert_eq!(bar_span(primary, top, &[left, primary, right_high]), (1, 3840), "the right one ends above the bar");
        let right_low = Rect::new(3840, 1000, 6400, 2440);
        assert_eq!(bar_span(primary, top, &[primary, right_low]), (0, 3839));
        assert_eq!(bar_span(primary, top, &[Rect::new(-1920, 0, 0, 1080)]), (0, 3840), "the left one ends above the bar");
        assert_eq!(bar_span(primary, top, &[Rect::new(-1920, 0, 0, top)]), (0, 3840), "it ends at the bar's top row");
        assert_eq!(bar_span(primary, top, &[Rect::new(-1920, 2160, 0, 3240)]), (0, 3840), "below, corner to corner");
    }

    #[test]
    fn tray_bounds_use_physical_client_pixels() {
        let r = tray_bounds(810.0, 1.25, 1280, 60);
        assert_eq!((r.left, r.top, r.right, r.bottom), (1013, 0, 1280, 60));
        assert_eq!(tray_bounds(-4.0, 1.5, 1280, 72).left, 0);
        assert_eq!(tray_bounds(900.0, 1.5, 1280, 72).left, 1280);
    }

    #[test]
    fn only_children_inside_the_bar_take_space() {
        use crate::appbar::Rect;
        let bar = Rect { left: 0, top: 0, right: 1280, bottom: 48 };
        let r = |left, top, right, bottom| Rect { left, top, right, bottom };
        assert!(overlaps(r(925, 0, 1066, 48), bar));
        assert!(overlaps(r(-20, 0, 10, 48), bar));
        assert!(!overlaps(r(925, 48, 1066, 96), bar), "below the bar");
        assert!(!overlaps(r(-200, 0, 0, 48), bar), "left of the bar");
        assert!(!overlaps(r(1280, 0, 1400, 48), bar), "right of the bar");
        assert!(!overlaps(r(925, 0, 925, 48), bar), "empty");
    }

    #[test]
    fn hidden_focus_falls_back_to_the_last_shown_slot() {
        assert_eq!(shown_focus(22, 21), Some(20));
        assert_eq!(shown_focus(3, 21), Some(3));
        assert_eq!(shown_focus(0, 1), Some(0));
        assert_eq!(shown_focus(5, 0), None);
    }

    #[test]
    fn task_limit_uses_the_earlier_edge_in_dips() {
        assert_eq!(task_limit(850.0, None, 1.25), 850.0);
        assert_eq!(task_limit(850.0, Some(1100), 1.25), 850.0);
        assert_eq!(task_limit(850.0, Some(901), 1.25), 720.8);
        assert_eq!(task_limit(850.0, Some(-10), 1.25), 0.0);
    }

    #[test]
    fn row_moves_left_and_keeps_only_whole_slots_before_the_limit() {
        let r = Row::new(1280.0, 4, false, 650.0);
        assert_eq!(r.x0(), 474.0);
        assert_eq!(r.at(649.0), Some(3));
        assert_eq!(r.at(650.0), None);
        let r = Row::new(1280.0, 4, true, 134.0);
        assert_eq!(r.buttons, 3);
        assert_eq!(r.slot_rect(2).2, 134.0);
        assert_eq!(Row::new(1280.0, 4, false, 40.0).buttons, 0);
    }

    #[test]
    fn row_is_centered_and_hit_tested() {
        let r = Row::new(1280.0, 4, false, 1280.0);
        assert_eq!(r.x0(), 552.0);
        assert_eq!(r.cx(0), 574.0);
        assert_eq!(r.at(551.0), None);
        assert_eq!(r.at(552.0), Some(0));
        assert_eq!(r.at(552.0 + 44.0 * 3.5), Some(3));
        assert_eq!(r.at(552.0 + 44.0 * 4.0), None);
        assert_eq!(r.slot_rect(1), (596.0, 0.0, 640.0, 48.0));
        assert!(r.in_clock(1279.0) && !r.in_clock(1100.0));
    }

    #[test]
    fn row_left_aligned() {
        let r = Row::new(1280.0, 4, true, 1280.0);
        assert_eq!(r.x0(), LEFT_MARGIN);
        assert_eq!(r.at(LEFT_MARGIN + 1.0), Some(0));
    }

    #[test]
    fn height_scales_with_dpi() {
        assert_eq!(bar_height_px(96), 48);
        assert_eq!(bar_height_px(120), 60);
        assert_eq!(bar_height_px(144), 72);
    }

    #[test]
    fn fade_reaches_target() {
        let mut v = 0.0;
        assert!(fade(&mut v, 1.0, 40.0));
        assert!(!fade(&mut v, 1.0, 100.0));
        assert_eq!(v, 1.0);
        assert!(!fade(&mut v, 0.0, 200.0));
        assert_eq!(v, 0.0);
    }

    #[test]
    fn a_launch_between_frames_still_shows_the_button_press() {
        let mut press = 0.0;
        acknowledge_launch(&mut press);
        assert!(fade(&mut press, 0.0, 16.0));
        assert!(press > 0.0);
        assert!(!fade(&mut press, 0.0, HOVER_OUT_MS));
    }

    #[test]
    fn launch_keeps_an_already_visible_press() {
        let mut press = 0.8;
        acknowledge_launch(&mut press);
        assert_eq!(press, 0.8);
    }
}
