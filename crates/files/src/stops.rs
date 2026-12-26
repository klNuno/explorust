//! The chrome's keyboard stops: Tab and F6 walk them in the order they are read, a ring marks the
//! one with the focus, Enter and Space press it.

use crate::layout::{self as L, Cmd, Hit};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub hit: Hit,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// The stops of a window `w` wide, the ones `enabled` refuses left out.
pub fn stops(w: f32, tabs: usize, active: usize, share: bool, enabled: impl Fn(Hit) -> bool) -> Vec<Stop> {
    let mut all = Vec::new();
    let mut add = |hit, left, top, width, height| {
        if enabled(hit) {
            all.push(Stop { hit, left, top, width, height });
        }
    };
    let strip = L::tab_strip(w, tabs, active);
    for (slot, i) in strip.visible.enumerate() {
        add(Hit::Tab(i), L::TAB_X + slot as f32 * strip.width, L::TAB_Y, strip.width - L::TAB_GAP, L::TABSTRIP_H - L::TAB_Y - 4.0);
    }
    add(Hit::NewTab, strip.plus - 15.0, L::TAB_CY - 12.0, 30.0, 24.0);
    for (hit, x) in [Hit::Back, Hit::Forward, Hit::Up, Hit::Refresh].into_iter().zip(L::NAV_BTN_CX) {
        add(hit, x - L::NAV_BTN_W / 2.0, L::BOX_TOP, L::NAV_BTN_W, L::BOX_H);
    }
    let search = L::search_left(w);
    add(Hit::Address, L::ADDR_X, L::BOX_TOP, search - 8.0 - L::ADDR_X, L::BOX_H);
    add(Hit::Search, search, L::BOX_TOP, w - L::RIGHT_PAD - search, L::BOX_H);
    let top = L::CMD_CY - L::CMD_H / 2.0;
    let mut labelled = L::CMD_LABELLED.into_iter().map(|(cmd, _, cx, _, _, l, r)| {
        let (_, l, r) = L::label_bounds(w, cmd, cx, l, r);
        (Hit::Cmd(cmd), l, r - l)
    });
    // `New` comes before the icon buttons, `Sort` and `View` after them.
    if let Some((hit, left, width)) = labelled.next() {
        add(hit, left, top, width, L::CMD_H);
    }
    for (cmd, _, cx) in L::command_icons(share) {
        add(Hit::Cmd(cmd), cx - L::CMD_BTN_W / 2.0, top, L::CMD_BTN_W, L::CMD_H);
    }
    for (hit, left, width) in labelled {
        add(hit, left, top, width, L::CMD_H);
    }
    add(Hit::Cmd(Cmd::More), L::command_more_x(w) - L::CMD_BTN_W / 2.0, top, L::CMD_BTN_W, L::CMD_H);
    let details = if L::compact_commands(w) { 40.0 } else { L::CMD_DETAILS.2 };
    add(Hit::Cmd(Cmd::Details), w - details, top, details - 8.0, L::CMD_H);
    all
}

/// The stop after (or before) `from`; the first (or last) one from outside; `None` past the ends.
pub fn next(stops: &[Stop], from: Option<Hit>, forward: bool) -> Option<Hit> {
    let at = from.and_then(|hit| stops.iter().position(|stop| stop.hit == hit));
    let to = match (at, forward) {
        (Some(at), true) => at + 1,
        (Some(at), false) => at.checked_sub(1)?,
        (None, true) => 0,
        (None, false) => stops.len().checked_sub(1)?,
    };
    stops.get(to).map(|stop| stop.hit)
}

/// `next` for the arrows, which stay on the row of `from`.
pub fn beside(stops: &[Stop], from: Hit, forward: bool) -> Option<Hit> {
    let row = |hit| stops.iter().find(|stop| stop.hit == hit).map(|stop| stop.top + stop.height / 2.0);
    let to = next(stops, Some(from), forward)?;
    (row(from) == row(to)).then_some(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 1100.0;

    #[test]
    fn a_stop_is_where_a_click_hits_the_same_control() {
        for share in [true, false] {
            for w in [W, 600.0] {
                for stop in stops(w, 3, 1, share, |_| true) {
                    let left_of_middle = stop.left + stop.width * 0.4;
                    let hit = L::hit(left_of_middle, stop.top + stop.height / 2.0, w, 3, 1, &[], share);
                    assert_eq!(hit, stop.hit, "width {w}, share {share}");
                }
            }
        }
    }

    #[test]
    fn tab_walks_the_rows_from_the_tabs_to_the_details_button() {
        let all = stops(W, 2, 0, true, |_| true);
        let mut at = None;
        let mut seen = Vec::new();
        while let Some(hit) = next(&all, at, true) {
            seen.push(hit);
            at = Some(hit);
        }
        assert_eq!(seen[..5], [Hit::Tab(0), Hit::Tab(1), Hit::NewTab, Hit::Back, Hit::Forward]);
        assert_eq!(seen[7..11], [Hit::Address, Hit::Search, Hit::Cmd(Cmd::New), Hit::Cmd(Cmd::Cut)]);
        assert_eq!(seen.last(), Some(&Hit::Cmd(Cmd::Details)));
        assert_eq!(next(&all, None, false), Some(Hit::Cmd(Cmd::Details)));
        assert_eq!(next(&all, Some(Hit::Tab(0)), false), None, "Shift+Tab on the first one leaves the chrome");
    }

    #[test]
    fn a_disabled_button_is_no_stop() {
        let all = stops(W, 1, 0, true, |hit| hit != Hit::Back && hit != Hit::Forward);
        assert_eq!(next(&all, Some(Hit::NewTab), true), Some(Hit::Up));
        assert_eq!(next(&all, Some(Hit::Back), true), Some(Hit::Tab(0)), "one that got disabled starts over");
    }

    #[test]
    fn arrows_stay_on_their_row() {
        let all = stops(W, 2, 0, true, |_| true);
        assert_eq!(beside(&all, Hit::Tab(0), true), Some(Hit::Tab(1)));
        assert_eq!(beside(&all, Hit::NewTab, true), None);
        assert_eq!(beside(&all, Hit::Back, false), None);
        assert_eq!(beside(&all, Hit::Cmd(Cmd::Sort), true), Some(Hit::Cmd(Cmd::View)));
    }
}
