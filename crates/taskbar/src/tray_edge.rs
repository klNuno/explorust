//! Where the task row must stop: the left edge of the notification area as drawn. During a drag
//! onto the bar the area is drawn as the drop would leave it (`tray_drop::bar_preview`), one slot
//! wider when an icon comes from the flyout, and the task buttons move out of its way, like
//! Windows. Pure logic, tested on any OS.

use crate::right::Layout;

/// The tray's left edge for the task row and the embedded tray window: the current layout's, or
/// the preview's when a drag shows one, whichever is further left.
pub fn reserved_left(now: &Layout, preview: Option<&Layout>) -> f32 {
    preview.map_or(now.left(), |p| p.left().min(now.left()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{CLOCK_RIGHT, Row, SLOT, task_limit};

    #[test]
    fn the_task_row_moves_aside_for_the_slot_a_drag_opens_on_the_bar() {
        // A 1280-DIP centered bar, 20 task buttons, two promoted icons and the chevron; an icon
        // dragged from the flyout (which keeps others) previews three icons and the chevron.
        let (w, clock_w) = (1280.0, 56.0);
        let now = Layout::new(w, w - CLOCK_RIGHT, clock_w, 2, true, 3);
        let preview = Layout::new(w, w - CLOCK_RIGHT, clock_w, 3, true, 3);
        let edge = reserved_left(&now, Some(&preview));
        let row = Row::new(w, 20, false, task_limit(edge, None, 1.0));
        let last_right = row.x0() + SLOT * row.buttons as f32;
        let chevron = preview.chevron.unwrap();
        assert!(last_right <= chevron.0, "last task button ends at {last_right}, the preview chevron starts at {}", chevron.0);
        // An embedded control further left still wins.
        assert_eq!(task_limit(edge, Some(600), 1.0), 600.0);
        // No drag: the current edge.
        assert_eq!(reserved_left(&now, None), now.left());
    }
}
