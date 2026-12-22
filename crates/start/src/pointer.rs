//! The pointer can activate only the item it originally pressed.

pub(crate) fn completes<T: Eq>(pressed: Option<T>, released: Option<T>) -> bool {
    pressed.is_some() && pressed == released
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_a_result_under_the_pointer_cancels_the_click() {
        let row = |name: &str| (0, name.to_owned());
        assert!(!completes(Some(row("first")), Some(row("arrived"))));
        assert!(completes(Some(row("first")), Some(row("first"))));
        assert!(!completes(None, Some(row("first"))));
        assert!(!completes::<(i32, String)>(None, None));
    }
}
