//! Start's geometry in DIPs (scaled by the monitor's DPI when drawn), after Windows 11's dark Start
//! at 100%: 642x726, search box on top, the pinned grid down to the bottom band (6 columns, 6 rows
//! at full height, no Recommended section), the user and power buttons in the bottom band.

mod viewport;
#[cfg(any(windows, test))]
pub(crate) use viewport::{Geometry, fit_work_area, start_bottom};
#[cfg(windows)]
pub(crate) use viewport::Placement;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

pub const W: f32 = 642.0;
pub const H: f32 = 726.0;
pub const RADIUS: f32 = 8.0;
/// Windows' taskbar height and the gap Start keeps above it.
pub const TASKBAR_H: f32 = 48.0;
pub const GAP: f32 = 12.0;
/// The slide-up distance and duration of the open animation.
pub const SLIDE: f32 = 120.0;
pub const OPEN_MS: f32 = 250.0;

pub const SEARCH: Rect = Rect::new(32.0, 32.0, 578.0, 32.0);
pub const SEARCH_RADIUS: f32 = 16.0;

/// Section headers ("Pinned", "Recommended", "All apps"): left x and text baseline.
pub const HEADER_X: f32 = 64.0;
pub const PINNED_BASELINE: f32 = 120.0;
/// The "All >" / "< Back" / "More >" pill on the right of a header, as a box.
pub fn header_button(baseline: f32, width: f32) -> Rect {
    Rect::new(W - 65.0 - width, baseline - 15.0, width, 22.0)
}
pub const ALL_BTN_W: f32 = 48.0;
pub const BACK_BTN_W: f32 = 64.0;

/// Width of a header pill around a label `text_w` DIPs wide (measured with DirectWrite): the text
/// with Windows' padding, 10 on the left and 22 on the right for the gap and the chevron, as
/// Windows' English "All >" leaves them ("< Back": the chevron's 24 on the left, 10 on the right),
/// never narrower than Windows' English pill.
pub fn header_button_width(text_w: f32, back: bool) -> f32 {
    let text = text_w.max(0.0).ceil();
    if back { (24.0 + text + 10.0).max(BACK_BTN_W) } else { (10.0 + text + 22.0).max(ALL_BTN_W) }
}

/// The widths of the "All >" and "< Back" pills for the UI language.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeaderButtons {
    pub all: f32,
    pub back: f32,
}

impl Default for HeaderButtons {
    fn default() -> Self {
        Self { all: ALL_BTN_W, back: BACK_BTN_W }
    }
}

pub const COLS: usize = 6;
pub const ROWS: usize = 3;
pub const PER_PAGE: usize = COLS * ROWS;
pub const TILE_W: f32 = 96.0;
pub const TILE_H: f32 = 84.0;
pub const GRID_X: f32 = 32.0;
pub const GRID_Y: f32 = 140.0;
pub const TILE_ICON: f32 = 32.0;
pub const TILE_ICON_TOP: f32 = 12.0;
/// Top of the label box (up to two lines, as Windows wraps long names).
pub const TILE_LABEL_TOP: f32 = 48.0;

/// Box of the tile at slot `i` (0..PER_PAGE) on a page.
pub fn tile(i: usize) -> Rect {
    let (c, r) = (i % COLS, i / COLS);
    Rect::new(GRID_X + c as f32 * TILE_W, GRID_Y + r as f32 * TILE_H, TILE_W, TILE_H)
}

pub fn pages(pins: usize) -> usize {
    pins.div_ceil(PER_PAGE).max(1)
}

/// Page dots on the right of the grid: centre of dot `p` of `n`.
pub fn page_dot(p: usize, n: usize) -> (f32, f32) {
    let mid = GRID_Y + ROWS as f32 * TILE_H / 2.0;
    let top = mid - (n as f32 - 1.0) * 6.5;
    (W - 16.0, top + p as f32 * 13.0)
}

/// Start shows the Recommended section. Off: the owner asked for it gone, and the pinned grid takes
/// its space as Windows 11 does with Recommended hidden (Start_TrackDocs only gates its files).
pub const RECOMMENDED: bool = false;

pub const REC_BASELINE: f32 = 440.0;
pub const REC_COLS: usize = 2;
pub const REC_ROWS: usize = 3;
pub const REC_W: f32 = 266.0;
pub const REC_H: f32 = 58.0;
pub const REC_X: f32 = 52.0;
pub const REC_Y: f32 = 459.0;
pub const REC_ICON: f32 = 32.0;

pub fn rec(i: usize) -> Rect {
    let (c, r) = (i % REC_COLS, i / REC_COLS);
    Rect::new(REC_X + c as f32 * (REC_W + 14.0), REC_Y + r as f32 * REC_H, REC_W, REC_H)
}

/// The bottom band with the user and power buttons.
pub const BAND: Rect = Rect::new(0.0, H - 66.0, W, 66.0);
pub const USER: Rect = Rect::new(52.0, H - 53.0, 200.0, 40.0);
pub const POWER: Rect = Rect::new(549.0, H - 53.0, 40.0, 40.0);
pub const AVATAR: f32 = 32.0;

