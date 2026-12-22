//! The clipboard page's entries: what a row shows and which rows a filter keeps.

use crate::table::fold;

/// The longest text a row can show.
const PREVIEW: usize = 240;
/// How much of an entry the filter looks at.
const SEARCHED: usize = 20_000;

/// An entry of Windows' history. No `Debug`: an entry must not reach a log by accident.
#[derive(Clone, PartialEq)]
pub struct Entry {
    /// Windows' id of the entry.
    pub id: String,
    pub body: Body,
}

#[derive(Clone, PartialEq)]
pub enum Body {
    Text { preview: String, folded: String },
    /// Premultiplied BGRA pixels.
    Image { width: u32, height: u32, pixels: Vec<u8> },
}

impl Entry {
    pub fn text(id: String, text: &str) -> Entry {
        let head: String = text.chars().take(SEARCHED).collect();
        Entry { id, body: Body::Text { preview: preview(&head), folded: fold(&head) } }
    }
}

/// The first words of `text` on one line: line breaks, tabs and runs of spaces become one space.
pub fn preview(text: &str) -> String {
    let mut out = String::new();
    for (n, c) in text.split_whitespace().flat_map(|w| [" ", w]).skip(1).flat_map(str::chars).enumerate() {
        if n == PREVIEW {
            break;
        }
        out.push(if c.is_control() { ' ' } else { c });
    }
    out
}

/// The entries a filter keeps, in order: all of them without one, else the texts that hold it.
pub fn filter(entries: &[Entry], query: &str) -> Vec<usize> {
    let query = fold(query.trim());
    let keep = |e: &Entry| match &e.body {
        _ if query.is_empty() => true,
        Body::Text { folded, .. } => folded.contains(&query),
        Body::Image { .. } => false,
    };
    (0..entries.len()).filter(|&i| keep(&entries[i])).collect()
}

/// `width` x `height` scaled down to fit a box, never up, never to nothing.
pub fn fit(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    let ratio = (f64::from(max_width) / f64::from(width.max(1))).min(f64::from(max_height) / f64::from(height.max(1))).min(1.0);
    let side = |v: u32| ((f64::from(v) * ratio).round() as u32).max(1);
    (side(width), side(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_shows_the_words_on_one_line() {
        assert_eq!(preview("  fn main() {\r\n\t\tlet a = 1;\r\n}"), "fn main() { let a = 1; }");
        assert_eq!(preview(&"é".repeat(5000)).chars().count(), PREVIEW);
        assert_eq!(preview(" \n "), "");
    }

    #[test]
    fn a_filter_keeps_the_texts_that_hold_it() {
        let image = Entry { id: "i".into(), body: Body::Image { width: 1, height: 1, pixels: vec![0; 4] } };
        let list = [Entry::text("a".into(), "Déjà vu"), image, Entry::text("b".into(), "other")];
        assert_eq!(filter(&list, ""), [0, 1, 2]);
        assert_eq!(filter(&list, "deja"), [0]);
        assert_eq!(filter(&list, "JÀ V"), [0]);
        assert!(filter(&list, "nothing").is_empty());
    }

    #[test]
    fn an_image_shrinks_to_its_box_and_keeps_its_shape() {
        assert_eq!(fit(4000, 1000, 400, 200), (400, 100));
        assert_eq!(fit(50, 20, 400, 200), (50, 20));
        assert_eq!(fit(10_000, 1, 100, 100), (100, 1));
    }
}
