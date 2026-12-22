//! The list of every app: a letter in the gutter with its apps in two columns beside it, and the
//! letter picker. Boxes are relative to the list's content, before scrolling.

use crate::layout::{CONTENT_W, Hit, ROW_H, Rect};
use crate::model::Line;
use crate::paging::Step;

const COLS: usize = 2;
/// The letters' gutter, on the left of the apps.
const GUTTER: f32 = 48.0;
const COL_GAP: f32 = 8.0;
pub(crate) const COL_W: f32 = (CONTENT_W - GUTTER - COL_GAP) / COLS as f32;
const GROUP_GAP: f32 = 6.0;

/// The box of every line, in order. A letter starts its group, on the first row of its apps.
pub(crate) fn boxes(lines: &[Line]) -> Vec<Rect> {
    let mut out = Vec::with_capacity(lines.len());
    let (mut top, mut apps) = (0.0, 0);
    for line in lines {
        match line {
            Line::Letter(_) => {
                if !out.is_empty() {
                    top += apps_height(apps) + GROUP_GAP;
                }
                apps = 0;
                out.push(Rect::new(0.0, top, GUTTER, ROW_H));
            }
            Line::App(_) => {
                let (col, row) = (apps % COLS, apps / COLS);
                out.push(Rect::new(GUTTER + col as f32 * (COL_W + COL_GAP), top + row as f32 * ROW_H, COL_W, ROW_H));
                apps += 1;
            }
        }
    }
    out
}

fn apps_height(apps: usize) -> f32 {
    apps.div_ceil(COLS) as f32 * ROW_H
}

pub(crate) fn list_height(lines: &[Line]) -> f32 {
    boxes(lines).last().map_or(0.0, Rect::bottom)
}

/// What is at a point of the list's content.
pub(crate) fn hit(lines: &[Line], x: f32, y: f32) -> Hit {
    boxes(lines).iter().position(|b| b.contains(x, y)).map_or(Hit::None, |i| match lines[i] {
        Line::App(_) => Hit::Row(i),
        Line::Letter(letter) => Hit::Letter(letter),
    })
}

pub(crate) fn first_app(lines: &[Line]) -> Option<usize> {
    lines.iter().position(|l| matches!(l, Line::App(_)))
}

/// The arrow keys (dx, dy in -1..1) from the app on line `i`: along the rows, letters skipped, and
/// up or down in its column, or to the row's last app where the column is empty.
pub(crate) fn step(lines: &[Line], i: usize, dx: isize, dy: isize) -> Step {
    let boxes = boxes(lines);
    let Some(from) = boxes.get(i).copied() else { return first_app(lines).map_or(Step::Field, Step::To) };
    let apps = || (0..lines.len()).filter(|&k| matches!(lines[k], Line::App(_)));
    if dx < 0 && from.x <= GUTTER {
        return Step::Rail;
    }
    if dx != 0 {
        let next = if dx > 0 { apps().find(|&k| k > i) } else { apps().rev().find(|&k| k < i) };
        return next.map_or(Step::Stay, Step::To);
    }
    let row = if dy > 0 {
        apps().map(|k| boxes[k].y).find(|&y| y > from.y)
    } else {
        apps().rev().map(|k| boxes[k].y).find(|&y| y < from.y)
    };
    let Some(row) = row else { return if dy < 0 { Step::Field } else { Step::Stay } };
    let reached = apps().filter(|&k| boxes[k].y == row && boxes[k].x <= from.x).last();
    reached.map_or(Step::Stay, Step::To)
}

pub(crate) const PICKER_COLS: usize = 7;
const PICKER_STEP: f32 = 88.0;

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

/// The box of letter `i` in the picker.
pub(crate) fn cell(i: usize) -> Rect {
    let (col, row) = (i % PICKER_COLS, i / PICKER_COLS);
    Rect::new(col as f32 * PICKER_STEP, row as f32 * PICKER_STEP, PICKER_STEP - 4.0, PICKER_STEP - 4.0)
}

