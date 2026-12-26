//! A command typed in the address box (`cmd`, `notepad notes.txt`), which File Explorer runs in
//! the folder it shows.

/// The program and its arguments. Quotes hold a program whose path has spaces; without them an
/// absolute path is the longest one that is a file, or the whole text, never its first word alone.
pub fn split(text: &str, is_file: impl Fn(&str) -> bool) -> (&str, &str) {
    let text = text.trim();
    if let Some(quoted) = text.strip_prefix('"') {
        let (program, rest) = quoted.split_once('"').unwrap_or((quoted, ""));
        return (program, rest.trim_start());
    }
    if text.starts_with(r"\\") || text.get(1..3) == Some(r":\") {
        let ends = text.char_indices().filter(|(_, c)| c.is_whitespace()).map(|(i, _)| i);
        let end = ends.rev().find(|&end| !is_file(text) && is_file(text[..end].trim_end())).unwrap_or(text.len());
        return (text[..end].trim_end(), text[end..].trim_start());
    }
    text.split_once(char::is_whitespace).map_or((text, ""), |(program, rest)| (program, rest.trim_start()))
}

#[cfg(test)]
mod tests {
    fn split(text: &str) -> (&str, &str) {
        super::split(text, |path| [r"C:\Program Files\a b.exe", r"C:\Program.exe"].contains(&path))
    }

    #[test]
    fn a_path_with_spaces_is_never_cut_at_the_first_one() {
        assert_eq!(split(r"C:\Program Files\Missing"), (r"C:\Program Files\Missing", ""));
        assert_eq!(split(r"\\server\my share"), (r"\\server\my share", ""));
        assert_eq!(split(r"C:\Program Files\a b.exe"), (r"C:\Program Files\a b.exe", ""));
        assert_eq!(split(r"C:\Program Files\a b.exe  my notes.txt"), (r"C:\Program Files\a b.exe", "my notes.txt"));
        assert_eq!(split(r"C:\Program.exe /x"), (r"C:\Program.exe", "/x"));
    }

    #[test]
    fn a_command_is_a_program_and_its_arguments() {
        assert_eq!(split("cmd"), ("cmd", ""));
        assert_eq!(split("  notepad  my notes.txt "), ("notepad", "my notes.txt"));
        assert_eq!(split(r#""C:\Program Files\a b.exe" /x "1 2""#), (r"C:\Program Files\a b.exe", r#"/x "1 2""#));
        assert_eq!(split(r#""unclosed name"#), ("unclosed name", ""));
        assert_eq!(split(""), ("", ""));
    }
}
