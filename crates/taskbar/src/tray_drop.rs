//! Dragging a notification icon, as Windows 11 does: inside the overflow flyout to reorder it,
//! from the flyout onto the bar's icons to promote it, from the bar onto the chevron or the open
//! flyout to send it back. Where a drop lands, the two orders it leaves and what the stored orders
//! become. Pure logic, tested on any OS.

use crate::right::{FLYOUT_CELL, FLYOUT_COLS, FLYOUT_PAD};

/// The two places an icon shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    /// Beside the clock (promoted).
    Bar,
    /// Behind the chevron.
    Overflow,
}

/// A drop: the area and the slot the icon takes there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drop {
    pub area: Area,
    pub slot: usize,
}

/// What the pointer is over on the bar during the drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarHit {
    /// Promoted icon slot `n`, left to right.
    Icon(usize),
    Chevron,
}

/// The flyout cell under a flyout point in DIPs, as an insertion slot among `slots` places (the
/// icons the flyout shows when the dragged one is among them, one more when it comes from the
/// bar). A point between cells or in the padding takes the nearest cell.
pub fn flyout_slot(slots: usize, x: f32, y: f32) -> usize {
    let cols = FLYOUT_COLS.min(slots.max(1));
    let rows = slots.max(1).div_ceil(FLYOUT_COLS);
    let col = (((x - FLYOUT_PAD) / FLYOUT_CELL).floor().max(0.0) as usize).min(cols - 1);
    let row = (((y - FLYOUT_PAD) / FLYOUT_CELL).floor().max(0.0) as usize).min(rows - 1);
    (row * FLYOUT_COLS + col).min(slots.saturating_sub(1))
}

/// Where the dragged icon would land. `in_flyout` is the flyout slot under the pointer, when the
/// pointer is over the open flyout; `bar` what it is over on the bar.
pub fn target(from: Area, bar: Option<BarHit>, in_flyout: Option<usize>, overflow_len: usize) -> Option<Drop> {
    if let Some(slot) = in_flyout {
        return Some(Drop { area: Area::Overflow, slot });
    }
    match (bar?, from) {
        (BarHit::Icon(slot), _) => Some(Drop { area: Area::Bar, slot }),
        // The chevron sends a bar icon back behind it, at the end, and puts an overflow icon
        // first on the bar (the slot beside the chevron).
        (BarHit::Chevron, Area::Bar) => Some(Drop { area: Area::Overflow, slot: overflow_len }),
        (BarHit::Chevron, Area::Overflow) => Some(Drop { area: Area::Bar, slot: 0 }),
    }
}

/// The bar and overflow orders after `item` lands at `to`, and the promotion to store when it
/// changed area (`Some(true)`: now on the bar).
pub fn apply<K: Copy + PartialEq>(bar: &[K], overflow: &[K], item: K, to: Drop) -> (Vec<K>, Vec<K>, Option<bool>) {
    let from = if bar.contains(&item) { Area::Bar } else { Area::Overflow };
    let mut bar: Vec<K> = bar.iter().copied().filter(|k| *k != item).collect();
    let mut overflow: Vec<K> = overflow.iter().copied().filter(|k| *k != item).collect();
    let list = if to.area == Area::Bar { &mut bar } else { &mut overflow };
    list.insert(to.slot.min(list.len()), item);
    let promoted = (from != to.area).then_some(to.area == Area::Bar);
    (bar, overflow, promoted)
}

/// The stored orders after a drop: the shown icons (`bar`, `overflow`, by stable id) take their
/// new places at the end of their list, the ids of icons not running now keep theirs, and no id
/// stays in both lists.
pub fn merge(stored_bar: &mut Vec<String>, stored_overflow: &mut Vec<String>, bar: Vec<String>, overflow: Vec<String>) {
    for list in [&mut *stored_bar, &mut *stored_overflow] {
        list.retain(|id| !bar.contains(id) && !overflow.contains(id));
    }
    stored_bar.extend(bar);
    stored_overflow.extend(overflow);
}

