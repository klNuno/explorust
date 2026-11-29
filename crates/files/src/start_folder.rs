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
}
