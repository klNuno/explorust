//! Keyboard shortcuts for the highlighted item of Start.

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

/// What `key` does with `focus` highlighted, `search` with results shown. `typing`: the keyboard
/// is in the search field, where Space is text.
pub(crate) fn shortcut(key: Key, shift: bool, focus: Hit, search: bool, typing: bool) -> Option<Shortcut> {
    match key {
        Key::Space if typing => None,
        Key::Enter | Key::Space if !matches!(focus, Hit::None | Hit::Search) => Some(Shortcut::Activate(focus)),
        Key::Menu => context(focus, search),
        Key::F10 if shift => context(focus, search),
        _ => None,
    }
}

fn context(focus: Hit, search: bool) -> Option<Shortcut> {
    match focus {
        Hit::Tile(_) | Hit::Row(_) => Some(Shortcut::Context(focus)),
        Hit::None | Hit::Search | Hit::Action(_) if search => Some(Shortcut::SearchContext),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_f10_and_menu_open_the_highlighted_pin_menu() {
        let pin = Hit::Tile(2);
        assert_eq!(shortcut(Key::Menu, false, pin, false, false), Some(Shortcut::Context(pin)));
        assert_eq!(shortcut(Key::F10, true, pin, false, false), Some(Shortcut::Context(pin)));
        assert_eq!(shortcut(Key::F10, false, pin, false, false), None);
    }

    #[test]
    fn space_activates_an_item_the_keyboard_reached_and_is_text_otherwise() {
        let pin = Hit::Tile(2);
        assert_eq!(shortcut(Key::Space, false, pin, false, false), Some(Shortcut::Activate(pin)));
        assert_eq!(shortcut(Key::Space, false, Hit::Search, true, true), None);
        assert_eq!(shortcut(Key::Space, false, Hit::None, true, true), None);
        // The pointer rests on a pin while the user types.
        assert_eq!(shortcut(Key::Space, false, pin, false, true), None);
        assert_eq!(shortcut(Key::Enter, false, pin, false, true), Some(Shortcut::Activate(pin)));
    }

    #[test]
    fn the_menu_key_goes_to_the_selected_result_but_not_from_the_rail() {
        assert_eq!(shortcut(Key::Menu, false, Hit::Search, true, true), Some(Shortcut::SearchContext));
        assert_eq!(shortcut(Key::Menu, false, Hit::Action(1), true, false), Some(Shortcut::SearchContext));
        assert_eq!(shortcut(Key::Menu, false, Hit::Power, true, false), None);
        assert_eq!(shortcut(Key::Menu, false, Hit::Search, false, true), None);
    }
}
