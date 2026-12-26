//! What a key does in an open menu, as Windows' menus answer it: Up and Down move the selection
//! (wrapping, skipping separators and disabled rows), Home and End jump to the ends, Right and
//! Enter open a submenu, Left and Escape close one, Enter runs the selected item, and a letter
//! runs or opens the item whose access key it is (cycles through them when several share it).

use crate::model::{Entry, Hit, Kind, by_mnemonic, next_row};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Home,
    End,
    Left,
    Right,
    Enter,
    Escape,
    Char(char),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    /// The selection moves there.
    Select(Option<Hit>),
    /// The row's submenu opens with its first item selected.
    Open(usize),
    /// The item runs, or its submenu opens with its first item selected.
    Activate(Hit),
    /// This submenu closes, its parent row stays selected.
    Back,
    /// The whole menu closes.
    Close,
}

/// The action of `key` on a level showing `entries` (and `n_top` top-row buttons), its selection
/// `hover`, `depth` 0 for the root.
pub fn on_key(entries: &[Entry], n_top: usize, hover: Option<Hit>, depth: usize, key: Key) -> Action {
    let row = match hover {
        Some(Hit::Row(r) | Hit::Pin(r)) => Some(r),
        _ => None,
    };
    match key {
        Key::Down => match hover {
            Some(Hit::Top(_)) => Action::Select(next_row(entries, None, 1).map(Hit::Row)),
            _ if row.is_none() && n_top > 0 => Action::Select(Some(Hit::Top(0))),
            _ => {
                let next = next_row(entries, row, 1);
                let wrapped = matches!((row, next), (Some(a), Some(b)) if b <= a);
                Action::Select(if wrapped && n_top > 0 { Some(Hit::Top(0)) } else { next.map(Hit::Row) })
            }
        },
        Key::Up => {
            let prev = next_row(entries, row, -1);
            let wrapped = matches!((row, prev), (Some(a), Some(b)) if b >= a);
            match hover {
                Some(Hit::Top(_)) => Action::Select(next_row(entries, None, -1).map(Hit::Row)),
                _ if wrapped && n_top > 0 => Action::Select(Some(Hit::Top(0))),
                _ => Action::Select(prev.map(Hit::Row)),
            }
        }
        Key::Home => Action::Select(if n_top > 0 { Some(Hit::Top(0)) } else { next_row(entries, None, 1).map(Hit::Row) }),
        Key::End => Action::Select(next_row(entries, None, -1).map(Hit::Row)),
        Key::Right => match hover {
            Some(Hit::Top(i)) => Action::Select(Some(Hit::Top((i + 1) % n_top.max(1)))),
            Some(Hit::Row(r)) if entries[r].kind == Kind::Submenu && entries[r].enabled => Action::Open(r),
            Some(Hit::Row(r)) if entries[r].pin.is_some() => Action::Select(Some(Hit::Pin(r))),
            _ => Action::None,
        },
        Key::Left => match hover {
            Some(Hit::Top(i)) => Action::Select(Some(Hit::Top((i + n_top.max(1) - 1) % n_top.max(1)))),
            Some(Hit::Pin(r)) => Action::Select(Some(Hit::Row(r))),
            _ if depth > 0 => Action::Back,
            _ => Action::None,
        },
        Key::Enter => hover.map_or(Action::None, Action::Activate),
        Key::Escape if depth > 0 => Action::Back,
        Key::Escape => Action::Close,
        Key::Char(c) => match by_mnemonic(entries, c).as_slice() {
            [] => Action::None,
            [one] => Action::Activate(Hit::Row(*one)),
            many => {
                let next = many.iter().find(|&&i| Some(i) > row).or(many.first()).copied();
                Action::Select(next.map(Hit::Row))
            }
        },
    }
}

/// The action of a typed character: `repeat` is a `WM_CHAR` of a key held down (bit 30 of its
/// lParam). Windows' menus act on a mnemonic once per press, so a held letter that opened a
/// submenu never runs the item of the same letter in it.
pub fn on_char(entries: &[Entry], n_top: usize, hover: Option<Hit>, depth: usize, c: char, repeat: bool) -> Action {
    if repeat {
        return Action::None;
    }
    on_key(entries, n_top, hover, depth, Key::Char(c))
}

