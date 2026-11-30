//! Path completion and the typed locations shown by F4.

pub const HISTORY_LIMIT: usize = 25;

pub fn completion_query(text: &str) -> Option<(&str, &str)> {
    let text = text.trim().trim_matches('"');
    let sep = |c| c == '\\' || c == '/';
    let end = text.rfind(sep)? + 1;
    let (parent, prefix) = text.split_at(end);
    if matches!(parent.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic()) {
        return Some((parent, prefix));
    }
    if parent.starts_with(r"\\") && parent[2..].split(sep).filter(|part| !part.is_empty()).count() >= 2 {
        return Some((parent, prefix));
    }
    None
}

pub fn remember(history: &mut Vec<String>, path: String) {
    let key = path.to_lowercase().replace('/', "\\");
    history.retain(|entry| entry.to_lowercase().replace('/', "\\") != key);
    history.insert(0, path);
    history.truncate(HISTORY_LIMIT);
}

pub struct TypedAddress {
    pub request: usize,
    pub text: String,
}

pub struct AddressNavigation<T> {
    pub folder: T,
    pub typed: TypedAddress,
}

impl<T> AddressNavigation<T> {
    pub fn completed(
        pending: &mut Option<Self>,
        folder: &T,
        same_folder: impl FnOnce(&T, &T) -> bool,
    ) -> Option<TypedAddress> {
        pending.take().filter(|nav| same_folder(&nav.folder, folder)).map(|nav| nav.typed)
    }
}

impl TypedAddress {
    pub fn accepted(self, request: usize) -> Option<String> {
        (self.request == request).then_some(self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_split_windows_path_into_directory_and_prefix() {
        assert_eq!(completion_query(r"C:\Win"), Some(("C:\\", "Win")));
        assert_eq!(completion_query("C:/Windows/"), Some(("C:/Windows/", "")));
        assert_eq!(completion_query(r"\\host\share\Doc"), Some((r"\\host\share\", "Doc")));
        assert_eq!(completion_query(r"\\host\share"), None);
        assert_eq!(completion_query(r"shell:Downloads"), None);
    }

    #[test]
    fn typed_locations_are_recent_unique_and_bounded() {
        let mut history: Vec<_> = (0..HISTORY_LIMIT).map(|i| format!(r"C:\Folder{i}")).collect();
        remember(&mut history, r"c:\folder2".into());
        assert_eq!(history[0], r"c:\folder2");
        assert_eq!(history.len(), HISTORY_LIMIT);
        assert!(!history.iter().any(|path| path == r"C:\Folder2"));
        remember(&mut history, r"C:\New".into());
        assert_eq!(history[0], r"C:\New");
        assert_eq!(history.len(), HISTORY_LIMIT);
    }

    #[test]
    fn only_a_matching_current_folder_completion_enters_typed_history() {
        let navigation = || Some(AddressNavigation {
            folder: 3,
            typed: TypedAddress { request: 7, text: "typed folder".into() },
        });
        let mut pending = navigation();
        assert!(AddressNavigation::completed(&mut pending, &9, PartialEq::eq).is_none());
        assert!(pending.is_none());

        pending = navigation();
        let stale = AddressNavigation::completed(&mut pending, &3, PartialEq::eq).unwrap();
        assert_eq!(stale.accepted(8), None);
        assert!(AddressNavigation::completed(&mut pending, &3, PartialEq::eq).is_none());

        pending = navigation();
        let current = AddressNavigation::completed(&mut pending, &3, PartialEq::eq).unwrap();
        assert_eq!(current.accepted(7).as_deref(), Some("typed folder"));
    }
}
