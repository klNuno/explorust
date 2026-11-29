//! Keyboard shortcuts for focused Start controls.

use crate::layout::Hit;

#[derive(Clone, Copy)]
pub(crate) enum Key {
    Enter,
    Space,
    Menu,
    F10,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Shortcut {
    Activate(Hit),
    Context(Hit),
    SearchContext,
}

pub(crate) fn shortcut(key: Key, shift: bool, focus: Hit, search: bool, editing: bool) -> Option<Shortcut> {
    match key {
        Key::Space if editing => None,
        Key::Enter | Key::Space if !matches!(focus, Hit::None | Hit::Search) => Some(Shortcut::Activate(focus)),
        Key::Menu => context(focus, search),
        Key::F10 if shift => context(focus, search),
        _ => None,
    }
}

fn context(focus: Hit, search: bool) -> Option<Shortcut> {
    match focus {
        Hit::Tile(_) | Hit::Row(_) | Hit::Rec(_) => Some(Shortcut::Context(focus)),
        _ if search => Some(Shortcut::SearchContext),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_f10_and_menu_open_the_focused_pin_menu() {
        let pin = Hit::Tile(2);
        assert_eq!(shortcut(Key::Menu, false, pin, false, false), Some(Shortcut::Context(pin)));
        assert_eq!(shortcut(Key::F10, true, pin, false, false), Some(Shortcut::Context(pin)));
        assert_eq!(shortcut(Key::F10, false, pin, false, false), None);
    }

    #[test]
    fn space_activates_a_focused_pin_but_remains_text_in_search() {
        let pin = Hit::Tile(2);
        assert_eq!(shortcut(Key::Enter, false, pin, false, false), Some(Shortcut::Activate(pin)));
        assert_eq!(shortcut(Key::Space, false, pin, false, false), Some(Shortcut::Activate(pin)));
        assert_eq!(shortcut(Key::Space, false, Hit::Search, true, true), None);
        assert_eq!(shortcut(Key::Space, false, Hit::None, true, true), None);
    }

    #[test]
    fn active_search_field_owns_space_even_with_a_previous_pin_focus() {
        assert_eq!(shortcut(Key::Space, false, Hit::Tile(0), false, true), None);
    }
}
