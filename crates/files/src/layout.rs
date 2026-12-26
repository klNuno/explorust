//! Geometry and hit targets of our chrome at 100% scale.

use crate::contextual::Extra;

pub const TABSTRIP_H: f32 = 44.0;
pub const NAVBAR_BOTTOM: f32 = 92.0;
pub const CMDBAR_BOTTOM: f32 = 139.0;
/// Height of the chrome, the command bar's bottom line included.
pub const CHROME_H: f32 = CMDBAR_BOTTOM + 1.0;

/// The bottom of the chrome canvas in DIPs at `scale`: its pixel height is rounded up, so the
/// command bar's fill reaches its last row (under the divider) at a fractional scale too.
pub fn chrome_bottom(scale: f32) -> f32 {
    if scale <= 0.0 {
        return CHROME_H;
    }
    (CHROME_H * scale).ceil() / scale
}

pub const TAB_X: f32 = 12.0;
pub const TAB_Y: f32 = 8.0;
pub const TAB_W: f32 = 212.0;
pub const TAB_MIN_W: f32 = 108.0;
pub const TAB_RADIUS: f32 = 7.0;
pub const TAB_GAP: f32 = 4.0;
pub const TAB_CY: f32 = 24.0;
pub const TAB_ICON_DX: f32 = 8.0;
pub const TAB_TEXT_DX: f32 = 34.0;
pub const TAB_CLOSE_FROM_RIGHT: f32 = 17.5;
pub const NEW_TAB_DX: f32 = 22.0;
/// Caption buttons, width and centers from the right edge: minimize, maximize, close.
pub const CAPTION_W: f32 = 46.0;
pub const CAPTION_CX: [f32; 3] = [115.0, 69.0, 23.0];
pub const CAPTION_CY: f32 = 20.0;

pub const NAV_BTN_CX: [f32; 4] = [28.0, 68.0, 108.0, 148.0];
pub const NAV_BTN_W: f32 = 36.0;
pub const NAV_CY: f32 = 68.0;
pub const BOX_TOP: f32 = 52.0;
pub const BOX_H: f32 = 32.0;
pub const BOX_RADIUS: f32 = 6.0;
pub const ADDR_X: f32 = 176.0;
pub const ADDR_ICON_CX: f32 = 194.0;
pub const CRUMB_FIRST_CHEVRON_CX: f32 = 218.0;
pub const CRUMB_GAP: f32 = 17.0;
pub const RIGHT_PAD: f32 = 12.0;
pub const SEARCH_TEXT_PAD: f32 = 15.0;
pub const SEARCH_GLYPH_FROM_RIGHT: f32 = 32.0;

pub const CMD_CY: f32 = 116.0;
pub const CMD_SEPS: [f32; 2] = [115.0, 358.0];
pub const CMD_BTN_W: f32 = 34.0;
pub const CMD_H: f32 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    New,
    Cut,
    Copy,
    Paste,
    Rename,
    Share,
    Delete,
    Sort,
    View,
    More,
    Details,
    /// A button that comes with the folder or the selection.
    Extra(Extra),
}

/// Icon buttons of the command bar: command, glyph, center x.
pub const CMD_ICONS: [(Cmd, char, f32); 6] = [
    (Cmd::Cut, '\u{E8C6}', 140.0),
    (Cmd::Copy, '\u{E8C8}', 178.0),
    (Cmd::Paste, '\u{E77F}', 216.0),
    (Cmd::Rename, '\u{E8AC}', 254.0),
    (Cmd::Share, '\u{E72D}', 292.0),
    (Cmd::Delete, '\u{E74D}', 330.0),
];