/// All apps and search results: a scrolled list between the header and the band.
pub const LIST: Rect = Rect::new(0.0, 136.0, W, H - 66.0 - 136.0 - 8.0);
pub const ROW_H: f32 = 40.0;
pub const LETTER_H: f32 = 36.0;
pub const LIST_X: f32 = 52.0;
pub const LIST_ICON: f32 = 24.0;

/// Search results: the list on the left, the preview of the selected result on the right.
pub const RESULTS: Rect = Rect::new(24.0, 84.0, 300.0, H - 66.0 - 84.0 - 12.0);
pub const PREVIEW: Rect = Rect::new(336.0, 84.0, W - 24.0 - 336.0, H - 66.0 - 84.0 - 12.0);
pub const RES_HEADER_H: f32 = 34.0;
pub const RES_ROW_H: f32 = 40.0;
pub const RES_BEST_H: f32 = 64.0;
pub const PREVIEW_ICON: f32 = 64.0;
/// Top of the first action row in the preview, and the height of each.
pub const ACTIONS_Y: f32 = PREVIEW.y + 200.0;
pub const ACTION_H: f32 = 36.0;

pub fn action(i: usize) -> Rect {
    Rect::new(PREVIEW.x + 8.0, ACTIONS_Y + i as f32 * ACTION_H, PREVIEW.w - 16.0, ACTION_H - 2.0)
}

/// Where the menu sits on a monitor: centred above the taskbar, in physical pixels.
pub fn place(mon_left: i32, mon_right: i32, mon_bottom: i32, scale: f32) -> (i32, i32, i32, i32) {
    let bottom = mon_bottom - (TASKBAR_H * scale).round() as i32;
    viewport::fit_work_area(mon_left, 0, mon_right, bottom, scale).pixels
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn scale_for_dpi(dpi: u32, current: f32) -> f32 {
    if dpi == 0 { current } else { dpi as f32 / 96.0 }
}

/// What the pointer is over in the main view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    None,
    Search,
    AllApps,
    Back,
    Tile(usize),
    PageDot(usize),
    Rec(usize),
    Row(usize),
    Letter(char),
    /// An action of the search preview panel.
    Action(usize),
    User,
    Power,
}

pub fn hit_main(x: f32, y: f32, pins_on_page: usize, pages: usize, recs: usize) -> Hit {
    viewport::Geometry::default().hit_main(x, y, pins_on_page, pages, recs, ALL_BTN_W)
}

