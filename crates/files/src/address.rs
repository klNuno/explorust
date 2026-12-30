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

fn starts_with_ignore_case(name: &str, prefix_lower: &str) -> bool {
    if name.is_ascii() && prefix_lower.is_ascii() {
        return name.len() >= prefix_lower.len()
            && name.as_bytes()[..prefix_lower.len()].eq_ignore_ascii_case(prefix_lower.as_bytes());
    }
    let mut name_chars = name.chars().flat_map(char::to_lowercase);
    for wanted in prefix_lower.chars() {
        if name_chars.next() != Some(wanted) {
            return false;
        }
    }
    true
}

fn cmp_ignore_case(a: &str, b: &str) -> std::cmp::Ordering {
    if a.is_ascii() && b.is_ascii() {
        for (&ab, &bb) in a.as_bytes().iter().zip(b.as_bytes().iter()) {
            let ord = ab.to_ascii_lowercase().cmp(&bb.to_ascii_lowercase());
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
        return a.len().cmp(&b.len());
    }
    a.chars().flat_map(char::to_lowercase).cmp(b.chars().flat_map(char::to_lowercase))
}

/// Keeps the alphabetically smallest `limit` completions among the first `scan_cap` matches,
/// stopping early when `cancelled()` turns true.
pub fn collect_suggestions(
    parent: &str,
    prefix: &str,
    limit: usize,
    scan_cap: usize,
    names: impl IntoIterator<Item = String>,
    mut cancelled: impl FnMut() -> bool,
) -> Option<Vec<String>> {
    if limit == 0 || scan_cap == 0 {
        return Some(Vec::new());
    }
    let prefix_lower = prefix.to_lowercase();
    let mut top: Vec<String> = Vec::with_capacity(limit);
    let mut matched = 0usize;
    for (seen, name) in names.into_iter().enumerate() {
        if seen & 63 == 0 && cancelled() {
            return None;
        }
        if !starts_with_ignore_case(&name, &prefix_lower) {
            continue;
        }
        matched += 1;
        if top.len() < limit {
            let pos = top.partition_point(|existing| cmp_ignore_case(existing, &name).is_le());
            top.insert(pos, name);
        } else if cmp_ignore_case(&name, &top[limit - 1]).is_lt() {
            let pos = top.partition_point(|existing| cmp_ignore_case(existing, &name).is_le());
            top.pop();
            top.insert(pos, name);
        }
        if matched >= scan_cap {
            break;
        }
    }
    if cancelled() {
        return None;
    }
    Some(top.into_iter().map(|name| format!("{parent}{name}")).collect())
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
    fn collect_suggestions_matches_full_lowercase_sort_and_bounds_scan() {
        let names: Vec<String> = vec![
            "zebra".into(), "Alpha".into(), "étoile".into(), "Élan".into(),
            "alpha2".into(), "beta".into(), "ALPHA1".into(), "delta".into(),
            "charlie".into(), "echo".into(), "foxtrot".into(), "golf".into(),
        ];
        let got = collect_suggestions(r"C:\", "", 8, 256, names.clone(), || false).unwrap();
        let mut expected: Vec<String> = names.into_iter().map(|name| format!(r"C:\{name}")).collect();
        expected.sort_by_key(|p| p.to_lowercase());
        expected.truncate(8);
        assert_eq!(got, expected);

        let filtered = collect_suggestions(r"C:\", "é", 8, 256, vec!["Élan".into(), "étoile".into(), "echo".into()], || false).unwrap();
        assert_eq!(filtered, vec![r"C:\Élan", r"C:\étoile"]);
    }

    #[test]
    fn collect_suggestions_stops_early_when_cancelled() {
        let pulled = std::cell::Cell::new(0usize);
        let names = (0..10_000).map(|i| {
            pulled.set(pulled.get() + 1);
            format!("item_{i:05}")
        });
        let result = collect_suggestions(r"C:\", "zzz", 8, 256, names, || pulled.get() >= 65);
        assert!(result.is_none());
        assert!(pulled.get() < 200, "cancellation pulled {} entries instead of stopping early", pulled.get());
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
