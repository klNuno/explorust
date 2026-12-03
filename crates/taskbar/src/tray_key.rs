//! The key that orders a notification icon. An icon's stable id is its GUID, else its uID and
//! executable path; two windows of one executable can register the same uID without a GUID, and
//! then that id cannot tell them apart. Such icons are ordered by their registration (a session
//! key, `tray_drop::SESSION`), and their shared id is never stored for either. Pure logic, tested
//! on any OS.

/// The ordering key: the stable id when `holders` (the live registrations with that id) is one,
/// else the registration's `session` key.
pub fn order_key(stable: Option<&str>, holders: usize, session: String) -> String {
    match stable {
        Some(id) if holders <= 1 => id.to_owned(),
        _ => session,
    }
}

/// The icon's place in a stored list: its own key's, else, for an icon whose shared stable id
/// put it on the session order and that has no place there yet, the place of that id (ties keep
/// registration order, the sort is stable). `usize::MAX` without either.
pub fn rank(list: &[String], key: &str, stable: Option<&str>) -> usize {
    let at = |k: &str| list.iter().position(|x| x == k);
    at(key).or_else(|| stable.and_then(at)).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray_drop::{self, Area, Drop, SESSION};

    /// Two windows of one executable, both with uID 7 and no GUID, then an icon with its own id.
    struct Live {
        stable: Vec<Option<&'static str>>,
        session: Vec<String>,
    }

    impl Live {
        fn new() -> Self {
            Live {
                stable: vec![Some("7:c:\\app.exe"), Some("7:c:\\app.exe"), Some("{GUID-1}")],
                session: vec![format!("{SESSION}0x10/7"), format!("{SESSION}0x20/7"), format!("{SESSION}0x30/1")],
            }
        }

        fn key(&self, i: usize) -> String {
            let holders = self.stable.iter().filter(|s| **s == self.stable[i]).count();
            order_key(self.stable[i], holders, self.session[i].clone())
        }

        /// The icons of a list in stored order, as `TrayHost::sorted` sorts them.
        fn sorted(&self, mut icons: Vec<usize>, list: &[String]) -> Vec<usize> {
            icons.sort_by_cached_key(|&i| rank(list, &self.key(i), self.stable[i]));
            icons
        }
    }

    #[test]
    fn two_windows_of_one_exe_with_one_uid_keep_their_own_order() {
        let live = Live::new();
        assert_ne!(live.key(0), live.key(1));
        assert_eq!(live.key(2), "{GUID-1}");
        // The stored bar from before the second window registered: the shared id once.
        let (mut bar, mut overflow) = (vec!["7:c:\\app.exe".to_owned(), "{GUID-1}".to_owned()], vec![]);
        let shown = live.sorted(vec![0, 1, 2], &bar);
        assert_eq!(shown, vec![0, 1, 2]);
        // Swap the two windows' icons.
        let (after, rest, promoted) = tray_drop::apply(&shown, &[], 1, Drop { area: Area::Bar, slot: 0 });
        assert_eq!(promoted, None);
        let keys = |v: &[usize]| v.iter().map(|&i| live.key(i)).collect::<Vec<_>>();
        tray_drop::merge(&mut bar, &mut overflow, keys(&after), keys(&rest));
        assert_eq!(live.sorted(vec![0, 1, 2], &bar), vec![1, 0, 2]);
        // Only ids that name one icon are stored, and none in both areas.
        let stored = tray_drop::persisted(&bar);
        assert_eq!(stored.iter().filter(|k| *k == "7:c:\\app.exe").count(), 1);
        assert!(tray_drop::persisted(&overflow).is_empty());
        assert!(!stored.iter().any(|k| k.starts_with(SESSION)));
    }

    #[test]
    fn a_unique_id_is_its_key_and_ranks_by_its_place() {
        assert_eq!(order_key(Some("{G}"), 1, "session:1".into()), "{G}");
        assert_eq!(order_key(None, 0, "session:1".into()), "session:1");
        let list = vec!["a".to_owned(), "session:1".to_owned(), "b".to_owned()];
        assert_eq!(rank(&list, "b", Some("b")), 2);
        assert_eq!(rank(&list, "session:1", Some("b")), 1);
        assert_eq!(rank(&list, "session:2", Some("a")), 0);
        assert_eq!(rank(&list, "session:2", None), usize::MAX);
    }
}
