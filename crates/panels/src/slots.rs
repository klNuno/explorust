//! Which place of a bitmap holds which drawing. The oldest drawing gives its place to a new one,
//! never one the frame being made shows.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;

pub struct Slots<K> {
    held: HashMap<K, usize>,
    /// What each place holds and the last frame that showed it.
    places: Vec<(Option<K>, u64)>,
    frame: u64,
}

impl<K: Clone + Eq + Hash> Slots<K> {
    pub fn new(count: usize) -> Self {
        Slots { held: HashMap::new(), places: vec![(None, 0); count], frame: 0 }
    }

    pub fn next_frame(&mut self) {
        self.frame += 1;
    }

    /// The place of a drawing this frame shows.
    pub fn find<Q: ?Sized + Eq + Hash>(&mut self, key: &Q) -> Option<usize>
    where
        K: Borrow<Q>,
    {
        let place = *self.held.get(key)?;
        self.places[place].1 = self.frame;
        Some(place)
    }

    /// A place for a new drawing of this frame. None when the frame already fills them all.
    pub fn take(&mut self, key: K) -> Option<usize> {
        let (place, (old, used)) = self.places.iter_mut().enumerate().min_by_key(|(_, (held, used))| (held.is_some(), *used))?;
        if old.is_some() && *used == self.frame {
            return None;
        }
        if let Some(old) = old.replace(key.clone()) {
            self.held.remove(&old);
        }
        *used = self.frame;
        self.held.insert(key, place);
        Some(place)
    }

    /// Forgets a drawing that could not be made.
    pub fn free<Q: ?Sized + Eq + Hash>(&mut self, key: &Q)
    where
        K: Borrow<Q>,
    {
        if let Some(place) = self.held.remove(key) {
            self.places[place] = (None, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing_keeps_its_place_from_frame_to_frame() {
        let mut s = Slots::new(3);
        s.next_frame();
        assert_eq!(s.find(&"a"), None);
        let a = s.take("a");
        s.next_frame();
        assert!(a.is_some());
        assert_eq!(s.find(&"a"), a);
    }

    #[test]
    fn free_places_go_first_then_the_one_unseen_for_longest() {
        let mut s = Slots::new(3);
        for key in ["a", "b", "c"] {
            s.next_frame();
            s.take(key);
        }
        assert!(["a", "b", "c"].iter().all(|k| s.find(k).is_some()));
        s.next_frame();
        s.find(&"a");
        s.next_frame();
        s.find(&"c");
        let b = s.held["b"];
        assert_eq!(s.take("d"), Some(b));
        assert_eq!(s.find(&"b"), None);
        assert!(s.find(&"a").is_some() && s.find(&"c").is_some() && s.find(&"d").is_some());
    }

    #[test]
    fn a_frame_never_loses_what_it_shows() {
        let mut s = Slots::new(2);
        s.next_frame();
        s.take("a");
        s.take("b");
        assert_eq!(s.take("c"), None);
        assert!(s.find(&"a").is_some() && s.find(&"b").is_some());
        s.next_frame();
        s.find(&"b");
        assert!(s.take("c").is_some());
        assert_eq!(s.find(&"a"), None);
        assert!(s.find(&"b").is_some());
    }

    #[test]
    fn a_failed_drawing_leaves_its_place() {
        let mut s = Slots::new(1);
        s.next_frame();
        s.take("a");
        s.free(&"a");
        assert_eq!(s.find(&"a"), None);
        assert_eq!(s.take("b"), Some(0));
    }
}
