//! Something dragged over the bar: what it is held on acts once, after the hover time.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Over {
    #[default]
    Nothing,
    /// A button of the bar: its window comes forward, or its thumbnails open when it has several.
    Button(usize),
    /// A thumbnail: its window comes forward.
    Thumbnail(usize),
    /// The Show desktop corner.
    Desktop,
}

#[derive(Default)]
pub struct Hold {
    over: Over,
    since: u64,
    acted: bool,
}

impl Hold {
    /// The pointer is over `over` at `now`. Returns it once, when it has been held there for
    /// `delay` (both in ms).
    pub fn rest(&mut self, over: Over, now: u64, delay: u64) -> Option<Over> {
        if over != self.over {
            *self = Hold { over, since: now, acted: false };
            return None;
        }
        if self.acted || over == Over::Nothing || now.saturating_sub(self.since) < delay {
            return None;
        }
        self.acted = true;
        Some(over)
    }
}

/// A program dragged alone can be pinned: `path` is the file, or what the shortcut leads to.
pub fn pinnable(path: &str) -> bool {
    path.get(path.len().saturating_sub(4)..).is_some_and(|end| end.eq_ignore_ascii_case(".exe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_acts_once_after_the_hover_time() {
        let mut hold = Hold::default();
        assert_eq!(hold.rest(Over::Button(2), 1000, 400), None);
        assert_eq!(hold.rest(Over::Button(2), 1399, 400), None);
        assert_eq!(hold.rest(Over::Button(2), 1400, 400), Some(Over::Button(2)));
        assert_eq!(hold.rest(Over::Button(2), 3000, 400), None);
    }

    #[test]
    fn another_button_or_a_way_out_starts_the_time_again() {
        let mut hold = Hold::default();
        hold.rest(Over::Button(2), 0, 400);
        assert_eq!(hold.rest(Over::Button(3), 390, 400), None);
        assert_eq!(hold.rest(Over::Button(3), 500, 400), None);
        assert_eq!(hold.rest(Over::Nothing, 600, 400), None);
        assert_eq!(hold.rest(Over::Nothing, 5000, 400), None);
        assert_eq!(hold.rest(Over::Button(3), 5001, 400), None);
        assert_eq!(hold.rest(Over::Button(3), 5401, 400), Some(Over::Button(3)));
    }

    #[test]
    fn only_a_program_is_pinned() {
        assert!(pinnable(r"C:\Program Files\VLC\vlc.EXE"));
        assert!(!pinnable(r"C:\notes.txt"));
        assert!(!pinnable("é"));
    }
}
