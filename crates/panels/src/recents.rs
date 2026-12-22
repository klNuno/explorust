//! The last emojis picked, newest first, one per line in `emoji-recents.txt`.

/// Three rows of the grid.
pub const MAX: usize = 24;

/// `list` after `text` was picked.
pub fn push(list: &mut Vec<String>, text: &str) {
    list.retain(|t| t != text);
    list.insert(0, text.to_string());
    list.truncate(MAX);
}

/// Reads the file's text back; a line no table could have written is dropped.
pub fn parse(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim) {
        if !line.is_empty() && line.chars().count() <= 40 && !out.iter().any(|t| t == line) {
            out.push(line.to_string());
        }
    }
    out.truncate(MAX);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pick_goes_first_once() {
        let mut list = parse("😀\n🍕\n");
        push(&mut list, "🍕");
        push(&mut list, "🎉");
        assert_eq!(list, ["🎉", "🍕", "😀"]);
    }

    #[test]
    fn the_list_is_bounded_and_a_broken_file_is_survived() {
        let mut list = Vec::new();
        for i in 0..100 {
            push(&mut list, &i.to_string());
        }
        assert_eq!((list.len(), list[0].as_str()), (MAX, "99"));
        assert_eq!(parse(&format!("\r\n😀\r\n😀\r\n{}\n", "x".repeat(500))), ["😀"]);
    }
}
