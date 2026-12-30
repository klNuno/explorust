//! What the shell's window list still has to hear about each window. The windows only queue it:
//! the list lives in another process, and one thread talks to it (`win::shellwindows`). What waits
//! for a window is merged, so the thread tells the list where a window is, not where it has been.

use std::collections::{HashMap, VecDeque};

pub enum Update<Place, Window> {
    /// A window for this folder is on its way.
    Announce(Place),
    /// The window is there.
    Register(Window),
    Navigate(Place),
    Activated(bool),
    /// The window, or its opening, is over.
    Revoke,
}

/// What to tell the list about one window, in the order of the fields.
#[derive(Debug, PartialEq)]
pub struct Updates<Place, Window> {
    pub announce: Option<Place>,
    pub register: Option<Window>,
    pub navigate: Option<Place>,
    pub activated: Option<bool>,
    pub revoke: bool,
}

impl<Place, Window> Default for Updates<Place, Window> {
    fn default() -> Self {
        Self { announce: None, register: None, navigate: None, activated: None, revoke: false }
    }
}

impl<Place, Window> Updates<Place, Window> {
    fn merge(&mut self, update: Update<Place, Window>) {
        match update {
            Update::Announce(place) => self.announce = Some(place),
            Update::Register(window) => self.register = Some(window),
            Update::Navigate(place) => self.navigate = Some(place),
            Update::Activated(on) => self.activated = Some(on),
            // Nothing that still waited matters: a window closed this fast was never listed.
            Update::Revoke => *self = Self { revoke: true, ..Self::default() },
        }
    }
}

pub struct Queue<Place, Window> {
    order: VecDeque<u32>,
    waiting: HashMap<u32, Updates<Place, Window>>,
}

impl<Place, Window> Default for Queue<Place, Window> {
    fn default() -> Self {
        Self { order: VecDeque::new(), waiting: HashMap::new() }
    }
}

impl<Place, Window> Queue<Place, Window> {
    pub fn push(&mut self, window: u32, update: Update<Place, Window>) {
        if !self.waiting.contains_key(&window) {
            self.order.push_back(window);
        }
        self.waiting.entry(window).or_default().merge(update);
    }

    /// The window that has waited longest, and all there is to tell about it.
    pub fn pop(&mut self) -> Option<(u32, Updates<Place, Window>)> {
        let window = self.order.pop_front()?;
        Some((window, self.waiting.remove(&window)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Names = Queue<&'static str, &'static str>;

    #[test]
    fn a_window_is_announced_then_registered_then_followed() {
        let mut queue = Names::default();
        queue.push(1, Update::Announce("This PC"));
        assert_eq!(queue.pop(), Some((1, Updates { announce: Some("This PC"), ..Updates::default() })));
        queue.push(1, Update::Register("window"));
        queue.push(1, Update::Activated(true));
        queue.push(1, Update::Navigate("C:"));
        queue.push(1, Update::Navigate("D:"));
        assert_eq!(queue.pop(), Some((1, Updates {
            register: Some("window"), navigate: Some("D:"), activated: Some(true), ..Updates::default()
        })));
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn a_window_closed_before_its_turn_never_reaches_the_list() {
        let mut queue = Names::default();
        queue.push(1, Update::Announce("This PC"));
        queue.push(1, Update::Register("window"));
        queue.push(1, Update::Revoke);
        assert_eq!(queue.pop(), Some((1, Updates { revoke: true, ..Updates::default() })));
    }

    #[test]
    fn windows_keep_their_turn() {
        let mut queue = Names::default();
        queue.push(2, Update::Navigate("C:"));
        queue.push(1, Update::Navigate("C:"));
        queue.push(2, Update::Navigate("D:"));
        assert_eq!(queue.pop().map(|(window, _)| window), Some(2));
        assert_eq!(queue.pop().map(|(window, _)| window), Some(1));
        assert_eq!(queue.pop(), None);
    }
}