pub fn command_icons(share: bool) -> impl Iterator<Item = (Cmd, char, f32)> {
    CMD_ICONS.into_iter().filter_map(move |(cmd, glyph, x)| {
        if !share && cmd == Cmd::Share {
            return None;
        }
        let x = if !share && cmd == Cmd::Delete { x - 38.0 } else { x };
        Some((cmd, glyph, x))
    })
}
/// Labelled buttons: command, glyph, glyph cx, label x, chevron cx, left, right.
pub const CMD_LABELLED: [(Cmd, char, f32, f32, f32, f32, f32); 3] = [
    (Cmd::New, '\u{E8F4}', 27.0, 44.0, 94.0, 10.0, 107.0),
    (Cmd::Sort, '\u{E8CB}', 379.0, 396.0, 428.0, 362.0, 441.0),
    (Cmd::View, '\u{E8FD}', 460.0, 477.0, 526.0, 443.0, 538.0),
];
pub const CMD_MORE_CX: f32 = 560.0;
/// Details pane toggle, from the right edge: glyph cx, label x, left edge.
pub const CMD_DETAILS: (f32, f32, f32) = (77.0, 61.0, 95.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    None,
    Caption,
    Min,
    Max,
    Close,
    Tab(usize),
    TabClose(usize),
    NewTab,
    TabsBack,
    TabsForward,
    Back,
    Forward,
    Up,
    Refresh,
    /// The address box outside any crumb: edit mode.
    Address,
    Crumb(usize),
    CrumbChildren(usize),
    CrumbAncestors(usize),
    Search,
    Cmd(Cmd),
}

#[derive(Clone, Copy)]
pub struct HitSpan {
    pub left: f32,
    pub right: f32,
    pub hit: Hit,
}

pub fn breadcrumb_targets(widths: &[f32], right: f32) -> Vec<HitSpan> {
    let first = first_fitting(widths, CRUMB_GAP, right - CRUMB_FIRST_CHEVRON_CX - 10.0);
    let mut targets = Vec::new();
    let mut x = CRUMB_FIRST_CHEVRON_CX - CRUMB_GAP * 0.5;
    if first > 0 {
        targets.push(HitSpan { left: x, right: x + CRUMB_GAP, hit: Hit::CrumbAncestors(first) });
        x += CRUMB_GAP;
    }
    for (i, width) in widths.iter().enumerate().skip(first) {
        let label_end = (x + width + CRUMB_GAP).min(right - CRUMB_GAP - 4.0);
        if label_end <= x {
            break;
        }
        targets.push(HitSpan { left: x, right: label_end, hit: Hit::Crumb(i) });
        x = label_end + CRUMB_GAP;
        targets.push(HitSpan { left: label_end, right: x, hit: Hit::CrumbChildren(i) });
    }
    targets
}

/// Width of each tab when `n` tabs share a window `w` wide, as Explorer shrinks them.
pub struct TabStrip {
    pub visible: std::ops::Range<usize>,
    pub width: f32,
    pub plus: f32,
    pub left: Option<f32>,
    pub right: Option<f32>,
}

pub fn tab_strip(w: f32, n: usize, active: usize) -> TabStrip {
    let room = w - TAB_X - 3.0 * CAPTION_W - 2.0 * NEW_TAB_DX;
    let overflow = n as f32 * TAB_MIN_W > room;
    let room = room - if overflow { 64.0 } else { 0.0 };
    let count = ((room / TAB_MIN_W) as usize).clamp(1, n.max(1));
    let width = (room / count as f32).min(TAB_W);
    let start = (active + 1).saturating_sub(count);
    let end = (start + count).min(n);
    let plus = TAB_X + (end - start) as f32 * width + NEW_TAB_DX;
    TabStrip {
        visible: start..end,
        width,
        plus,
        left: (start > 0).then_some(plus + 30.0),
        right: (end < n).then_some(plus + 60.0),
    }
}

pub fn search_left(w: f32) -> f32 {
    w - (w * 0.28).clamp(140.0, 292.0) - RIGHT_PAD
}

pub fn compact_commands(w: f32) -> bool {
    w < 680.0
}

pub fn command_more_x(w: f32) -> f32 {
    if compact_commands(w) { 462.0 } else { CMD_MORE_CX }
}

/// A contextual button: its glyph's center, its label and what follows it, from its left edge.
pub const EXTRA_GLYPH: f32 = 17.0;
pub const EXTRA_TEXT: f32 = 33.0;
pub const EXTRA_PAD: f32 = 10.0;

