//! A one-line text editor for the address and search boxes: caret, selection, the keys a
//! Windows text box answers. Drawing and the clipboard stay with the window.

use std::ops::Range;

#[derive(Default, Clone, Debug)]
pub struct LineEdit {
    text: Vec<char>,
    caret: usize,
    anchor: usize,
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn backspace_navigates(editing: bool, items_focused: bool) -> bool {
    !editing && items_focused
}

impl LineEdit {
    pub fn set(&mut self, s: &str) {
        self.text = s.chars().collect();
        self.select_all();
    }

    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The caret position in UTF-16 units, for the text layout.
    pub fn caret_utf16(&self) -> usize {
        self.utf16(self.caret)
    }

    pub fn selection_utf16(&self) -> Range<usize> {
        let selection = self.selection();
        self.utf16(selection.start)..self.utf16(selection.end)
    }

    pub fn selected_text(&self) -> String {
        self.text[self.selection()].iter().collect()
    }

    pub fn seek_utf16(&mut self, pos: usize, extend: bool) {
        let mut offset = 0;
        let mut index = 0;
        for ch in &self.text {
            offset += ch.len_utf16();
            if offset > pos {
                break;
            }
            index += 1;
        }
        self.move_to(index, extend);
    }

    fn utf16(&self, index: usize) -> usize {
        self.text[..index].iter().map(|c| c.len_utf16()).sum()
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn move_to(&mut self, index: usize, extend: bool) {
        self.caret = index;
        if !extend {
            self.anchor = index;
        }
    }

    fn remove_selection(&mut self) -> bool {
        let selection = self.selection();
        if selection.is_empty() {
            return false;
        }
        self.move_to(selection.start, false);
        self.text.drain(selection);
        true
    }

    pub fn insert(&mut self, s: &str) {
        self.remove_selection();
        for c in s.chars().filter(|c| !c.is_control()) {
            self.text.insert(self.caret, c);
            self.caret += 1;
        }
        self.anchor = self.caret;
    }

    pub fn backspace(&mut self) {
        if !self.remove_selection() && self.caret > 0 {
            self.move_to(self.caret - 1, false);
            self.text.remove(self.caret);
        }
    }

    pub fn delete(&mut self) {
        if !self.remove_selection() && self.caret < self.text.len() {
            self.text.remove(self.caret);
        }
    }

    pub fn left(&mut self) {
        self.left_with_selection(false);
    }

    pub fn right(&mut self) {
        self.right_with_selection(false);
    }

    pub fn left_with_selection(&mut self, extend: bool) {
        let selection = self.selection();
        let next = if !extend && !selection.is_empty() { selection.start } else { self.caret.saturating_sub(1) };
        self.move_to(next, extend);
    }

    pub fn right_with_selection(&mut self, extend: bool) {
        let selection = self.selection();
        let next = if !extend && !selection.is_empty() { selection.end } else { (self.caret + 1).min(self.text.len()) };
        self.move_to(next, extend);
    }

    pub fn home(&mut self) {
        self.edge(false, false);
    }

    pub fn end(&mut self) {
        self.edge(true, false);
    }

    pub fn edge(&mut self, end: bool, extend: bool) {
        self.move_to(if end { self.text.len() } else { 0 }, extend);
    }

    pub fn select_all(&mut self) {
        self.caret = self.text.len();
        self.anchor = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_and_shift_extend_a_partial_selection() {
        let mut e = LineEdit::default();
        e.set("a😀bc");
        e.seek_utf16(4, false);
        e.left_with_selection(true);
        e.left_with_selection(true);
        assert_eq!(e.caret_utf16(), 1);
        assert_eq!(e.selected_text(), "😀b");
        assert_eq!(e.selection_utf16(), 1..4);
        e.insert("z");
        assert_eq!(e.text(), "azc");
    }

    #[test]
    fn backspace_navigates_only_from_the_items_view() {
        assert!(backspace_navigates(false, true));
        assert!(!backspace_navigates(true, false));
        assert!(!backspace_navigates(true, true));
        assert!(!backspace_navigates(false, false));
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut e = LineEdit::default();
        e.set("C:\\Users");
        e.insert("D:");
        assert_eq!(e.text(), "D:");
        assert_eq!(e.caret_utf16(), 2);
    }

    #[test]
    fn caret_moves_and_edits() {
        let mut e = LineEdit::default();
        e.insert("abc");
        e.left();
        e.backspace();
        assert_eq!(e.text(), "ac");
        e.home();
        e.delete();
        assert_eq!(e.text(), "c");
        e.end();
        e.insert("é😀");
        assert_eq!(e.text(), "cé😀");
        assert_eq!(e.caret_utf16(), 4);
    }

    #[test]
    fn select_all_then_backspace_clears() {
        let mut e = LineEdit::default();
        e.insert("abc");
        e.select_all();
        e.backspace();
        assert!(e.is_empty());
        e.select_all();
        assert!(e.selection_utf16().is_empty());
    }

    #[test]
    fn left_on_a_selection_goes_home() {
        let mut e = LineEdit::default();
        e.set("abc");
        e.left();
        assert_eq!(e.caret_utf16(), 0);
        e.insert("x");
        assert_eq!(e.text(), "xabc");
    }
}