/// The overflow order of a drag preview inside the flyout: the icons in the cells as they would
/// be after the drop, so the flyout keeps its size while the dragged icon moves.
pub fn preview<K: Copy + PartialEq>(overflow: &[K], item: K, slot: usize) -> Vec<K> {
    let mut v: Vec<K> = overflow.iter().copied().filter(|k| *k != item).collect();
    if v.len() == overflow.len() {
        return overflow.to_vec();
    }
    v.insert(slot.min(v.len()), item);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: Area = Area::Bar;
    const O: Area = Area::Overflow;

    #[test]
    fn the_flyout_slot_is_the_cell_under_the_pointer_clamped_to_the_icons() {
        // 7 icons: 5 on the first row, 2 on the second, 40 DIP cells after 12 DIPs of padding.
        assert_eq!(flyout_slot(7, 13.0, 13.0), 0);
        assert_eq!(flyout_slot(7, 12.0 + 40.0 * 3.5, 30.0), 3);
        assert_eq!(flyout_slot(7, 12.0 + 40.0 * 1.5, 12.0 + 40.0 * 1.5), 6);
        // Past the last icon of the second row: the last slot.
        assert_eq!(flyout_slot(7, 12.0 + 40.0 * 4.5, 12.0 + 40.0 * 1.5), 6);
        // In the padding and outside the grid: the nearest cell.
        assert_eq!(flyout_slot(7, 2.0, 2.0), 0);
        assert_eq!(flyout_slot(7, 500.0, 2.0), 4);
        // From the bar, one more place than the flyout shows: after the last icon.
        assert_eq!(flyout_slot(8, 12.0 + 40.0 * 2.5, 12.0 + 40.0 * 1.5), 7);
        assert_eq!(flyout_slot(1, 300.0, 300.0), 0);
    }

    #[test]
    fn a_drop_lands_in_the_flyout_on_a_bar_icon_or_behind_the_chevron() {
        assert_eq!(target(O, None, Some(2), 5), Some(Drop { area: O, slot: 2 }));
        // The flyout wins over the bar (it sits above it).
        assert_eq!(target(B, Some(BarHit::Icon(1)), Some(0), 5), Some(Drop { area: O, slot: 0 }));
        assert_eq!(target(O, Some(BarHit::Icon(1)), None, 5), Some(Drop { area: B, slot: 1 }));
        assert_eq!(target(B, Some(BarHit::Chevron), None, 5), Some(Drop { area: O, slot: 5 }));
        assert_eq!(target(O, Some(BarHit::Chevron), None, 5), Some(Drop { area: B, slot: 0 }));
        // Anywhere else (the desktop, the clock): the drag is dropped without a change.
        assert_eq!(target(O, None, None, 5), None);
    }

    #[test]
    fn reordering_inside_the_flyout_keeps_the_promotion() {
        let (bar, over, promoted) = apply(&['a'], &['x', 'y', 'z'], 'x', Drop { area: O, slot: 2 });
        assert_eq!((bar, over, promoted), (vec!['a'], vec!['y', 'z', 'x'], None));
        let (_, over, _) = apply(&['a'], &['x', 'y', 'z'], 'z', Drop { area: O, slot: 0 });
        assert_eq!(over, vec!['z', 'x', 'y']);
    }

    #[test]
    fn dragging_out_of_the_flyout_promotes_at_the_drop_slot() {
        let (bar, over, promoted) = apply(&['a', 'b'], &['x', 'y'], 'y', Drop { area: B, slot: 1 });
        assert_eq!((bar, over, promoted), (vec!['a', 'y', 'b'], vec!['x'], Some(true)));
        // Past the last icon: appended.
        let (bar, _, _) = apply(&['a', 'b'], &['x'], 'x', Drop { area: B, slot: 9 });
        assert_eq!(bar, vec!['a', 'b', 'x']);
    }

    #[test]
    fn dragging_a_bar_icon_to_the_flyout_or_the_chevron_demotes_it() {
        let (bar, over, promoted) = apply(&['a', 'b'], &['x', 'y'], 'a', Drop { area: O, slot: 1 });
        assert_eq!((bar, over, promoted), (vec!['b'], vec!['x', 'a', 'y'], Some(false)));
        let to = target(B, Some(BarHit::Chevron), None, 2).unwrap();
        let (bar, over, promoted) = apply(&['a', 'b'], &['x', 'y'], 'b', to);
        assert_eq!((bar, over, promoted), (vec!['a'], vec!['x', 'y', 'b'], Some(false)));
        // Moving along the bar stays a reorder.
        let (bar, _, promoted) = apply(&['a', 'b', 'c'], &[], 'a', Drop { area: B, slot: 2 });
        assert_eq!((bar, promoted), (vec!['b', 'c', 'a'], None));
    }

    #[test]
    fn the_stored_orders_keep_absent_icons_and_never_list_one_twice() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let mut bar = s(&["gone", "a", "b"]);
        let mut over = s(&["x", "old"]);
        // 'b' was promoted to the bar, 'a' demoted, 'x' kept.
        merge(&mut bar, &mut over, s(&["b"]), s(&["x", "a"]));
        assert_eq!(bar, s(&["gone", "b"]));
        assert_eq!(over, s(&["old", "x", "a"]));
    }

    #[test]
    fn the_flyout_preview_moves_only_the_dragged_icon() {
        assert_eq!(preview(&[1, 2, 3, 4], 1, 2), vec![2, 3, 1, 4]);
        assert_eq!(preview(&[1, 2, 3, 4], 4, 0), vec![4, 1, 2, 3]);
        // An icon from the bar is not in the flyout's cells: nothing moves.
        assert_eq!(preview(&[1, 2, 3], 9, 0), vec![1, 2, 3]);
    }
}
