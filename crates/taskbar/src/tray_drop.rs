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

/// What an overflow icon is over on the bar, in bar DIPs. `exact` is the bar's own hit test
/// (an icon slot or the chevron). An overflow icon inserts between the promoted `icons` by their
/// midpoints, so the right half of the last one appends after it; the flyout sits centered above
/// the chevron, so a drag straight down from its left columns lands on the bar left of the
/// chevron: anywhere in `zone` (from the flyout's left edge to the quick settings) takes that
/// nearest boundary, like Windows. The chevron keeps its own hit. A bar icon keeps the exact hit
/// only.
pub fn bar_hit(from: Area, exact: Option<BarHit>, x: f32, icons: &[(f32, f32)], zone: (f32, f32)) -> Option<BarHit> {
    if from == Area::Bar || exact == Some(BarHit::Chevron) {
        return exact;
    }
    if exact.is_none() && !(zone.0..zone.1).contains(&x) {
        return None;
    }
    Some(BarHit::Icon(icons.iter().filter(|r| (r.0 + r.1) / 2.0 < x).count()))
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

/// The stored orders after a drop. `bar` and `overflow` are the shown icons by key, in their new
/// order. In each list, the keys of icons not running now keep their places, the shown icons that
/// stay in that list fill the places they had in their new order, an icon that joins it goes
/// right after its new left neighbour (first: before the first shown one), and no key stays in
/// both lists. A list whose shown icons did not move comes out unchanged.
pub fn merge(stored_bar: &mut Vec<String>, stored_overflow: &mut Vec<String>, bar: Vec<String>, overflow: Vec<String>) {
    let live: Vec<&String> = bar.iter().chain(&overflow).collect();
    *stored_bar = merge_area(stored_bar, &live, &bar);
    *stored_overflow = merge_area(stored_overflow, &live, &overflow);
}

fn merge_area(stored: &[String], live: &[&String], shown: &[String]) -> Vec<String> {
    // Icons that left this list go; offline ones and those still here stay.
    let kept: Vec<String> = stored.iter().filter(|k| !live.contains(k) || shown.contains(k)).cloned().collect();
    let mut moved = shown.iter().filter(|k| kept.contains(k));
    let mut out: Vec<String> = kept
        .iter()
        .map(|k| if shown.contains(k) { moved.next().cloned().unwrap_or_else(|| k.clone()) } else { k.clone() })
        .collect();
    for (n, key) in shown.iter().enumerate() {
        if kept.contains(key) {
            continue;
        }
        let at = match n.checked_sub(1).and_then(|p| out.iter().position(|k| *k == shown[p])) {
            Some(left) => left + 1,
            None => out.iter().position(|k| shown.contains(k)).unwrap_or(out.len()),
        };
        out.insert(at, key.clone());
    }
    out
}

/// Keys of icons with no stable id: they keep their place for this session only.
pub const SESSION: &str = "session:";

/// The keys a list stores across restarts.
pub fn persisted(list: &[String]) -> Vec<String> {
    list.iter().filter(|k| !k.starts_with(SESSION)).cloned().collect()
}

/// The place of `key` in a stored list, `usize::MAX` without one: the session order and the
/// stored order are the same list, so an icon that comes back takes its stored place.
pub fn rank(list: &[String], key: &str) -> usize {
    list.iter().position(|k| k == key).unwrap_or(usize::MAX)
}

/// The flyout's cells during a drag that would drop `item` at flyout `slot`: the overflow order
/// the drop leaves (`apply`), so the incumbents open a place for it, an icon coming from the bar
/// included (at the end too).
pub fn preview<K: Copy + PartialEq>(overflow: &[K], item: K, slot: usize) -> Vec<K> {
    apply(&[], overflow, item, Drop { area: Area::Overflow, slot }).1
}

/// The flyout's cells during a drag that would drop `item` at `to`, from the drop's own orders
/// (`apply`): into the flyout the incumbents open a place for it; onto the bar it is lifted out
/// of its cell and the cells after it close up, like Windows.
pub fn flyout_preview<K: Copy + PartialEq>(cells: &[K], item: K, to: Drop) -> Vec<K> {
    apply(&[], cells, item, to).1
}

/// The bar during a drag that would drop `item` at `to`, from the drop's own orders (`apply`):
/// how many icons the bar shows after it, whether the chevron stays, and for each icon shown now
/// (left to right) its slot after the drop (`None` for the dragged one). A bar icon dropped into
/// the flyout is lifted out of the bar, which closes up (`dragged` None).
pub fn bar_preview<K: Copy + PartialEq>(bar: &[K], overflow: &[K], item: K, to: Drop) -> BarPreview {
    let (after, rest, _) = apply(bar, overflow, item, to);
    BarPreview {
        icons: after.len(),
        chevron: !rest.is_empty(),
        slots: bar.iter().map(|k| (*k != item).then(|| after.iter().position(|a| a == k)).flatten()).collect(),
        dragged: after.iter().position(|a| *a == item),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarPreview {
    /// Promoted icons after the drop, the dragged one included.
    pub icons: usize,
    pub chevron: bool,
    /// Per icon shown now: its slot after the drop.
    pub slots: Vec<Option<usize>>,
    /// The dragged icon's slot after the drop, None when it leaves the bar.
    pub dragged: Option<usize>,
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
        assert_eq!(over, s(&["x", "a", "old"]));
    }

    #[test]
    fn the_flyout_preview_moves_only_the_dragged_icon() {
        assert_eq!(preview(&[1, 2, 3, 4], 1, 2), vec![2, 3, 1, 4]);
        assert_eq!(preview(&[1, 2, 3, 4], 4, 0), vec![4, 1, 2, 3]);
    }

    #[test]
    fn an_icon_dragged_from_the_bar_opens_a_cell_in_the_flyout() {
        // Icon 9 comes from the bar: the incumbents make room at its slot, the end included.
        assert_eq!(preview(&[1, 2, 3], 9, 0), vec![9, 1, 2, 3]);
        assert_eq!(preview(&[1, 2, 3], 9, 1), vec![1, 9, 2, 3]);
        assert_eq!(preview(&[1, 2, 3], 9, 3), vec![1, 2, 3, 9]);
        // The pointer past the last icon of a bar drag: the append slot, one more cell.
        assert_eq!(flyout_slot(4, 12.0 + 40.0 * 4.5, 20.0), 3);
        // The preview is the order the drop commits.
        assert_eq!(preview(&[1, 2, 3], 9, 1), apply(&[9, 7], &[1, 2, 3], 9, Drop { area: O, slot: 1 }).1);
    }

    #[test]
    fn an_icon_dragged_from_the_flyout_onto_the_bar_leaves_its_cell_and_the_flyout_closes_up() {
        // Flyout 1, 2, 3; 2 previewed at bar slot 0: the flyout shows 1, 3 while the bar shows 2.
        let to = Drop { area: B, slot: 0 };
        assert_eq!(flyout_preview(&[1, 2, 3], 2, to), vec![1, 3]);
        // The cells the drop commits.
        assert_eq!(flyout_preview(&[1, 2, 3], 2, to), apply(&[7, 8], &[1, 2, 3], 2, to).1);
        // Into the flyout it is the same preview as before.
        assert_eq!(flyout_preview(&[1, 2, 3], 3, Drop { area: O, slot: 0 }), preview(&[1, 2, 3], 3, 0));
    }

    #[test]
    fn a_bar_icon_dragged_into_the_flyout_leaves_the_bar_which_closes_up() {
        // Bar a, b, c; b previewed in the flyout: a and c close up in a bar one icon shorter.
        let to = Drop { area: O, slot: 1 };
        let p = bar_preview(&['a', 'b', 'c'], &['x'], 'b', to);
        assert_eq!(p, BarPreview { icons: 2, chevron: true, slots: vec![Some(0), None, Some(1)], dragged: None });
        // The bar the drop commits.
        assert_eq!(apply(&['a', 'b', 'c'], &['x'], 'b', to).0, vec!['a', 'c']);
        // The last bar icon into an empty flyout: no icon left, the chevron appears.
        let p = bar_preview(&['a'], &[], 'a', Drop { area: O, slot: 0 });
        assert_eq!(p, BarPreview { icons: 0, chevron: true, slots: vec![None], dragged: None });
    }

    #[test]
    fn an_icon_dragged_onto_the_bar_opens_a_slot_among_the_incumbents() {
        // Bar a, b, c; 'x' comes from the flyout to slot 1: a stays, b and c move one slot right
        // in a bar one icon longer; the chevron stays for 'y'.
        let p = bar_preview(&['a', 'b', 'c'], &['x', 'y'], 'x', Drop { area: B, slot: 1 });
        assert_eq!(p, BarPreview { icons: 4, chevron: true, slots: vec![Some(0), Some(2), Some(3)], dragged: Some(1) });
        // Appended after the last icon; the last hidden icon leaves no chevron.
        let p = bar_preview(&['a', 'b'], &['x'], 'x', Drop { area: B, slot: 2 });
        assert_eq!(p, BarPreview { icons: 3, chevron: false, slots: vec![Some(0), Some(1)], dragged: Some(2) });
        // A bar icon moved along the bar: the same slots the bar drag shifts, the dragged one
        // not drawn in place.
        let p = bar_preview(&['a', 'b', 'c'], &['x'], 'a', Drop { area: B, slot: 2 });
        assert_eq!(p, BarPreview { icons: 3, chevron: true, slots: vec![None, Some(0), Some(1)], dragged: Some(2) });
        // The preview is the bar the drop commits.
        let (after, _, _) = apply(&['a', 'b', 'c'], &['x', 'y'], 'x', Drop { area: B, slot: 1 });
        assert_eq!(after, vec!['a', 'x', 'b', 'c']);
    }

    #[test]
    fn a_flyout_reorder_leaves_the_bar_order_of_an_offline_icon_alone() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // Saved bar A, B, C; B is not running. X and Y swap in the flyout.
        let mut bar = s(&["A", "B", "C"]);
        let mut over = s(&["X", "Y"]);
        merge(&mut bar, &mut over, s(&["A", "C"]), s(&["Y", "X"]));
        assert_eq!(bar, s(&["A", "B", "C"]));
        assert_eq!(over, s(&["Y", "X"]));
        // C moves before A on the bar: B keeps its place, A and C take each other's.
        merge(&mut bar, &mut over, s(&["C", "A"]), s(&["Y", "X"]));
        assert_eq!(bar, s(&["C", "B", "A"]));
        // X joins the bar after C: it goes right after C, B stays.
        merge(&mut bar, &mut over, s(&["C", "X", "A"]), s(&["Y"]));
        assert_eq!(bar, s(&["C", "X", "B", "A"]));
        assert_eq!(over, s(&["Y"]));
        // First on the bar: before the first shown icon.
        merge(&mut bar, &mut over, s(&["Y", "C", "X", "A"]), s(&[]));
        assert_eq!(bar, s(&["Y", "C", "X", "B", "A"]));
    }

    #[test]
    fn a_returning_icon_takes_its_stored_slot_now_and_after_a_restart() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let mut bar = s(&["A", "B", "C"]);
        let mut over = s(&["X"]);
        // B is away; a session-only icon is dropped after A.
        let tmp = format!("{SESSION}0x10/1");
        merge(&mut bar, &mut over, vec!["A".into(), tmp.clone(), "C".into()], s(&["X"]));
        assert_eq!(bar, vec!["A".to_string(), tmp.clone(), "B".into(), "C".into()]);
        // B comes back in this session: sorted by the same list, it shows between them again.
        let mut shown = vec!["C", "B", tmp.as_str(), "A"];
        shown.sort_by_key(|k| rank(&bar, k));
        assert_eq!(shown, vec!["A", tmp.as_str(), "B", "C"]);
        // After a restart the stored list has no session key and the same order.
        let stored = persisted(&bar);
        assert_eq!(stored, s(&["A", "B", "C"]));
        let mut shown = vec!["C", "B", "A"];
        shown.sort_by_key(|k| rank(&stored, k));
        assert_eq!(shown, vec!["A", "B", "C"]);
    }

    #[test]
    fn the_owner_flyout_cells_at_100_percent() {
        // 15 icons, 3 full rows of 5: every cell is reachable, the last one included.
        assert_eq!(crate::right::flyout_hit(15, 12.0 + 40.0 * 4.5, 12.0 + 40.0 * 2.5), Some(14));
        assert_eq!(flyout_slot(15, 12.0 + 40.0 * 2.5, 12.0 + 40.0 * 2.5), 12);
        assert_eq!(flyout_slot(15, 223.0, 143.0), 14);
    }

    #[test]
    fn an_overflow_icon_dropped_below_the_flyout_takes_the_nearest_bar_slot() {
        // A bar at 100 % scale, 2560 px wide: 15 hidden icons in a 224x144 flyout at x 2090,
        // the chevron at 2186..2218, 6 promoted icons from 2218 to 2410, quick settings at 2410.
        let icons: Vec<(f32, f32)> = (0..6).map(|i| (2218.0 + 32.0 * i as f32, 2250.0 + 32.0 * i as f32)).collect();
        let zone = (2090.0, 2410.0);
        // Straight down from the flyout's first two columns (x 2102..2182): left of the chevron.
        assert_eq!(bar_hit(O, None, 2120.0, &icons, zone), Some(BarHit::Icon(0)));
        assert_eq!(bar_hit(O, None, 2170.0, &icons, zone), Some(BarHit::Icon(0)));
        // The bar's own hit wins.
        assert_eq!(bar_hit(O, Some(BarHit::Chevron), 2200.0, &icons, zone), Some(BarHit::Chevron));
        assert_eq!(bar_hit(O, Some(BarHit::Icon(3)), 2320.0, &icons, zone), Some(BarHit::Icon(3)));
        // Outside the zone (the task buttons, the clock): no drop.
        assert_eq!(bar_hit(O, None, 1500.0, &icons, zone), None);
        assert_eq!(bar_hit(O, None, 2500.0, &icons, zone), None);
        // A bar icon is not promoted by the zone: a miss stays a miss.
        assert_eq!(bar_hit(B, None, 2120.0, &icons, zone), None);
        // No promoted icon yet: the first slot.
        assert_eq!(bar_hit(O, None, 2300.0, &[], (2200.0, 2410.0)), Some(BarHit::Icon(0)));
        // The right half of the last promoted icon appends after it, its left half inserts
        // before it; the bar's own icon hit does not override the midpoints.
        assert_eq!(bar_hit(O, Some(BarHit::Icon(5)), 2400.0, &icons, zone), Some(BarHit::Icon(6)));
        assert_eq!(bar_hit(O, Some(BarHit::Icon(5)), 2380.0, &icons, zone), Some(BarHit::Icon(5)));
        assert_eq!(target(O, bar_hit(O, Some(BarHit::Icon(5)), 2400.0, &icons, zone), None, 15), Some(Drop { area: B, slot: 6 }));
        // Then the whole path: the drop promotes the icon at bar slot 0.
        assert_eq!(target(O, bar_hit(O, None, 2120.0, &icons, zone), None, 15), Some(Drop { area: B, slot: 0 }));
    }
}
