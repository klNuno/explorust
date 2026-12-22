//! Moving through the pins: pages kept consistent with the slots a page has (a live work-area
//! change alters the pins per page, and the page and the highlighted pin must follow it before the
//! next frame), and the arrow keys.

use crate::layout::Hit;

/// Where an arrow key goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// An item: a pin by its place among all pins, or a line of All apps.
    To(usize),
    /// Up from the first row: the search field.
    Field,
    /// Left from the first column: the rail.
    Rail,
    Stay,
}

/// Pages of `pinned` pins at `per_page` slots a page (one at least).
pub fn pages(pinned: usize, per_page: usize) -> usize {
    pinned.div_ceil(per_page.max(1)).max(1)
}

/// Pins shown on `page`.
pub fn tiles_on_page(pinned: usize, per_page: usize, page: usize) -> usize {
    pinned.saturating_sub(page * per_page).min(per_page)
}

/// The page and slot of the highlighted pin once the pins changed: where its app is `now`, or its
/// old place `was` when the app left them.
pub fn follow(pinned: usize, per_page: usize, was: usize, now: Option<usize>) -> Option<(usize, usize)> {
    let place = now.unwrap_or(was).min(pinned.checked_sub(1)?);
    Some((place / per_page.max(1), place % per_page.max(1)))
}

/// The page and the highlighted item after the page size went from `old` to `per_page` slots. A
/// highlighted pin keeps its place among the pins (so Enter still opens the same app) on its new
/// page and slot; with none, the page that holds the first pin shown before is shown.
pub fn reconcile(pinned: usize, old: usize, per_page: usize, page: usize, focus: Hit) -> (usize, Hit) {
    let (old, per_page) = (old.max(1), per_page.max(1));
    let last = pages(pinned, per_page) - 1;
    match focus {
        Hit::Tile(_) if pinned == 0 => (0, Hit::None),
        Hit::Tile(i) => {
            let place = (page * old + i.min(old - 1)).min(pinned - 1);
            (place / per_page, Hit::Tile(place % per_page))
        }
        Hit::PageDot(_) => (((page * old) / per_page).min(last), Hit::None),
        f => (((page * old) / per_page).min(last), f),
    }
}

/// The arrow keys (dx, dy in -1..1) from pin `i` of `pinned`, in rows of `cols` that run on from
/// one page to the next.
pub fn pin_step(i: usize, dx: isize, dy: isize, cols: usize, pinned: usize) -> Step {
    if pinned == 0 {
        return Step::Field;
    }
    let i = i.min(pinned - 1);
    if dx < 0 && i % cols == 0 {
        return Step::Rail;
    }
    let to = i as isize + dx + dy * cols as isize;
    if to < 0 {
        Step::Field
    } else if (to as usize) < pinned {
        Step::To(to as usize)
    } else if dy > 0 && i / cols < (pinned - 1) / cols {
        // The row below is shorter.
        Step::To(pinned - 1)
    } else {
        Step::Stay
    }
}

/// The pages to turn for a wheel that moved `notches` more, up when positive. Windows merges the
/// notches of a quick spin into one message; a touchpad sends parts of one, kept in `rest` until
/// it goes the other way.
pub fn wheel_pages(rest: &mut f32, notches: f32) -> isize {
    if *rest * notches < 0.0 {
        *rest = 0.0;
    }
    *rest += notches;
    let whole = rest.trunc();
    *rest -= whole;
    -whole as isize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_highlight_goes_with_its_app_when_the_pins_change() {
        assert_eq!(follow(35, 30, 31, Some(0)), Some((0, 0)), "moved to front");
        assert_eq!(follow(35, 30, 4, Some(32)), Some((1, 2)));
        assert_eq!(follow(34, 30, 4, None), Some((0, 4)), "unpinned: the next pin took its slot");
        assert_eq!(follow(30, 30, 30, None), Some((0, 29)), "the last page emptied");
        assert_eq!(follow(0, 30, 0, None), None);
    }

    #[test]
    fn a_bigger_page_brings_a_stale_page_and_its_pin_back() {
        // 35 pins on page 2 of a 30-slot layout (5 shown), then the work area grows to 36 slots.
        assert_eq!(tiles_on_page(35, 30, 1), 5);
        assert_eq!(reconcile(35, 30, 36, 1, Hit::Tile(4)), (0, Hit::Tile(34)));
        assert_eq!(reconcile(35, 30, 36, 1, Hit::PageDot(1)), (0, Hit::None));
        assert_eq!(reconcile(0, 30, 36, 0, Hit::Tile(0)), (0, Hit::None));
        assert_eq!(reconcile(35, 30, 36, 0, Hit::Search), (0, Hit::Search));
    }

    #[test]
    fn the_highlighted_pin_keeps_its_app_when_the_page_size_changes() {
        for pinned in [1, 7, 29, 30, 31, 35, 61] {
            for (old, new) in [(30, 36), (36, 30), (30, 18), (18, 30), (30, 30)] {
                for place in 0..pinned {
                    let (page, focus) = reconcile(pinned, old, new, place / old, Hit::Tile(place % old));
                    assert_eq!(focus, Hit::Tile(place % new), "{pinned} pins, {old} to {new}: pin {place}");
                    assert_eq!(page, place / new, "{pinned} pins, {old} to {new}: pin {place}");
                    assert!(page < pages(pinned, new));
                }
            }
        }
        // A shrink of the shown page keeps its first pin in view when nothing is highlighted.
        assert_eq!(reconcile(61, 30, 18, 2, Hit::None).0, 3);
        assert_eq!(reconcile(61, 18, 30, 3, Hit::None).0, 1);
        // A stale slot past the pins goes to the last pin.
        assert_eq!(reconcile(32, 30, 30, 1, Hit::Tile(4)), (1, Hit::Tile(1)));
    }

    #[test]
    fn arrows_run_on_to_the_next_page_and_out_of_the_grid() {
        // 18 pins in rows of 5: 3 full rows and one of 3.
        assert_eq!(pin_step(12, 0, 1, 5, 18), Step::To(17));
        assert_eq!(pin_step(14, 0, 1, 5, 18), Step::To(17), "the shorter last row");
        assert_eq!(pin_step(16, 0, 1, 5, 18), Step::Stay);
        assert_eq!(pin_step(17, 1, 0, 5, 18), Step::Stay);
        assert_eq!(pin_step(4, 1, 0, 5, 18), Step::To(5));
        assert_eq!(pin_step(3, 0, -1, 5, 18), Step::Field);
        assert_eq!(pin_step(10, -1, 0, 5, 18), Step::Rail);
        assert_eq!(pin_step(4, 1, 0, 5, 0), Step::Field);
        assert_eq!(pin_step(40, 0, -1, 5, 18), Step::To(12), "a stale place");
    }

    #[test]
    fn a_quick_spin_turns_a_page_per_notch() {
        let mut rest = 0.0;
        assert_eq!(wheel_pages(&mut rest, -3.0), 3);
        assert_eq!(wheel_pages(&mut rest, 1.0), -1);
        assert_eq!((wheel_pages(&mut rest, -0.5), wheel_pages(&mut rest, -0.75)), (0, 1));
        assert_eq!(rest, -0.25);
    }

    #[test]
    fn a_part_of_a_notch_left_one_way_does_not_eat_a_notch_the_other_way() {
        let mut rest = 0.75;
        assert_eq!(wheel_pages(&mut rest, -1.0), 1);
        assert_eq!(rest, 0.0);
    }
}
