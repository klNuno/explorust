//! The pinned pages of the Main view kept consistent with the slots a page has: a live work-area
//! change (taskbar shown or hidden, More pins) changes the pins per page, and the page, keyboard
//! focus and hover must follow it before the next frame or an arrow.

use crate::layout::Hit;

/// Pages of `pinned` pins at `per_page` slots a page (one at least).
pub fn pages(pinned: usize, per_page: usize) -> usize {
    pinned.div_ceil(per_page.max(1)).max(1)
}

/// Pins shown on `page`.
pub fn tiles_on_page(pinned: usize, per_page: usize, page: usize) -> usize {
    pinned.saturating_sub(page * per_page).min(per_page)
}

/// The page, focus and hover after the page size went from `old` to `per_page` slots. A focused
/// pin keeps its absolute index (so Enter still opens the same app) on its new page and slot;
/// with no pin focused, the page that holds the first pin shown before is shown.
pub fn reconcile(pinned: usize, old: usize, per_page: usize, page: usize, focus: Hit, hover: Hit) -> (usize, Hit, Hit) {
    let (old, per_page) = (old.max(1), per_page.max(1));
    let last = pages(pinned, per_page) - 1;
    let (page, focus) = match focus {
        Hit::Tile(_) if pinned == 0 => (0, Hit::None),
        Hit::Tile(i) => {
            let abs = (page * old + i.min(old - 1)).min(pinned - 1);
            (abs / per_page, Hit::Tile(abs % per_page))
        }
        Hit::PageDot(_) => (((page * old) / per_page).min(last), Hit::None),
        f => (((page * old) / per_page).min(last), f),
    };
    // The pointer finds its target again on its next move.
    let hover = if matches!(hover, Hit::Tile(_) | Hit::PageDot(_)) { Hit::None } else { hover };
    (page, focus, hover)
}

/// The focus after an arrow (dx, dy in -1..1) from tile `i`, with `tiles` pins on the page in
/// `cols` columns and `recs` recommended rows below.
pub fn tile_arrow(i: usize, dx: isize, dy: isize, cols: usize, tiles: usize, recs: usize) -> Hit {
    if tiles == 0 {
        return if dy > 0 && recs > 0 { Hit::Rec(0) } else { Hit::Search };
    }
    let (tiles, recs, cols) = (tiles as isize, recs as isize, cols as isize);
    let j = i as isize + dx + dy * cols;
    if dy > 0 && j >= tiles && recs > 0 {
        Hit::Rec(0)
    } else if dy < 0 && j < 0 {
        Hit::Search
    } else {
        Hit::Tile(j.clamp(0, tiles - 1) as usize)
    }
}

/// The focus after an arrow from recommended row `i` (two columns).
pub fn rec_arrow(i: usize, dx: isize, dy: isize, tiles: usize, recs: usize) -> Hit {
    let (tiles, recs) = (tiles as isize, recs as isize);
    let j = i as isize + dx + dy * 2;
    if recs == 0 && tiles == 0 {
        Hit::Search
    } else if (j < 0 || recs == 0) && tiles > 0 {
        Hit::Tile((tiles - 1) as usize)
    } else {
        Hit::Rec(j.clamp(0, recs - 1) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bigger_page_brings_a_stale_page_and_its_focus_back() {
        // 35 pins on page 2 of a 30-slot layout (5 shown), then the work area grows to 36 slots.
        assert_eq!(tiles_on_page(35, 30, 1), 5);
        let (page, focus, hover) = reconcile(35, 30, 36, 1, Hit::Tile(4), Hit::Tile(2));
        assert_eq!(page, 0, "page 2 of one page");
        assert_eq!(focus, Hit::Tile(34), "the focus left pin 34 for pin {}", match focus { Hit::Tile(i) => i, _ => usize::MAX });
        assert_eq!(hover, Hit::None);
        assert_eq!(reconcile(35, 30, 36, 1, Hit::PageDot(1), Hit::PageDot(1)), (0, Hit::None, Hit::None));
        assert_eq!(reconcile(0, 30, 36, 0, Hit::Tile(0), Hit::None), (0, Hit::None, Hit::None));
        assert_eq!(reconcile(35, 30, 36, 0, Hit::Search, Hit::User), (0, Hit::Search, Hit::User));
    }

    #[test]
    fn the_focused_pin_keeps_its_app_when_the_page_size_changes() {
        // Every pin focused on every page keeps its absolute index across a resize either way.
        for pinned in [1, 7, 29, 30, 31, 35, 61] {
            for (old, new) in [(30, 36), (36, 30), (30, 18), (18, 30), (30, 30)] {
                for abs in 0..pinned {
                    let (page, focus, _) = reconcile(pinned, old, new, abs / old, Hit::Tile(abs % old), Hit::None);
                    assert_eq!(focus, Hit::Tile(abs % new), "{pinned} pins, {old} to {new}: pin {abs}");
                    assert_eq!(page, abs / new, "{pinned} pins, {old} to {new}: pin {abs}");
                    assert!(page < pages(pinned, new));
                }
            }
        }
        // A shrink of the shown page keeps its first pin in view when nothing is focused.
        assert_eq!(reconcile(61, 30, 18, 2, Hit::None, Hit::None).0, 3);
        assert_eq!(reconcile(61, 18, 30, 3, Hit::None, Hit::None).0, 1);
        // A stale slot past the pins goes to the last pin.
        assert_eq!(reconcile(32, 30, 30, 1, Hit::Tile(4), Hit::None), (1, Hit::Tile(1), Hit::None));
    }

    #[test]
    fn arrows_on_an_empty_page_never_panic() {
        assert_eq!(tile_arrow(4, 1, 0, 6, 0, 0), Hit::Search);
        assert_eq!(tile_arrow(4, 0, 1, 6, 0, 3), Hit::Rec(0));
        assert_eq!(rec_arrow(0, 1, 0, 0, 0), Hit::Search);
        assert_eq!(tile_arrow(4, 1, 0, 6, 5, 0), Hit::Tile(4));
        assert_eq!(tile_arrow(0, 0, 1, 6, 5, 0), Hit::Tile(4));
        assert_eq!(tile_arrow(1, 0, -1, 6, 5, 0), Hit::Search);
    }
}
