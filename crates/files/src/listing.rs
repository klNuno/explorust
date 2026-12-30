//! What the shell's window list still has to hear about a window. The window only leaves it here:
//! the list lives in another process, and a thread talks to it (`win::shellwindows`). What waits
//! is merged, so the thread tells the list where the window is, not where it has been.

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
    pub fn merge(&mut self, update: Update<Place, Window>) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(updates: impl IntoIterator<Item = Update<&'static str, &'static str>>) -> Updates<&'static str, &'static str> {
        updates.into_iter().fold(Updates::default(), |mut all, update| {
            all.merge(update);
            all
        })
    }

    #[test]
    fn the_list_hears_where_a_window_is_not_where_it_has_been() {
        assert_eq!(merged([Update::Announce("This PC")]), Updates { announce: Some("This PC"), ..Updates::default() });
        assert_eq!(
            merged([Update::Register("window"), Update::Activated(true), Update::Navigate("C:"), Update::Navigate("D:")]),
            Updates { register: Some("window"), navigate: Some("D:"), activated: Some(true), ..Updates::default() }
        );
    }

    #[test]
    fn a_window_closed_before_its_turn_never_reaches_the_list() {
        assert_eq!(
            merged([Update::Announce("This PC"), Update::Register("window"), Update::Revoke]),
            Updates { revoke: true, ..Updates::default() }
        );
    }
}
