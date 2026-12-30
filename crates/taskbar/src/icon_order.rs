//! Which icon a task button shows, in the order Windows' taskbar uses: a pin's icon; for a window
//! with an AppUserModelID its app's icon (shortcut or package); then the window's own icon
//! (WM_GETICON ICON_BIG, ICON_SMALL2, ICON_SMALL, then the class icons); the exe's icon last.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Pin,
    AppsFolder,
    Window,
    Exe,
}

/// The sources to try for a button, first hit wins.
pub fn sources(pinned: bool, aumid: bool) -> &'static [Source] {
    match (pinned, aumid) {
        (true, _) => &[Source::Pin],
        (false, true) => &[Source::AppsFolder, Source::Window, Source::Exe],
        (false, false) => &[Source::Window, Source::Exe],
    }
}

pub const ICON_SMALL: usize = 0;
pub const ICON_BIG: usize = 1;
pub const ICON_SMALL2: usize = 2;
pub const GCLP_HICON: i32 = -14;
pub const GCLP_HICONSM: i32 = -34;

/// One place a window keeps an icon handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// WM_GETICON with this wParam.
    Message(usize),
    /// GetClassLongPtr with this index.
    Class(i32),
}

pub const WINDOW_ORDER: [Handle; 5] = [
    Handle::Message(ICON_BIG),
    Handle::Message(ICON_SMALL2),
    Handle::Message(ICON_SMALL),
    Handle::Class(GCLP_HICON),
    Handle::Class(GCLP_HICONSM),
];

/// The first icon handle the window answers.
pub fn window_icon(answer: impl Fn(Handle) -> isize) -> Option<isize> {
    WINDOW_ORDER.iter().map(|&h| answer(h)).find(|&h| h != 0)
}

/// Unpinned buttons whose cached icon came from a window that is no longer the button's first
/// window, or whose button is gone: their icon is read again.
pub fn stale_window_icons(loaded: &HashMap<String, isize>, first_window: impl Fn(&str) -> Option<isize>) -> Vec<String> {
    let mut keys: Vec<String> = loaded.iter().filter(|&(key, &hwnd)| first_window(key) != Some(hwnd)).map(|(key, _)| key.clone()).collect();
    keys.sort();
    keys
}

/// The pictures read so far: an app's own (no window), or the one read from a window.
pub type Pictures<T> = HashMap<(String, Option<isize>), T>;

/// The picture an unpinned button may show, with the window it was read from: its app's own, else
/// that of the window that leads it, never another window's.
pub fn picture<'a, T>(read: &'a Pictures<T>, key: &str, lead: Option<isize>) -> Option<(Option<isize>, &'a T)> {
    [None, lead].into_iter().find_map(|window| Some((window, read.get(&(key.to_string(), window))?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_never_takes_the_picture_of_another_window() {
        let read = Pictures::from([(("a.exe".to_string(), Some(11)), "window 11"), (("app".to_string(), None), "app")]);
        assert_eq!(picture(&read, "a.exe", Some(11)), Some((Some(11), &"window 11")));
        assert_eq!(picture(&read, "a.exe", Some(22)), None, "the other bar's window lent its picture");
        // The app's own picture serves every window.
        assert_eq!(picture(&read, "app", Some(22)), Some((None, &"app")));
        assert_eq!(picture(&read, "b.exe", Some(11)), None);
    }

    #[test]
    fn a_window_icon_is_read_again_when_its_window_leaves_the_button() {
        let loaded = HashMap::from([("a.exe".to_string(), 11), ("b.exe".to_string(), 33)]);
        // The first of two a.exe windows closed: the button now shows window 22.
        let now = |k: &str| match k {
            "a.exe" => Some(22),
            "b.exe" => Some(33),
            _ => None,
        };
        assert_eq!(stale_window_icons(&loaded, now), vec!["a.exe".to_string()], "kept the closed window's icon");
        // a.exe's last window closed: its button is gone.
        let gone = |k: &str| if k == "b.exe" { Some(33) } else { None };
        assert_eq!(stale_window_icons(&loaded, gone), vec!["a.exe".to_string()]);
    }

    #[test]
    fn an_unpinned_window_shows_its_own_icon_before_the_exe() {
        assert_eq!(sources(false, false), &[Source::Window, Source::Exe]);
        assert_eq!(sources(false, true), &[Source::AppsFolder, Source::Window, Source::Exe]);
        assert_eq!(sources(true, false), &[Source::Pin]);
        assert_eq!(sources(true, true), &[Source::Pin]);
    }

    #[test]
    fn window_icon_follows_the_message_then_class_order() {
        // WM_SETICON ICON_BIG only.
        assert_eq!(window_icon(|h| if h == Handle::Message(ICON_BIG) { 7 } else { 0 }), Some(7));
        // ICON_SMALL2 wins over ICON_SMALL and the class icon.
        assert_eq!(window_icon(|h| match h {
            Handle::Message(ICON_SMALL2) => 5,
            Handle::Message(ICON_SMALL) => 4,
            Handle::Class(_) => 3,
            _ => 0,
        }), Some(5));
        // The class icon when the window sets none, the small one last.
        assert_eq!(window_icon(|h| if h == Handle::Class(GCLP_HICONSM) { 9 } else { 0 }), Some(9));
        assert_eq!(window_icon(|h| match h { Handle::Class(GCLP_HICON) => 8, Handle::Class(_) => 9, _ => 0 }), Some(8));
        assert_eq!(window_icon(|_| 0), None);
    }
}
