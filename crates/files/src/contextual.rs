//! The command bar's buttons that come with what is on screen: the Recycle Bin's, a picture's, an
//! archive's, a disc image's.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extra {
    EmptyBin,
    RestoreAll,
    RestoreSelected,
    SetBackground,
    RotateLeft,
    RotateRight,
    ExtractAll,
    Mount,
    Burn,
}

impl Extra {
    pub fn glyph(self) -> char {
        match self {
            Extra::EmptyBin => '\u{E74D}',
            Extra::RestoreAll | Extra::RestoreSelected => '\u{E845}',
            Extra::SetBackground => '\u{E771}',
            Extra::RotateLeft => '\u{E80C}',
            Extra::RotateRight => '\u{E7AD}',
            Extra::ExtractAll => '\u{F012}',
            Extra::Mount => '\u{E958}',
            Extra::Burn => '\u{E93C}',
        }
    }

    /// The shell verb that does it, on the selected items or on all of them.
    pub fn verb(self) -> &'static str {
        match self {
            Extra::EmptyBin => "empty",
            Extra::RestoreAll | Extra::RestoreSelected => "undelete",
            Extra::SetBackground => "setdesktopwallpaper",
            Extra::RotateLeft => "rotate270",
            Extra::RotateRight => "rotate90",
            Extra::ExtractAll => "extract",
            Extra::Mount => "mount",
            Extra::Burn => "burn",
        }
    }
}

const PICTURES: [&str; 11] = ["bmp", "dib", "gif", "heic", "jfif", "jpe", "jpeg", "jpg", "png", "tif", "tiff"];
const ARCHIVES: [&str; 11] = ["7z", "bz2", "gz", "rar", "tar", "tbz2", "tgz", "txz", "tzst", "xz", "zip"];
const DISCS: [&str; 2] = ["img", "iso"];

fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default()
}

/// The buttons for a folder (`path` when it has one) and the names of its selected files. A
/// selected folder is given an empty name.
pub fn extras(recycle_bin: bool, path: Option<&str>, selected: &[String]) -> Vec<Extra> {
    if recycle_bin {
        return vec![Extra::EmptyBin, if selected.is_empty() { Extra::RestoreAll } else { Extra::RestoreSelected }];
    }
    let every = |known: &[&str]| !selected.is_empty() && selected.iter().all(|name| known.contains(&extension(name).as_str()));
    if every(&PICTURES) {
        return vec![Extra::SetBackground, Extra::RotateLeft, Extra::RotateRight];
    }
    let archive_open = selected.is_empty() && path.is_some_and(|path| ARCHIVES.contains(&extension(path).as_str()));
    if archive_open || selected.len() == 1 && every(&ARCHIVES) {
        return vec![Extra::ExtractAll];
    }
    if selected.len() == 1 && every(&DISCS) {
        return vec![Extra::Mount, Extra::Burn];
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn the_recycle_bin_restores_the_selection_or_everything() {
        assert_eq!(extras(true, None, &[]), [Extra::EmptyBin, Extra::RestoreAll]);
        assert_eq!(extras(true, None, &names(&["a.png"])), [Extra::EmptyBin, Extra::RestoreSelected]);
    }

    #[test]
    fn a_selection_brings_buttons_only_when_every_file_takes_them() {
        assert_eq!(extras(false, None, &names(&["a.PNG", "b.jpg"])).len(), 3);
        assert_eq!(extras(false, None, &names(&["a.png", "b.txt"])), []);
        assert_eq!(extras(false, None, &names(&["a.zip"])), [Extra::ExtractAll]);
        assert_eq!(extras(false, None, &names(&["a.zip", "b.zip"])), []);
        assert_eq!(extras(false, None, &names(&["system.iso"])), [Extra::Mount, Extra::Burn]);
        assert_eq!(extras(false, None, &names(&["", "a.png"])), []);
    }

    #[test]
    fn an_open_archive_extracts_itself() {
        assert_eq!(extras(false, Some(r"C:\a\b.zip"), &[]), [Extra::ExtractAll]);
        assert_eq!(extras(false, Some(r"C:\a.b\c"), &[]), []);
    }
}
