//! Where a new Files window opens: centered on the work area of its monitor, at the default
//! size, never larger than that work area.

/// A screen rectangle in physical pixels, right and bottom exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

/// The rectangle of a new window of `size` on the monitor whose work area is `work`.
pub fn centered(work: Rect, size: (i32, i32)) -> Rect {
    let width = size.0.clamp(1, work.width().max(1));
    let height = size.1.clamp(1, work.height().max(1));
    let left = work.left + (work.width() - width) / 2;
    let top = work.top + (work.height() - height) / 2;
    Rect { left, top, right: left + width, bottom: top + height }
}

/// How a Files window is placed when it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// A torn-off tab: created at the point it was dropped at, and kept there.
    At(i32, i32),
    /// A new window: centered on the work area of the monitor that was current when it was asked
    /// for (its handle, captured with the request before the folder resolves).
    Center(Option<isize>),
    /// A window the shell's restart reopens: the cascade of the restored set, so several restored
    /// windows never cover one another.
    Restored,
}

impl Placement {
    /// The point the hidden window is created at, `cascade` being the next cascade step.
    pub fn origin(self, cascade: (i32, i32)) -> (i32, i32) {
        match self {
            Self::At(x, y) => (x, y),
            _ => cascade,
        }
    }

    /// The launch monitor to center on when the window is shown, or None to keep its origin.
    pub fn center_on(self) -> Option<Option<isize>> {
        match self {
            Self::At(..) => None,
            Self::Center(monitor) => Some(monitor),
            Self::Restored => None,
        }
    }
}

/// The work area a new window centers on: its launch monitor's, read when the window is shown
/// (a taskbar may have moved meanwhile), while that monitor still exists; else the monitor
/// Windows would pick `now`.
pub fn launch_work_area<M>(launch: Option<M>, work_of: impl Fn(&M) -> Option<Rect>, now: impl FnOnce() -> M) -> Option<Rect> {
    launch.as_ref().and_then(&work_of).or_else(|| work_of(&now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1032 };

    #[test]
    fn new_window_is_centered_on_the_work_area() {
        let r = centered(PRIMARY, (1100, 680));
        assert_eq!(r, Rect { left: 410, top: 176, right: 1510, bottom: 856 });
    }

    #[test]
    fn new_window_is_centered_on_a_secondary_monitor_left_of_the_primary() {
        let work = Rect { left: -2560, top: -200, right: 0, bottom: 1192 };
        let r = centered(work, (1100, 680));
        assert_eq!(r, Rect { left: -1830, top: 156, right: -730, bottom: 836 });
    }

    #[test]
    fn a_work_area_smaller_than_the_default_size_clamps_the_window() {
        let work = Rect { left: 0, top: 48, right: 1024, bottom: 768 };
        let r = centered(work, (1100, 680));
        assert_eq!(r, Rect { left: 0, top: 68, right: 1024, bottom: 748 });
        let tiny = Rect { left: 100, top: 0, right: 900, bottom: 500 };
        assert_eq!(centered(tiny, (1100, 680)), tiny);
    }

    #[test]
    fn restored_windows_keep_their_cascade_and_never_stack() {
        let a = Placement::Restored.origin((60, 30));
        let b = Placement::Restored.origin((88, 58));
        assert_ne!(a, b);
        assert_eq!(Placement::Restored.center_on(), None, "a restored window was recentered over the others");
        assert_eq!(Placement::At(500, 400).origin((60, 30)), (500, 400));
        assert_eq!(Placement::At(500, 400).center_on(), None);
        assert_eq!(Placement::Center(Some(7)).center_on(), Some(Some(7)));
    }

    #[test]
    fn a_new_window_centers_on_the_monitor_it_was_asked_from() {
        let second = Rect { left: 1920, top: 0, right: 4480, bottom: 1392 };
        let work = |m: &u8| match m {
            1 => Some(PRIMARY),
            2 => Some(second),
            _ => None,
        };
        // Asked from the primary, focus moved to the second monitor while the folder resolved.
        assert_eq!(launch_work_area(Some(1u8), work, || 2), Some(PRIMARY), "the window followed the focus");
        // The launch monitor was unplugged meanwhile: Windows' pick now.
        assert_eq!(launch_work_area(Some(9u8), work, || 2), Some(second));
        assert_eq!(launch_work_area(None, work, || 1), Some(PRIMARY));
    }
}
