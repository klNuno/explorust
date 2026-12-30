//! Back and forward history of one tab. The browser reports every completed navigation, ours
//! (back, forward, address, up) and its own (a double-click in the view); `navigated` tells a
//! back or forward move apart from a new place by the move we asked for last.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Back,
    Forward,
}

#[cfg(any(test, target_os = "windows"))]
impl Move {
    pub fn from_xbutton(button: u16) -> Option<Self> {
        match button {
            1 => Some(Self::Back),    // XBUTTON1
            2 => Some(Self::Forward), // XBUTTON2
            _ => None,
        }
    }

    pub fn from_app_command(command: u16) -> Option<Self> {
        const FAPPCOMMAND_MASK: u16 = 0xf000;
        match command & !FAPPCOMMAND_MASK {
            1 => Some(Self::Back),    // APPCOMMAND_BROWSER_BACKWARD
            2 => Some(Self::Forward), // APPCOMMAND_BROWSER_FORWARD
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct History<T> {
    back: Vec<T>,
    current: Option<T>,
    forward: Vec<T>,
    /// The move asked for: its direction, where it lands and how many places it crosses.
    pending: Option<(Move, T, usize)>,
}

impl<T: Clone + PartialEq> History<T> {
    pub fn new() -> Self {
        Self { back: Vec::new(), current: None, forward: Vec::new(), pending: None }
    }

    pub fn current(&self) -> Option<&T> {
        self.current.as_ref()
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Resets history when reusing a prewarmed tab for a different initial folder.
    pub fn clear(&mut self) {
        self.back.clear();
        self.current = None;
        self.forward.clear();
        self.pending = None;
    }

    /// The place a back (or forward) move goes to; the move is applied when `navigated` sees it.
    pub fn begin(&mut self, m: Move) -> Option<T> {
        self.begin_at(m, 0)
    }

    /// `begin`, for the place `index` further in `places`.
    pub fn begin_at(&mut self, m: Move, index: usize) -> Option<T> {
        let target = self.places(m).nth(index)?.clone();
        self.pending = Some((m, target.clone(), index + 1));
        Some(target)
    }

    /// The places behind (or ahead), nearest first.
    pub fn places(&self, m: Move) -> impl Iterator<Item = &T> {
        match m {
            Move::Back => self.back.iter().rev(),
            Move::Forward => self.forward.iter().rev(),
        }
    }

    /// A navigation completed on `place`.
    pub fn navigated(&mut self, place: T) {
        let pending = self.pending.take();
        if self.current.as_ref() == Some(&place) {
            return;
        }
        match pending {
            Some((m, t, steps)) if t == place => {
                let (from, to) = match m {
                    Move::Back => (&mut self.back, &mut self.forward),
                    Move::Forward => (&mut self.forward, &mut self.back),
                };
                for _ in 0..steps {
                    let next = from.pop();
                    to.extend(std::mem::replace(&mut self.current, next));
                }
            }
            _ => {
                if let Some(c) = self.current.take() {
                    self.back.push(c);
                }
                self.forward.clear();
            }
        }
        self.current = Some(place);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_history_buttons_and_app_commands_move_in_both_directions() {
        assert_eq!(Move::from_xbutton(1), Some(Move::Back));
        assert_eq!(Move::from_xbutton(2), Some(Move::Forward));
        assert_eq!(Move::from_xbutton(0), None);
        assert_eq!(Move::from_app_command(0x8001), Some(Move::Back));
        assert_eq!(Move::from_app_command(0x1002), Some(Move::Forward));
        assert_eq!(Move::from_app_command(0x8003), None);
    }

    #[test]
    fn back_and_forward() {
        let mut h = History::new();
        h.navigated("a");
        h.navigated("b");
        h.navigated("c");
        assert_eq!(h.begin(Move::Back), Some("b"));
        h.navigated("b");
        assert_eq!(h.current(), Some(&"b"));
        assert!(h.can_forward());
        assert_eq!(h.begin(Move::Forward), Some("c"));
        h.navigated("c");
        assert_eq!(h.current(), Some(&"c"));
        assert!(!h.can_forward());
    }

    #[test]
    fn a_place_picked_in_the_history_moves_all_the_way() {
        let mut h = History::new();
        for place in ["a", "b", "c", "d"] {
            h.navigated(place);
        }
        assert_eq!(h.places(Move::Back).collect::<Vec<_>>(), [&"c", &"b", &"a"]);
        assert_eq!(h.begin_at(Move::Back, 1), Some("b"));
        h.navigated("b");
        assert_eq!(h.places(Move::Back).collect::<Vec<_>>(), [&"a"]);
        assert_eq!(h.places(Move::Forward).collect::<Vec<_>>(), [&"c", &"d"]);
        assert_eq!(h.begin_at(Move::Forward, 1), Some("d"));
        h.navigated("d");
        assert_eq!(h.places(Move::Back).collect::<Vec<_>>(), [&"c", &"b", &"a"]);
        assert!(!h.can_forward());
        assert_eq!(h.begin_at(Move::Back, 3), None);
    }

    #[test]
    fn a_new_place_clears_forward() {
        let mut h = History::new();
        h.navigated(1);
        h.navigated(2);
        h.begin(Move::Back);
        h.navigated(1);
        h.navigated(3);
        assert!(!h.can_forward());
        assert_eq!(h.begin(Move::Back), Some(1));
    }

    #[test]
    fn a_failed_move_does_not_stick() {
        let mut h = History::new();
        h.navigated(1);
        h.navigated(2);
        h.begin(Move::Back);
        // The browser went elsewhere instead (the move failed, a double-click won).
        h.navigated(5);
        assert_eq!(h.current(), Some(&5));
        assert_eq!(h.begin(Move::Back), Some(2));
    }

    #[test]
    fn same_place_is_not_a_step() {
        let mut h = History::new();
        h.navigated(1);
        h.navigated(1);
        assert!(!h.can_back());
        assert!(h.begin(Move::Forward).is_none());
    }

    #[test]
    fn clear_drops_history_and_pending_moves() {
        let mut h = History::new();
        h.navigated(1);
        h.navigated(2);
        assert_eq!(h.begin(Move::Back), Some(1));
        h.clear();
        assert_eq!(h.current(), None);
        assert!(!h.can_back());
        assert!(!h.can_forward());
        h.navigated(3);
        assert_eq!(h.current(), Some(&3));
        assert!(!h.can_back());
        assert!(!h.can_forward());
    }
}
