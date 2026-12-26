//! What a tab's right-click menu closes.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Close {
    This,
    Others,
    Right,
}

/// The tabs to close, last first so that the indexes still to come stay true.
pub fn closing(what: Close, clicked: usize, count: usize) -> Vec<usize> {
    (0..count)
        .rev()
        .filter(|&i| match what {
            Close::This => i == clicked,
            Close::Others => i != clicked,
            Close::Right => i > clicked,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_command_closes_its_tabs_from_the_last_one() {
        assert_eq!(closing(Close::This, 1, 4), [1]);
        assert_eq!(closing(Close::Others, 1, 4), [3, 2, 0]);
        assert_eq!(closing(Close::Right, 1, 4), [3, 2]);
    }

    #[test]
    fn a_command_with_nothing_to_close_is_greyed() {
        assert!(closing(Close::Right, 3, 4).is_empty());
        assert!(closing(Close::Others, 0, 1).is_empty());
    }
}