pub fn hit_band(x: f32, y: f32) -> Hit {
    viewport::Geometry::default().hit_band(x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_is_centred_and_fits_above_recommended() {
        assert_eq!(GRID_X + COLS as f32 * TILE_W + GRID_X, W - 2.0);
        assert!(tile(PER_PAGE - 1).bottom() < REC_BASELINE - 14.0);
        assert!(rec(REC_COLS * REC_ROWS - 1).bottom() <= BAND.y);
    }

    #[test]
    fn hits() {
        let t = tile(7);
        assert_eq!(hit_main(t.x + 10.0, t.y + 10.0, 18, 1, 0), Hit::Tile(7));
        assert_eq!(hit_main(t.x + 10.0, t.y + 10.0, 7, 1, 0), Hit::None);
        assert_eq!(hit_main(SEARCH.x + 5.0, SEARCH.y + 5.0, 0, 1, 0), Hit::Search);
        assert_eq!(hit_main(POWER.x + 5.0, POWER.y + 5.0, 0, 1, 0), Hit::Power);
        let (cx, cy) = Geometry::default().page_dot(1, 2);
        assert_eq!(hit_main(cx, cy, 18, 2, 0), Hit::PageDot(1));
        let r = rec(3);
        assert_eq!(hit_main(r.x + 1.0, r.y + 1.0, 0, 1, 6), Hit::Rec(3));
    }

    #[test]
    fn header_pills_grow_to_their_measured_label() {
        // "Tout" and "Retour" at Segoe UI Variable Text 12 measure about 23.4 and 36.5 DIPs.
        let all = header_button_width(23.4, false);
        assert!(all - 10.0 - 18.0 >= 23.4, "Tout gets {} DIPs of text room", all - 28.0);
        let back = header_button_width(36.5, true);
        assert!(back - 24.0 - 10.0 >= 36.5, "Retour gets {} DIPs of text room", back - 34.0);
        // English keeps Windows' pill widths, a long label still clears the header text.
        assert_eq!(header_button_width(15.2, false), ALL_BTN_W);
        assert_eq!(header_button_width(26.0, true), BACK_BTN_W);
        let long = header_button(PINNED_BASELINE, header_button_width(125.0, false));
        assert!(long.x > HEADER_X + 120.0 && long.right() <= W - 65.0);
        // The hit box is the drawn pill.
        let wide = header_button_width(60.0, false);
        let b = header_button(PINNED_BASELINE, wide);
        assert_eq!(Geometry::default().hit_main(b.x + 1.0, b.y + 1.0, 0, 1, 0, wide), Hit::AllApps);
    }

    #[test]
    fn a_longer_label_keeps_the_english_gap_before_the_chevron() {
        // "All" measures 15.2 DIPs: Windows leaves 22.8 DIPs from its end to the pill's right edge.
        let gap = |text: f32| header_button_width(text, false) - 10.0 - text;
        assert!((gap(23.4) - gap(15.2)).abs() < 1.0, "Tout leaves {} DIPs before the edge, All {}", gap(23.4), gap(15.2));
    }

    #[test]
    fn results_fit_beside_the_preview() {
        assert!(RESULTS.right() < PREVIEW.x);
        assert!(PREVIEW.right() <= W - 24.0);
        assert!(action(5).bottom() <= PREVIEW.bottom());
        assert!(RESULTS.bottom() <= BAND.y);
    }

    #[test]
    fn placement_on_a_1280x800_screen() {
        assert_eq!(place(0, 1280, 800, 1.0), (319, 14, 642, 726));
        assert_eq!(pages(0), 1);
        assert_eq!(pages(19), 2);
    }

    #[test]
    fn start_fits_the_work_area_at_150_percent_on_1080p() {
        let (_, y, _, height) = place(0, 1920, 1080, 1.5);
        assert!(y >= 0, "menu starts at {y}");
        assert!(y + height <= 1008);
        let fit = fit_work_area(0, 0, 1920, 1008, 1.5);
        assert_eq!(fit.scale, 1.5);
        assert_eq!(fit.pixels, (478, 0, 963, 990));
        let layout: Geometry = fit.geometry;
        assert!(layout.tile(PER_PAGE - 1).bottom() < layout.rec_baseline() - 14.0);
        assert!(layout.rec(REC_COLS * REC_ROWS - 1).bottom() <= layout.band().y);
        assert!(action(5).bottom() <= layout.preview().bottom());
        assert!(layout.list().bottom() < layout.band().y);
        assert!(layout.results().bottom() < layout.band().y);
        assert_eq!(layout.hit_main(POWER.x + 2.0, layout.power().y + 1.0, 0, 1, 0, ALL_BTN_W), Hit::Power);
    }

    #[test]
    fn compact_start_keeps_the_monitor_dpi_on_1280_by_800() {
        let fit = fit_work_area(0, 0, 1280, 740, 1.25);
        assert_eq!(fit.scale, 1.25);
        assert_eq!(fit.pixels, (238, 0, 803, 725));
        let layout = fit.geometry;
        assert!(layout.tile(PER_PAGE - 1).bottom() < layout.rec_baseline() - 14.0);
        assert!(layout.rec(REC_COLS * REC_ROWS - 1).bottom() <= layout.band().y);
    }

    #[test]
    fn start_stays_above_an_auto_hidden_taskbar() {
        // Auto-hide: the work area reaches the monitor's bottom, the bar slides in with Start.
        assert_eq!(start_bottom(1080, 1080, Some(72)), 1008);
        // A reserved bar already left its height out of the work area.
        assert_eq!(start_bottom(1008, 1080, Some(72)), 1008);
        // No taskbar on that monitor.
        assert_eq!(start_bottom(1080, 1080, None), 1080);
    }

    #[test]
    fn pinned_rows_take_the_space_recommended_left() {
        for (geometry, rows) in [(Geometry::default(), 6), (fit_work_area(0, 0, 1280, 740, 1.25).geometry, 5)] {
            assert_eq!(geometry.pin_rows(), rows);
            assert_eq!(geometry.per_page(), COLS * rows);
            let last = geometry.tile(geometry.per_page() - 1);
            assert!(last.bottom() <= geometry.band().y - 8.0, "{last:?} under {:?}", geometry.band());
            let (_, low) = geometry.page_dot(1, 2);
            let (_, high) = geometry.page_dot(0, 2);
            let mid = (geometry.tile(0).y + last.bottom()) / 2.0;
            assert!(((low + high) / 2.0 - mid).abs() < 1.0, "page dots centred on the grid");
        }
    }

    #[test]
    fn placement_stays_inside_an_offset_work_area() {
        let fit = fit_work_area(-980, -120, -20, 600, 2.0);
        let (x, y, w, h) = fit.pixels;
        assert!(x >= -980 && x + w <= -20);
        assert!(y >= -120 && y + h < 600);
        assert!(fit.scale < 2.0);
    }

    #[test]
    fn placement_uses_the_destination_monitor_dpi_before_drawing() {
        let scale = scale_for_dpi(144, 1.0);
        assert_eq!(place(-1920, 0, 1440, scale), (-1442, 261, 963, 1089));
        let scale = scale_for_dpi(96, scale);
        assert_eq!(place(0, 1280, 800, scale), (319, 14, 642, 726));
        assert_eq!(scale_for_dpi(0, 1.25), 1.25);
    }
}