/// The buttons of `extras`, as wide as `widths`, from View on, then See more: as many as leave it
/// its place before Details. Nothing without a button.
pub fn extra_spans(w: f32, extras: &[Extra], widths: impl Iterator<Item = f32>) -> Vec<HitSpan> {
    if extras.is_empty() {
        return Vec::new();
    }
    let details = if compact_commands(w) { 40.0 } else { CMD_DETAILS.2 };
    let mut left = command_more_x(w) - CMD_BTN_W / 2.0 + 5.0;
    let mut spans = Vec::new();
    for (&extra, width) in extras.iter().zip(widths) {
        if left + width + CMD_BTN_W > w - details {
            break;
        }
        spans.push(HitSpan { left, right: left + width, hit: Hit::Cmd(Cmd::Extra(extra)) });
        left += width + 2.0;
    }
    spans.push(HitSpan { left, right: left + CMD_BTN_W, hit: Hit::Cmd(Cmd::More) });
    spans
}

/// The center of See more, after the contextual buttons.
pub fn more_x(w: f32, extras: &[HitSpan]) -> f32 {
    extras.iter().find(|span| span.hit == Hit::Cmd(Cmd::More)).map_or(command_more_x(w), |span| (span.left + span.right) / 2.0)
}

pub fn label_bounds(w: f32, cmd: Cmd, center: f32, left: f32, right: f32) -> (f32, f32, f32) {
    if compact_commands(w) {
        match cmd {
            Cmd::Sort => (380.0, 363.0, 397.0),
            Cmd::View => (422.0, 405.0, 439.0),
            _ => (center, left, right),
        }
    } else {
        (center, left, right)
    }
}

fn within(v: f32, center: f32, width: f32) -> bool {
    (v - center).abs() <= width / 2.0
}

/// What the point (x, y) hits in a window `w` wide with `tabs` tabs; `crumbs` are the x spans of
/// the breadcrumb's items as last drawn.
pub fn hit(x: f32, y: f32, w: f32, tabs: usize, active: usize, crumbs: &[HitSpan], share: bool) -> Hit {
    if x < 0.0 || y < 0.0 || x >= w || y >= CHROME_H {
        return Hit::None;
    }
    if y < TABSTRIP_H {
        for (i, h) in [Hit::Min, Hit::Max, Hit::Close].into_iter().enumerate() {
            if y < TABSTRIP_H - 8.0 && within(x, w - CAPTION_CX[i], CAPTION_W) {
                return h;
            }
        }
        let strip = tab_strip(w, tabs, active);
        if y >= TAB_Y && y < TABSTRIP_H - 4.0 {
            for (slot, i) in strip.visible.enumerate() {
                let x0 = TAB_X + slot as f32 * strip.width;
                if x >= x0 && x < x0 + strip.width - TAB_GAP {
                    let close = x0 + strip.width - TAB_GAP - TAB_CLOSE_FROM_RIGHT;
                    return if within(x, close, 24.0) { Hit::TabClose(i) } else { Hit::Tab(i) };
                }
            }
            if within(x, strip.plus, 32.0) {
                return Hit::NewTab;
            }
            if strip.left.is_some_and(|x0| within(x, x0, 28.0)) {
                return Hit::TabsBack;
            }
            if strip.right.is_some_and(|x0| within(x, x0, 28.0)) {
                return Hit::TabsForward;
            }
        }
        return Hit::Caption;
    }
    if y < NAVBAR_BOTTOM {
        if y < BOX_TOP || y >= BOX_TOP + BOX_H {
            return Hit::None;
        }
        for (i, h) in [Hit::Back, Hit::Forward, Hit::Up, Hit::Refresh].into_iter().enumerate() {
            if within(x, NAV_BTN_CX[i], NAV_BTN_W) {
                return h;
            }
        }
        let search = search_left(w);
        if x >= ADDR_X && x < search - 8.0 {
            let shown = |button: &&HitSpan| !matches!(button.hit, Hit::Cmd(_)) && x >= button.left && x < button.right;
            if let Some(button) = crumbs.iter().find(shown) {
                return button.hit;
            }
            return Hit::Address;
        }
        if x >= search && x < w - RIGHT_PAD {
            return Hit::Search;
        }
        return Hit::None;
    }
    if !within(y, CMD_CY, CMD_H) {
        return Hit::None;
    }
    if let Some(button) = crumbs.iter().find(|span| matches!(span.hit, Hit::Cmd(_)) && x >= span.left && x < span.right) {
        return button.hit;
    }
    for (c, _, cx) in command_icons(share) {
        if within(x, cx, CMD_BTN_W) {
            return Hit::Cmd(c);
        }
    }
    for (c, _, cx, _, _, l, r) in CMD_LABELLED {
        let (_, l, r) = label_bounds(w, c, cx, l, r);
        if x >= l && x < r {
            return Hit::Cmd(c);
        }
    }
    if !crumbs.iter().any(|span| span.hit == Hit::Cmd(Cmd::More)) && within(x, command_more_x(w), CMD_BTN_W) {
        return Hit::Cmd(Cmd::More);
    }
    let details_width = if compact_commands(w) { 40.0 } else { CMD_DETAILS.2 };
    if x >= w - details_width && x < w - 8.0 {
        return Hit::Cmd(Cmd::Details);
    }
    Hit::None
}

