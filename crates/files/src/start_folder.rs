#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartFolder {
    Home,
    ThisPc,
    Downloads,
}

impl StartFolder {
    pub fn from_launch_to(value: Option<u32>) -> Self {
        match value {
            Some(1) => Self::ThisPc,
            Some(3) => Self::Downloads,
            _ => Self::Home,
        }
    }

    /// Whether the window prepared on this folder takes a request (`wanted`: a starting folder, or
    /// none for a path). While it is still being prepared it only takes its own folder: it is
    /// ahead of any window that would start now.
    pub fn serves(self, prepared: bool, wanted: Option<Self>) -> bool {
        prepared || wanted == Some(self)
    }

    /// Resolving it can block: Downloads may be redirected to a slow or unreachable network
    /// share, so a live window resolves it off its own STA (Home and This PC are namespace roots).
    pub fn may_block(self) -> bool {
        self == Self::Downloads
    }

    /// The folder of a new tab (the + button, Ctrl+T): the one a new window opens on.
    pub fn for_new_tab(launch_to: Option<u32>) -> Self {
        Self::from_launch_to(launch_to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_to_follows_the_windows_folder_options_values() {
        assert_eq!(StartFolder::from_launch_to(Some(1)), StartFolder::ThisPc);
        assert_eq!(StartFolder::from_launch_to(Some(2)), StartFolder::Home);
        assert_eq!(StartFolder::from_launch_to(Some(3)), StartFolder::Downloads);
        assert_eq!(StartFolder::from_launch_to(None), StartFolder::Home);
        assert_eq!(StartFolder::from_launch_to(Some(99)), StartFolder::Home);
    }

    #[test]
    fn a_new_tab_opens_where_a_new_window_opens() {
        for value in [None, Some(1), Some(2), Some(3), Some(99)] {
            assert_eq!(StartFolder::for_new_tab(value), StartFolder::from_launch_to(value), "LaunchTo {value:?}");
        }
        assert_eq!(StartFolder::for_new_tab(Some(1)), StartFolder::ThisPc);
    }

    #[test]
    fn a_window_still_being_prepared_takes_its_own_folder_only() {
        let spare = StartFolder::ThisPc;
        assert!(spare.serves(false, Some(StartFolder::ThisPc)), "Win+E pressed early waits for the window on its way");
        assert!(!spare.serves(false, Some(StartFolder::Home)));
        assert!(!spare.serves(false, None), "a path cannot be told to a browser in its first navigation");
        assert!(spare.serves(true, None));
        assert!(spare.serves(true, Some(StartFolder::ThisPc)));
    }

    #[test]
    fn only_a_redirectable_folder_resolves_off_the_window_thread() {
        assert!(StartFolder::Downloads.may_block(), "Downloads resolved on the live window's STA");
        assert!(!StartFolder::ThisPc.may_block());
        assert!(!StartFolder::Home.may_block());
    }
}
