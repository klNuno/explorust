//! All apps list geometry and letter navigation.

use crate::layout::{self as L, Hit};
use crate::model::Line;

pub(crate) fn line_boxes(lines: &[Line]) -> impl Iterator<Item = (f32, f32, usize)> + '_ {
    lines.iter().enumerate().scan(0.0, |top, (i, line)| {
        let h = if matches!(line, Line::Letter(_)) { L::LETTER_H } else { L::ROW_H };
        let bounds = (*top, h, i);
        *top += h;
        Some(bounds)
    })
}

pub(crate) fn list_hit(lines: &[Line], list: L::Rect, scroll: f32, x: f32, y: f32) -> Hit {
    if !list.contains(x, y) {
        return Hit::None;
    }
    let y = y - list.y + scroll;
    line_boxes(lines).find(|&(top, h, _)| y >= top && y < top + h).map_or(Hit::None, |(_, _, i)| {
        match lines[i] {
            Line::App(_) => Hit::Row(i),
            Line::Letter(letter) => Hit::Letter(letter),
        }
    })
}

pub(crate) const COLS: usize = 7;
const ROW_STEP: f32 = 56.0;

/// The Latin alphabet and any other headings present in the current list.
pub(crate) fn letters(lines: &[Line]) -> Vec<(char, bool)> {
    let mut letters: Vec<_> = std::iter::once('#').chain('A'..='Z').map(|c| (c, false)).collect();
    for line in lines {
        if let Line::Letter(letter) = *line {
            if let Some((_, enabled)) = letters.iter_mut().find(|(c, _)| *c == letter) {
                *enabled = true;
            } else {
                letters.push((letter, true));
            }
        }
    }
    letters
}

pub(crate) fn cell(i: usize) -> L::Rect {
    L::Rect::new(60.0 + (i % COLS) as f32 * 76.0, 12.0 + (i / COLS) as f32 * ROW_STEP, 64.0, 48.0)
}

pub(crate) fn picker_height(count: usize) -> f32 {
    16.0 + count.div_ceil(COLS) as f32 * ROW_STEP
}

pub(crate) fn group(lines: &[Line], letter: char) -> Option<(f32, usize)> {
    line_boxes(lines).find_map(|(top, _, i)| {
        (lines[i] == Line::Letter(letter)).then_some((top, i))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_a_heading_in_the_scrolled_list() {
        let lines = [Line::Letter('A'), Line::App(0), Line::Letter('B'), Line::App(1)];
        let scroll = L::LETTER_H + L::ROW_H;
        assert_eq!(list_hit(&lines, L::LIST, scroll, L::LIST_X + 4.0, L::LIST.y + 20.0), Hit::Letter('B'));
        assert_eq!(list_hit(&lines, L::LIST, scroll, L::LIST_X + 4.0, L::LIST.y + L::LETTER_H + 2.0), Hit::Row(3));
        assert_eq!(list_hit(&lines, L::LIST, scroll, L::LIST_X + 4.0, L::LIST.y - 1.0), Hit::None);
    }

    #[test]
    fn picker_disables_missing_groups_and_finds_existing_ones() {
        let lines = [Line::Letter('A'), Line::App(0), Line::Letter('É'), Line::App(1)];
        let letters = letters(&lines);
        assert!(letters.contains(&('A', true)));
        assert!(letters.contains(&('B', false)));
        assert!(letters.contains(&('É', true)));
        assert_eq!(group(&lines, 'É'), Some((L::LETTER_H + L::ROW_H, 2)));
        assert_eq!(group(&lines, 'B'), None);
    }
}
