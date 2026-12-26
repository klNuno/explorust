//! A command typed in the address box (`cmd`, `notepad notes.txt`), which File Explorer runs in
//! the folder it shows.

/// The program and its arguments. Quotes hold a program whose path has spaces.
pub fn split(text: &str) -> (&str, &str) {
    let text = text.trim();
    if let Some(quoted) = text.strip_prefix('"') {
        let (program, rest) = quoted.split_once('"').unwrap_or((quoted, ""));
        return (program, rest.trim_start());
    }
    text.split_once(char::is_whitespace).map_or((text, ""), |(program, rest)| (program, rest.trim_start()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_a_program_and_its_arguments() {
        assert_eq!(split("cmd"), ("cmd", ""));
        assert_eq!(split("  notepad  my notes.txt "), ("notepad", "my notes.txt"));
        assert_eq!(split(r#""C:\Program Files\a b.exe" /x "1 2""#), (r"C:\Program Files\a b.exe", r#"/x "1 2""#));
        assert_eq!(split(r#""unclosed name"#), ("unclosed name", ""));
        assert_eq!(split(""), ("", ""));
    }
}
