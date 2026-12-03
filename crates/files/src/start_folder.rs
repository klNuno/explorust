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
}
