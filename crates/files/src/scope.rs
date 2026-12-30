//! A search result must be a descendant of its scope. A sibling with the same prefix is outside.

#[inline]
fn is_sep_byte(b: u8) -> bool {
    b == b'\\' || b == b'/'
}

#[inline]
fn norm_sep_char(c: char) -> char {
    if c == '/' { '\\' } else { c }
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn contains(folder: &str, path: &str) -> bool {
    if folder.is_ascii() && path.is_ascii() {
        let fb = folder.as_bytes();
        let pb = path.as_bytes();
        let has_sep = fb.last().is_some_and(|&b| is_sep_byte(b));
        let min_len = fb.len() + usize::from(!has_sep) + 1;
        if pb.len() < min_len {
            return false;
        }
        for (&a, &b) in fb.iter().zip(pb.iter()) {
            if !a.eq_ignore_ascii_case(&b) && !(is_sep_byte(a) && is_sep_byte(b)) {
                return false;
            }
        }
        return has_sep || is_sep_byte(pb[fb.len()]);
    }
    let has_sep = folder.ends_with(['\\', '/']);
    let mut fi = folder.chars().map(norm_sep_char).flat_map(char::to_lowercase);
    let mut pi = path.chars().map(norm_sep_char).flat_map(char::to_lowercase);
    for fc in &mut fi {
        if pi.next() != Some(fc) {
            return false;
        }
    }
    if !has_sep && pi.next() != Some('\\') {
        return false;
    }
    pi.next().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_contains(folder: &str, path: &str) -> bool {
        let key = |s: &str| s.replace('/', "\\").to_lowercase();
        let mut folder = key(folder);
        if !folder.ends_with('\\') {
            folder.push('\\');
        }
        key(path).strip_prefix(&folder).is_some_and(|rest| !rest.is_empty())
    }

    #[test]
    fn matches_descendants_only() {
        assert!(contains(r"C:\Documents", r"c:\documents\sub\portrait.jpg"));
        assert!(contains(r"C:\", r"C:\portrait.jpg"));
        assert!(!contains(r"C:\Documents", r"C:\Documents-old\portrait.jpg"));
        assert!(!contains(r"C:\Documents", r"C:\Documents"));
        assert!(!contains(r"C:\Documents", r"C:\Documents\"));
        assert!(!contains(r"C:\", r"C:\"));
        assert!(!contains(r"C:\Documents", r"N:\Documents\portrait.jpg"));
        assert!(contains(r"C:/Documents", r"c:\documents/sub/a.txt"));
        assert!(contains(r"C:\Documents\", r"C:\Documents\a.txt"));
        assert!(contains(r"C:\Été", r"c:\été\photo.jpg"));
        assert!(!contains(r"C:\Été", r"c:\été-2\photo.jpg"));
        assert!(contains("C:\\\u{0130}stanbul", "c:\\i\u{0307}stanbul\\map.png"));
    }

    #[test]
    fn agrees_with_reference_on_edge_cases() {
        let cases = [
            ("", ""),
            ("", r"\a"),
            (r"C:\", r"C:\"),
            (r"C:\", r"C:\a"),
            (r"C:/", r"c:\a"),
            (r"C:\a", r"C:\a"),
            (r"C:\a", r"C:\a\"),
            (r"C:\a", r"C:\a\b"),
            (r"C:\a\", r"C:\a\b"),
            (r"C:\a", r"C:\ab\c"),
            (r"C:\Café", r"c:\café\menu.pdf"),
            (r"C:\Café", r"c:\café\"),
            (r"C:\Café\", r"c:\café\menu.pdf"),
            (r"C:\Users\Me", r"C:\Users\Me\Été\1.jpg"),
        ];
        for (folder, path) in cases {
            assert_eq!(contains(folder, path), reference_contains(folder, path), "({folder:?}, {path:?})");
        }
    }
}
