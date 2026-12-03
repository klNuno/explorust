//! Storing a tray drop. The orders are one registry value (`tray_order`), but an icon that changes
//! area also changes its promotion, Windows' own `IsPromoted`: a second write. The orders go first
//! with the promotion marked pending, then the promotion, then the orders without the mark. A
//! promotion that fails is undone from the orders; when that undo fails too, the registry keeps
//! the new orders with the promotion pending and the next start finishes the drop (`resume`), as
//! it does after an exit between the writes. Pure logic over `Store`, tested on any OS.

use crate::tray_drop::SESSION;
use crate::tray_order::{self, Orders};

/// The two registry writes of a drop.
pub trait Store {
    /// Writes the `Orders` value; false when it was not stored.
    fn write_orders(&mut self, text: &str) -> bool;
    /// Stores the dragged icon's promotion; false when it was not stored.
    fn promote(&mut self, promoted: bool) -> bool;
}

/// What a drop left stored, so the shell's state matches the registry.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Orders and promotion stored: the shell takes the new orders and promotion.
    Saved,
    /// Nothing stored, or the undo of the orders worked: the shell keeps its state.
    Undone(String),
    /// The promotion and the undo both failed: the registry holds the new orders with the
    /// promotion pending. The shell takes those orders, keeps the icon's promotion as stored, and
    /// the next start applies the pending one.
    Pending(String),
}

/// The pending promotions with `key`'s left out: the others wait for their own icons.
pub fn without(pending: &[(String, bool)], key: &str) -> Vec<(String, bool)> {
    pending.iter().filter(|(k, _)| k != key).cloned().collect()
}

/// Whether a promotion of the icon ordered by `key` may be stored. An icon whose stable id is
/// shared by another live registration is ordered by a session key (`tray_key`): its stable
/// promotion would move the other icon too on the next registration, so it stays for this
/// session, held by the registration (`Settings::save_drop`).
pub fn persists(key: &str) -> bool {
    !key.starts_with(SESSION)
}

/// Stores the drop from `old` to `new`; `promotion` is the dragged icon's key and new promotion
/// when it changed area. The pending promotions of other icons are kept: an icon still offline
/// finishes its own drop when it registers. A session-key promotion writes only the orders.
pub fn commit(store: &mut dyn Store, old: &Orders, new: &Orders, promotion: Option<(String, bool)>) -> Outcome {
    let Some(promotion) = promotion.filter(|(k, _)| persists(k)) else {
        let next = Orders { pending: old.pending.clone(), ..new.clone() };
        return if store.write_orders(&tray_order::encode(&next)) { Outcome::Saved } else { Outcome::Undone(format!("could not write {}", tray_order::VALUE)) };
    };
    let promoted = promotion.1;
    let rest = without(&old.pending, &promotion.0);
    let mut pending = rest.clone();
    pending.push(promotion);
    let marked = Orders { pending, ..new.clone() };
    if !store.write_orders(&tray_order::encode(&marked)) {
        return Outcome::Undone(format!("could not write {}", tray_order::VALUE));
    }
    if !store.promote(promoted) {
        return if store.write_orders(&tray_order::encode(old)) {
            Outcome::Undone("could not save the promotion; drop undone".into())
        } else {
            Outcome::Pending("could not save the promotion nor undo the orders; the next start applies it".into())
        };
    }
    // Failing here leaves the mark, which the next start applies again: the same promotion.
    let _ = store.write_orders(&tray_order::encode(&Orders { pending: rest, ..new.clone() }));
    Outcome::Saved
}

/// The orders the shell holds after `commit` gave `outcome`: the registry's.
pub fn after(old: &Orders, new: &Orders, promotion: Option<&(String, bool)>, outcome: &Outcome) -> Orders {
    match (outcome, promotion.filter(|(k, _)| persists(k))) {
        (Outcome::Undone(_), _) => old.clone(),
        (Outcome::Saved, None) => Orders { pending: old.pending.clone(), ..new.clone() },
        (Outcome::Saved, Some((key, _))) => Orders { pending: without(&old.pending, key), ..new.clone() },
        (Outcome::Pending(_), p) => {
            let mut pending = p.map_or_else(|| old.pending.clone(), |(key, _)| without(&old.pending, key));
            pending.extend(p.cloned());
            Orders { pending, ..new.clone() }
        }
    }
}

