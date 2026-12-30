//! The little JSON the update writes.

/// `text` as a JSON string, quotes included.
pub fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::quote;

    #[test]
    fn what_is_written_stays_on_one_line_and_inside_its_quotes() {
        assert_eq!(quote("a\"b\\c\nd\r\u{e9}"), "\"a\\\"b\\\\c\\nd\\u000d\u{e9}\"");
    }
}