/// The selection of a level after `action` ran on it: a submenu opened from the keyboard keeps
/// its parent row selected, so Escape comes back to it and the next arrow starts there.
pub fn selection_after(entries: &[Entry], hover: Option<Hit>, action: Action) -> Option<Hit> {
    match action {
        Action::Open(r) => Some(Hit::Row(r)),
        Action::Activate(Hit::Row(r)) if entries.get(r).is_some_and(|e| e.kind == Kind::Submenu && e.enabled) => Some(Hit::Row(r)),
        _ => hover,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::parse_label;

    /// Rows from labels: "-" a separator, a leading ">" a submenu, a leading "!" disabled.
    fn rows(labels: &[&str]) -> Vec<Entry> {
        labels
            .iter()
            .enumerate()
            .map(|(i, raw)| {
                if *raw == "-" {
                    return Entry { kind: Kind::Separator, ..Default::default() };
                }
                let (sub, raw) = raw.strip_prefix('>').map_or((false, *raw), |r| (true, r));
                let (enabled, raw) = raw.strip_prefix('!').map_or((true, raw), |r| (false, r));
                let (label, mnemonic, shortcut) = parse_label(raw);
                Entry {
                    id: i as u32 + 1,
                    label,
                    mnemonic,
                    shortcut,
                    kind: if sub { Kind::Submenu } else { Kind::Command },
                    enabled,
                    ..Default::default()
                }
            })
            .collect()
    }

    fn row(i: usize) -> Option<Hit> {
        Some(Hit::Row(i))
    }

    #[test]
    fn the_arrows_reach_a_destinations_pin_button() {
        let e = [
            Entry { id: 1, label: "Music".into(), enabled: true, pin: Some(false), ..Default::default() },
            Entry { id: 2, label: "Close".into(), enabled: true, ..Default::default() },
        ];
        assert_eq!(on_key(&e, 0, Some(Hit::Row(0)), 0, Key::Right), Action::Select(Some(Hit::Pin(0))));
        assert_eq!(on_key(&e, 0, Some(Hit::Pin(0)), 0, Key::Left), Action::Select(Some(Hit::Row(0))));
        assert_eq!(on_key(&e, 0, Some(Hit::Pin(0)), 0, Key::Down), Action::Select(Some(Hit::Row(1))));
        assert_eq!(on_key(&e, 0, Some(Hit::Pin(0)), 0, Key::Enter), Action::Activate(Hit::Pin(0)));
        assert_eq!(on_key(&e, 0, Some(Hit::Row(1)), 0, Key::Right), Action::None);
    }

    #[test]
    fn down_and_up_wrap_and_skip_separators_and_disabled_rows() {
        let e = rows(&["&One", "-", "!&Two", "&Three", "-", ">&More"]);
        assert_eq!(on_key(&e, 0, None, 0, Key::Down), Action::Select(row(0)));
        assert_eq!(on_key(&e, 0, row(0), 0, Key::Down), Action::Select(row(3)));
        assert_eq!(on_key(&e, 0, row(3), 0, Key::Down), Action::Select(row(5)));
        assert_eq!(on_key(&e, 0, row(5), 0, Key::Down), Action::Select(row(0)));
        assert_eq!(on_key(&e, 0, None, 0, Key::Up), Action::Select(row(5)));
        assert_eq!(on_key(&e, 0, row(0), 0, Key::Up), Action::Select(row(5)));
        assert_eq!(on_key(&e, 0, row(3), 0, Key::Up), Action::Select(row(0)));
        assert_eq!(on_key(&e, 0, row(3), 0, Key::Home), Action::Select(row(0)));
        assert_eq!(on_key(&e, 0, row(0), 0, Key::End), Action::Select(row(5)));
    }

    #[test]
    fn right_and_enter_open_a_submenu_left_and_escape_close_it() {
        let e = rows(&["&One", ">&More"]);
        assert_eq!(on_key(&e, 0, row(1), 0, Key::Right), Action::Open(1));
        assert_eq!(on_key(&e, 0, row(1), 0, Key::Enter), Action::Activate(Hit::Row(1)));
        assert_eq!(on_key(&e, 0, row(0), 0, Key::Right), Action::None);
        assert_eq!(on_key(&e, 0, row(0), 1, Key::Left), Action::Back);
        assert_eq!(on_key(&e, 0, row(0), 1, Key::Escape), Action::Back);
        assert_eq!(on_key(&e, 0, row(0), 0, Key::Left), Action::None);
        assert_eq!(on_key(&e, 0, row(0), 0, Key::Escape), Action::Close);
        assert_eq!(on_key(&e, 0, row(0), 0, Key::Enter), Action::Activate(Hit::Row(0)));
        assert_eq!(on_key(&e, 0, None, 0, Key::Enter), Action::None);
    }

    #[test]
    fn an_access_key_runs_its_item_at_once_and_cycles_when_shared() {
        let e = rows(&["Ges&tion des disques", "Ge&stion de l\u{2019}ordinateur", "Arrêter ou se &déconnecter", "&Bureau", "&Sa", "&Sb"]);
        assert_eq!(on_key(&e, 0, None, 0, Key::Char('d')), Action::Activate(Hit::Row(2)));
        assert_eq!(on_key(&e, 0, None, 0, Key::Char('D')), Action::Activate(Hit::Row(2)));
        assert_eq!(on_key(&e, 0, None, 0, Key::Char('t')), Action::Activate(Hit::Row(0)));
        assert_eq!(on_key(&e, 0, None, 0, Key::Char('s')), Action::Select(row(1)));
        assert_eq!(on_key(&e, 0, row(1), 0, Key::Char('s')), Action::Select(row(4)));
        assert_eq!(on_key(&e, 0, row(5), 0, Key::Char('s')), Action::Select(row(1)));
        assert_eq!(on_key(&e, 0, None, 0, Key::Char('z')), Action::None);
    }

    #[test]
    fn the_top_row_takes_down_first_and_left_right_move_in_it() {
        let e = rows(&["&One", "&Two"]);
        assert_eq!(on_key(&e, 3, None, 0, Key::Down), Action::Select(Some(Hit::Top(0))));
        assert_eq!(on_key(&e, 3, Some(Hit::Top(0)), 0, Key::Down), Action::Select(row(0)));
        assert_eq!(on_key(&e, 3, Some(Hit::Top(2)), 0, Key::Right), Action::Select(Some(Hit::Top(0))));
        assert_eq!(on_key(&e, 3, Some(Hit::Top(0)), 0, Key::Left), Action::Select(Some(Hit::Top(2))));
        assert_eq!(on_key(&e, 3, row(1), 0, Key::Down), Action::Select(Some(Hit::Top(0))));
    }

    /// French Win+X: the root, then the power submenu D opens.
    fn winx_fr() -> (Vec<Entry>, Vec<Entry>) {
        (
            rows(&["&Rechercher", "Ex&\u{e9}cuter", "-", ">Arr\u{ea}ter ou se &d\u{e9}connecter", "&Bureau"]),
            rows(&["Se &d\u{e9}connecter", "Mettre en &veille", "&Arr\u{ea}ter", "&Red\u{e9}marrer"]),
        )
    }

    #[test]
    fn a_held_d_opens_the_power_menu_and_never_signs_out() {
        let (root, power) = winx_fr();
        assert_eq!(on_char(&root, 0, None, 0, 'd', false), Action::Activate(Hit::Row(3)));
        // Auto-repeat of the same D now lands in the submenu: nothing runs.
        assert_eq!(on_char(&power, 0, row(0), 1, 'd', true), Action::None, "a held D signed out");
        // A fresh D then A still shuts down.
        assert_eq!(on_char(&power, 0, row(0), 1, 'a', false), Action::Activate(Hit::Row(2)));
        assert_eq!(on_char(&power, 0, row(0), 1, 'd', false), Action::Activate(Hit::Row(0)));
    }

    #[test]
    fn a_submenu_opened_from_the_keyboard_keeps_its_parent_row_selected() {
        let (root, _) = winx_fr();
        let by_letter = on_char(&root, 0, None, 0, 'd', false);
        assert_eq!(selection_after(&root, None, by_letter), row(3), "D left the power row unselected");
        assert_eq!(selection_after(&root, row(0), Action::Open(3)), row(3));
        // A command that runs, or a key that only moves, leaves the selection to its own action.
        assert_eq!(selection_after(&root, row(0), Action::Activate(Hit::Row(4))), row(0));
        assert_eq!(selection_after(&root, row(0), Action::None), row(0));
    }
}
