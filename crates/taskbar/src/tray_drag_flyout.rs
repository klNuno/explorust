//! The overflow flyout during a notification icon drag, like Windows: a flyout open before the
//! drag stays open while the pointer is elsewhere; a bar icon entering its destination (the
//! chevron, the strip just above the notification area or the flyout itself) gets the flyout
//! open with an empty cell for it; a cancelled drag puts the flyout back as it was. Pure logic,
//! tested on any OS.

/// The flyout's state: closed, or open with or without an empty cell for an icon from the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flyout {
    Closed,
    Open { room: bool },
}

/// What to do with the flyout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Keep,
    /// Close it if open, then open it with `room` empty cells.
    Open { room: usize },
    Close,
}

/// During the drag: `from_bar` when the dragged icon is promoted, `entering` when the pointer is
/// over its destination.
pub fn during(from_bar: bool, now: Flyout, entering: bool) -> Step {
    match (from_bar && entering, now) {
        (true, Flyout::Closed | Flyout::Open { room: false }) => Step::Open { room: 1 },
        _ => Step::Keep,
    }
}

/// After a cancelled drag (Escape, or released with no target): the flyout as it was at the
/// drag's start (`before`).
pub fn cancelled(before: Flyout, now: Flyout) -> Step {
    match (before, now) {
        _ if before == now => Step::Keep,
        (Flyout::Closed, _) => Step::Close,
        (Flyout::Open { room }, _) => Step::Open { room: usize::from(room) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: Flyout = Flyout::Open { room: false };
    const ROOM: Flyout = Flyout::Open { room: true };

    #[test]
    fn a_bar_icon_dragged_along_the_bar_keeps_the_open_flyout_until_it_enters_it() {
        // Past the threshold, still on the bar, away from the chevron: the open flyout stays.
        assert_eq!(during(true, OPEN, false), Step::Keep);
        // Over the chevron, the strip above or the flyout: it opens a cell for the icon.
        assert_eq!(during(true, OPEN, true), Step::Open { room: 1 });
        assert_eq!(during(true, Flyout::Closed, true), Step::Open { room: 1 });
        assert_eq!(during(true, ROOM, true), Step::Keep);
        assert_eq!(during(true, Flyout::Closed, false), Step::Keep);
        // A flyout icon needs no extra cell.
        assert_eq!(during(false, OPEN, true), Step::Keep);
    }

    #[test]
    fn a_cancelled_drag_puts_the_flyout_back() {
        assert_eq!(cancelled(OPEN, OPEN), Step::Keep);
        assert_eq!(cancelled(OPEN, ROOM), Step::Open { room: 0 });
        assert_eq!(cancelled(OPEN, Flyout::Closed), Step::Open { room: 0 });
        assert_eq!(cancelled(Flyout::Closed, ROOM), Step::Close);
        assert_eq!(cancelled(Flyout::Closed, Flyout::Closed), Step::Keep);
    }
}
