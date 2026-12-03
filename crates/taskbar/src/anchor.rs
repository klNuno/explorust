//! Where popups of the bar anchor. Under auto-hide the bar slides in from the monitor's bottom
//! edge, so its window rect moves for about 200 ms after the reveal starts. Flyouts, jump lists,
//! menus and tooltips sit above the bar's shown rect, never above the moving window.

/// The top edge of the bar once shown: the bar is `window_bottom - window_top` tall and ends on
/// `monitor_bottom` when shown, whatever the slide's progress.
pub fn shown_top(monitor_bottom: i32, window_top: i32, window_bottom: i32) -> i32 {
    monitor_bottom - (window_bottom - window_top)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// His log: the shown bar's top is 1392 on a 1440 px monitor with a 48 px bar; a flyout opened
    /// 38 ms into the reveal sat at y 1257 instead of 1219, under the topmost bar.
    #[test]
    fn popups_anchor_on_the_shown_bar_during_the_slide() {
        for window_top in [1440, 1430, 1405, 1392] {
            assert_eq!(shown_top(1440, window_top, window_top + 48), 1392, "window top {window_top}");
        }
    }

    #[test]
    fn a_shown_bar_anchors_on_itself() {
        assert_eq!(shown_top(1080, 1032, 1080), 1032);
    }
}
