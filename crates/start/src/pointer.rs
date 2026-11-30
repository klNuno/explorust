//! The pointer can activate only the item it originally pressed.

pub(crate) fn completes<T: Eq>(pressed: Option<T>, released: Option<T>) -> bool {
    pressed.is_some() && pressed == released
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recommendations::RecentKey;

    #[test]
    fn replacing_a_recent_under_the_pointer_cancels_the_click() {
        let doc = |name: &str| RecentKey {
            link: format!("{name}.lnk"),
            modified: 12,
        };
        let pressed = (0, doc("first"));
        assert!(!completes(Some(pressed.clone()), Some((0, doc("arrived")))));
        assert!(completes(Some(pressed.clone()), Some(pressed.clone())));
        assert!(!completes(None, Some(pressed)));
        assert!(!completes::<RecentKey>(None, None));
    }
}