/// Baseline that centers Segoe text of `size` px on `cy`.
pub fn baseline(cy: f32, size: f32) -> f32 {
    (cy + size * 0.36).round()
}

/// The crumbs that fit in `room` px when the chevrons and gaps take `gap` px each: Explorer drops
/// the leading ones first. Returns the index of the first crumb shown.
pub fn first_fitting(widths: &[f32], gap: f32, room: f32) -> usize {
    let mut used = gap;
    for i in (0..widths.len()).rev() {
        used += widths[i] + 2.0 * gap;
        if used > room {
            return (i + 1).min(widths.len().saturating_sub(1));
        }
    }
    0
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_command_bar_fill_covers_the_last_canvas_row_under_its_divider() {
        for scale in [1.0f32, 1.25, 1.5, 1.75, 2.0, 2.25, 3.5] {
            let px = (CHROME_H * scale).ceil();
            let bottom = chrome_bottom(scale);
            assert!((bottom * scale - px).abs() < 1e-3, "{scale}: fill ends at {} of {px} px", bottom * scale);
            // The divider row sits inside the fill.
            assert!(bottom >= CMDBAR_BOTTOM + 1.0);
        }
    }

    use super::*;

    const W: f32 = 1240.0;

    fn hit(x: f32, y: f32, w: f32, tabs: usize, active: usize, crumbs: &[HitSpan]) -> Hit {
        super::hit(x, y, w, tabs, active, crumbs, true)
    }

    #[test]
    fn caption_buttons() {
        assert_eq!(hit(W - 23.0, 16.0, W, 1, 0, &[]), Hit::Close);
        assert_eq!(hit(W - 69.0, 10.0, W, 1, 0, &[]), Hit::Max);
        assert_eq!(hit(W - 115.0, 2.0, W, 1, 0, &[]), Hit::Min);
        assert_eq!(hit(700.0, 20.0, W, 1, 0, &[]), Hit::Caption);
    }

    #[test]
    fn tabs_and_new_tab() {
        assert_eq!(hit(100.0, 24.0, W, 1, 0, &[]), Hit::Tab(0));
        assert_eq!(hit(202.5, 24.0, W, 1, 0, &[]), Hit::TabClose(0));
        assert_eq!(hit(246.0, 24.0, W, 1, 0, &[]), Hit::NewTab);
        assert_eq!(hit(300.0, 24.0, W, 2, 0, &[]), Hit::Tab(1));
        assert_eq!(hit(100.0, 4.0, W, 1, 0, &[]), Hit::Caption);
    }

    #[test]
    fn tabs_shrink_but_not_below_the_minimum() {
        assert_eq!(tab_strip(W, 1, 0).width, TAB_W);
        assert!(tab_strip(W, 6, 0).width < TAB_W);
        assert!(tab_strip(W, 40, 0).width >= TAB_MIN_W);
    }

    #[test]
    fn tab_strip_keeps_new_tab_clear_of_caption_at_any_tab_count() {
        let w = 520.0;
        let tabs = 40;
        let strip = tab_strip(w, tabs, tabs - 1);
        assert!(strip.visible.contains(&(tabs - 1)));
        assert!(strip.plus + 16.0 < w - 3.0 * CAPTION_W);
        assert_eq!(hit(strip.plus, TAB_CY, w, tabs, tabs - 1, &[]), Hit::NewTab);
    }

    #[test]
    fn nav_bar() {
        assert_eq!(hit(28.0, 64.0, W, 1, 0, &[]), Hit::Back);
        assert_eq!(hit(148.0, 68.0, W, 1, 0, &[]), Hit::Refresh);
        let crumbs = [HitSpan { left: 264.0, right: 320.0, hit: Hit::Crumb(0) }];
        assert_eq!(hit(300.0, 64.0, W, 1, 0, &crumbs), Hit::Crumb(0));
        assert_eq!(hit(600.0, 64.0, W, 1, 0, &crumbs), Hit::Address);
        assert_eq!(hit(W - 100.0, 64.0, W, 1, 0, &[]), Hit::Search);
    }

    #[test]
    fn breadcrumb_glyphs_have_child_and_overflow_targets() {
        let right = search_left(W) - 8.0;
        let wide = breadcrumb_targets(&[60.0, 100.0], right);
        assert!(wide.iter().any(|button| button.hit == Hit::CrumbChildren(0)));
        assert!(wide.iter().any(|button| button.hit == Hit::CrumbChildren(1)));
        let narrow_right = search_left(520.0) - 8.0;
        let narrow = breadcrumb_targets(&[400.0, 400.0, 100.0], narrow_right);
        assert_eq!(hit(CRUMB_FIRST_CHEVRON_CX, NAV_CY, 520.0, 1, 0, &narrow), Hit::CrumbAncestors(2));
    }

    #[test]
    fn command_bar() {
        assert_eq!(hit(148.0, 112.0, W, 1, 0, &[]), Hit::Cmd(Cmd::Cut));
        assert_eq!(hit(292.0, 116.0, W, 1, 0, &[]), Hit::Cmd(Cmd::Share));
        assert_eq!(hit(330.0, 116.0, W, 1, 0, &[]), Hit::Cmd(Cmd::Delete));
        assert_eq!(hit(413.0, 116.0, W, 1, 0, &[]), Hit::Cmd(Cmd::Sort));
        assert_eq!(hit(498.0, 116.0, W, 1, 0, &[]), Hit::Cmd(Cmd::View));
        assert_eq!(hit(462.0, 116.0, 520.0, 1, 0, &[]), Hit::Cmd(Cmd::More));
        assert_eq!(hit(496.0, 116.0, 520.0, 1, 0, &[]), Hit::Cmd(Cmd::Details));
        assert_eq!(hit(W - 60.0, 112.0, W, 1, 0, &[]), Hit::Cmd(Cmd::Details));
        assert_eq!(hit(800.0, 112.0, W, 1, 0, &[]), Hit::None);
        assert_eq!(hit(800.0, 200.0, W, 1, 0, &[]), Hit::None);
    }

    #[test]
    fn an_unavailable_share_command_has_no_visible_or_clickable_slot() {
        assert_eq!(super::hit(292.0, 116.0, W, 1, 0, &[], false), Hit::Cmd(Cmd::Delete));
        assert_eq!(super::hit(330.0, 116.0, W, 1, 0, &[], false), Hit::None);
        assert!(command_icons(false).all(|(command, _, _)| command != Cmd::Share));
    }

    #[test]
    fn crumbs_drop_from_the_left() {
        assert_eq!(first_fitting(&[50.0, 50.0, 50.0], 20.0, 1000.0), 0);
        // 20 + 90 + 90 = 200 fits two, the third would need 290.
        assert_eq!(first_fitting(&[50.0, 50.0, 50.0], 20.0, 200.0), 1);
        // Nothing fits: the last one still shows.
        assert_eq!(first_fitting(&[50.0, 50.0, 50.0], 20.0, 10.0), 2);
    }

    #[test]
    fn address_and_sort_have_distinct_hit_rows() {
        let w = 1100.0;
        assert_eq!(hit(436.0, 68.0, w, 1, 0, &[]), Hit::Address);
        assert_eq!(hit(436.0, 128.0, w, 1, 0, &[]), Hit::Cmd(Cmd::Sort));
    }
}
