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

/// The page, focus and hover after the page size became `per_page`.
pub fn reconcile(pinned: usize, per_page: usize, page: usize, focus: Hit, hover: Hit) -> (usize, Hit, Hit) {
    let page = page.min(pages(pinned, per_page) - 1);
    let tiles = tiles_on_page(pinned, per_page, page);
    let focus = match focus {
        Hit::Tile(_) if tiles == 0 => Hit::None,
        Hit::Tile(i) => Hit::Tile(i.min(tiles - 1)),
        Hit::PageDot(_) => Hit::None,
        f => f,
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
        let (page, focus, hover) = reconcile(35, 36, 1, Hit::Tile(4), Hit::Tile(2));
        assert_eq!(page, 0, "page 2 of one page");
        assert_eq!(focus, Hit::Tile(4));
        assert_eq!(hover, Hit::None);
        // Focus past the pins of the page it lands on goes to its last pin.
        assert_eq!(reconcile(35, 30, 0, Hit::Tile(29), Hit::None), (0, Hit::Tile(29), Hit::None));
        assert_eq!(reconcile(32, 30, 1, Hit::Tile(4), Hit::None), (1, Hit::Tile(1), Hit::None));
        assert_eq!(reconcile(35, 36, 1, Hit::PageDot(1), Hit::PageDot(1)), (0, Hit::None, Hit::None));
        assert_eq!(reconcile(0, 36, 0, Hit::Tile(0), Hit::None), (0, Hit::None, Hit::None));
        assert_eq!(reconcile(35, 36, 0, Hit::Search, Hit::User), (0, Hit::Search, Hit::User));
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