pub(crate) fn picker_height(count: usize) -> f32 {
    count.checked_sub(1).map_or(0.0, |last| cell(last).bottom())
}

/// The top of a letter's group and the line of the letter.
pub(crate) fn group(lines: &[Line], letter: char) -> Option<(f32, usize)> {
    let i = lines.iter().position(|l| *l == Line::Letter(letter))?;
    Some((boxes(lines)[i].y, i))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A: one app; B: three apps; C: two apps.
    fn list() -> Vec<Line> {
        use Line::*;
        vec![Letter('A'), App(0), Letter('B'), App(1), App(2), App(3), Letter('C'), App(4), App(5)]
    }

    #[test]
    fn groups_are_two_columns_beside_their_letter() {
        let b = boxes(&list());
        assert_eq!(b[0].y, b[1].y, "the letter is on its apps' first row");
        assert_eq!((b[3].y, b[5].y), (b[4].y, b[4].y + ROW_H));
        assert_eq!(b[4].right(), CONTENT_W);
        assert!(b[3].right() < b[4].x);
        assert_eq!(b[2].y, ROW_H + GROUP_GAP);
        assert_eq!(b[6].y, 3.0 * ROW_H + 2.0 * GROUP_GAP);
        assert_eq!(list_height(&list()), 4.0 * ROW_H + 2.0 * GROUP_GAP);
        assert_eq!(list_height(&[]), 0.0);
    }

    #[test]
    fn a_click_finds_apps_letters_and_the_space_between() {
        let lines = list();
        let b = boxes(&lines);
        assert_eq!(hit(&lines, b[4].x + 4.0, b[4].y + 4.0), Hit::Row(4));
        assert_eq!(hit(&lines, 10.0, b[6].y + 4.0), Hit::Letter('C'));
        assert_eq!(hit(&lines, b[4].x + 4.0, b[1].y + 4.0), Hit::None, "A has one app");
        assert_eq!(hit(&lines, b[1].x, b[1].bottom() + 1.0), Hit::None);
    }

    #[test]
    fn arrows_keep_their_column_where_they_can() {
        let lines = list();
        let go = |i, dx, dy| step(&lines, i, dx, dy);
        assert_eq!(go(1, 0, 1), Step::To(3));
        assert_eq!(go(3, 0, 1), Step::To(5));
        assert_eq!(go(4, 0, 1), Step::To(5), "no second column on that row");
        assert_eq!(go(5, 0, 1), Step::To(7));
        assert_eq!(go(8, 0, -1), Step::To(5));
        assert_eq!(go(8, 0, 1), Step::Stay);
        assert_eq!(go(1, 0, -1), Step::Field);
        assert_eq!(go(3, 1, 0), Step::To(4));
        assert_eq!(go(5, 1, 0), Step::To(7), "the letter is skipped");
        assert_eq!(go(8, 1, 0), Step::Stay);
        assert_eq!(go(4, -1, 0), Step::To(3));
        assert_eq!(go(3, -1, 0), Step::Rail);
        assert_eq!(step(&[], 3, 0, 1), Step::Field);
    }

    #[test]
    fn picker_disables_missing_groups_and_finds_existing_ones() {
        let lines = [Line::Letter('A'), Line::App(0), Line::Letter('É'), Line::App(1)];
        let letters = letters(&lines);
        assert!(letters.contains(&('A', true)));
        assert!(letters.contains(&('B', false)));
        assert!(letters.contains(&('É', true)));
        assert_eq!(group(&lines, 'É'), Some((ROW_H + GROUP_GAP, 2)));
        assert_eq!(group(&lines, 'B'), None);
        assert_eq!(cell(PICKER_COLS - 1).right(), CONTENT_W);
        assert_eq!(picker_height(letters.len()), cell(letters.len() - 1).bottom());
    }
}