/// The promotion to apply to the icon of `key` as it registers, when a drop of it was cut short.
pub fn resume(stored: &Orders, key: &str) -> Option<bool> {
    stored.pending.iter().find(|(k, _)| k == key).map(|(_, p)| *p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A registry: `Orders`, the icon's promotion, the writes that fail and the write after which
    /// the shell exits.
    #[derive(Default)]
    struct Fake {
        orders: String,
        promoted: bool,
        writes: usize,
        failing: Vec<usize>,
        exit_after: Option<usize>,
    }

    impl Fake {
        fn step(&mut self) -> bool {
            self.writes += 1;
            !self.failing.contains(&self.writes) && self.exit_after.is_none_or(|n| self.writes <= n)
        }
    }

    impl Store for Fake {
        fn write_orders(&mut self, text: &str) -> bool {
            let ok = self.step();
            if ok {
                self.orders = text.into();
            }
            ok
        }
        fn promote(&mut self, promoted: bool) -> bool {
            let ok = self.step();
            if ok {
                self.promoted = promoted;
            }
            ok
        }
    }

    fn lists(bar: &[&str], overflow: &[&str]) -> Orders {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect();
        Orders { bar: s(bar), overflow: s(overflow), pending: Vec::new() }
    }

    /// `x` dragged from the flyout onto the bar.
    fn drop_x(fake: &mut Fake) -> Outcome {
        let old = lists(&["a"], &["x", "y"]);
        fake.orders = tray_order::encode(&old);
        commit(fake, &old, &lists(&["a", "x"], &["y"]), Some(("x".into(), true)))
    }

    /// What the next start makes of the registry: the stored orders and x's promotion.
    fn restart(fake: &Fake) -> (Orders, bool) {
        let mut stored = tray_order::decode(Some(&fake.orders), None, None);
        let promoted = resume(&stored, "x").unwrap_or(fake.promoted);
        stored.pending = without(&stored.pending, "x");
        (stored, promoted)
    }

    #[test]
    fn a_drop_stores_its_orders_and_promotion() {
        let mut fake = Fake::default();
        assert_eq!(drop_x(&mut fake), Outcome::Saved);
        assert!(fake.promoted);
        assert_eq!(tray_order::decode(Some(&fake.orders), None, None), lists(&["a", "x"], &["y"]));
    }

    #[test]
    fn a_failed_order_write_stores_nothing() {
        let mut fake = Fake { failing: vec![1], ..Fake::default() };
        assert!(matches!(drop_x(&mut fake), Outcome::Undone(_)));
        assert_eq!(restart(&fake), (lists(&["a"], &["x", "y"]), false));
    }

    #[test]
    fn a_failed_promotion_is_undone_from_the_orders() {
        let mut fake = Fake { failing: vec![2], ..Fake::default() };
        assert!(matches!(drop_x(&mut fake), Outcome::Undone(_)));
        assert_eq!(restart(&fake), (lists(&["a"], &["x", "y"]), false));
    }

    #[test]
    fn a_failed_undo_is_reported_and_finished_on_the_next_start() {
        let mut fake = Fake { failing: vec![2, 3], ..Fake::default() };
        assert!(matches!(drop_x(&mut fake), Outcome::Pending(_)));
        assert!(!fake.promoted);
        assert_eq!(restart(&fake), (lists(&["a", "x"], &["y"]), true));
    }

    #[test]
    fn an_exit_between_the_writes_is_finished_on_the_next_start() {
        for exit_after in 0..3 {
            let mut fake = Fake { exit_after: Some(exit_after), ..Fake::default() };
            drop_x(&mut fake);
            let (stored, promoted) = restart(&fake);
            // Either the old drop state or the new one, never the new orders without the promotion.
            let new = (lists(&["a", "x"], &["y"]), true);
            let old = (lists(&["a"], &["x", "y"]), false);
            assert!((stored.clone(), promoted) == new || (stored.clone(), promoted) == old, "exit after {exit_after}: {stored:?} promoted {promoted}");
        }
    }

    #[test]
    fn a_later_drop_keeps_the_pending_promotion_of_an_icon_still_offline() {
        // X's drop was cut short: its orders are stored with its promotion pending.
        let mut fake = Fake { failing: vec![2, 3], ..Fake::default() };
        assert!(matches!(drop_x(&mut fake), Outcome::Pending(_)));
        // Restart with X offline: nothing resumes it. Y then moves from the flyout to the bar.
        let old = tray_order::decode(Some(&fake.orders), None, None);
        let mut new = old.clone();
        new.overflow.retain(|k| k != "y");
        new.bar.push("y".into());
        let mut fake = Fake { orders: fake.orders.clone(), ..Fake::default() };
        assert_eq!(commit(&mut fake, &old, &new, Some(("y".into(), true))), Outcome::Saved);
        let stored = tray_order::decode(Some(&fake.orders), None, None);
        assert!(stored.bar.contains(&"x".to_string()), "x still ordered on the bar");
        assert_eq!(resume(&stored, "x"), Some(true), "x's promotion still pending after y's drop");
        assert_eq!(resume(&stored, "y"), None, "y's own promotion was stored");
    }

    #[test]
    fn an_ambiguous_registration_never_stores_a_shared_promotion() {
        // Two windows of one exe with one uID: the dragged one has a session key.
        let mut fake = Fake::default();
        let key = format!("{}0x10/7", crate::tray_drop::SESSION);
        let old = lists(&["a"], &[&key]);
        fake.orders = tray_order::encode(&old);
        let new = lists(&["a", &key], &[]);
        assert_eq!(commit(&mut fake, &old, &new, Some((key.clone(), true))), Outcome::Saved);
        assert!(!fake.promoted, "the shared promotion was written");
        assert_eq!(fake.writes, 1, "one write: the orders, no promotion");
    }

    #[test]
    fn a_same_area_drop_keeps_a_pending_promotion() {
        let mut fake = Fake::default();
        let old = Orders { pending: vec![("z".into(), true)], ..lists(&["a", "b"], &[]) };
        assert_eq!(commit(&mut fake, &old, &lists(&["b", "a"], &[]), None), Outcome::Saved);
        assert_eq!(tray_order::decode(Some(&fake.orders), None, None).pending, vec![("z".into(), true)]);
    }
}
