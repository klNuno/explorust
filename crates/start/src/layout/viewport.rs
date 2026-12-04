//! Sizes Start inside the monitor work area and compacts vertical spacing on shorter displays.

use super::*;

const COMPACT_H: f32 = 574.0;
/// Space kept between the last pinned row and the band.
const PIN_BAND_GAP: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Geometry {
    height: f32,
}

impl Default for Geometry {
    fn default() -> Self {
        Self { height: H }
    }
}

impl Geometry {
    fn reduction(self, maximum: f32) -> f32 {
        ((H - self.height) / (H - COMPACT_H)).min(1.0) * maximum
    }

    pub fn pinned_baseline(self) -> f32 {
        PINNED_BASELINE - self.reduction(20.0)
    }

    pub fn tile(self, i: usize) -> Rect {
        let mut rect = tile(i);
        let reduce_row = self.reduction(12.0);
        rect.y -= self.reduction(26.0) + (i / COLS) as f32 * reduce_row;
        rect.h -= reduce_row;
        rect
    }

    /// Pinned rows on a page. Start shows no Recommended section: the grid takes its space, down
    /// to the band, as Windows 11 does with Recommended hidden.
    pub fn pin_rows(self) -> usize {
        if RECOMMENDED {
            return ROWS;
        }
        let first = self.tile(0);
        let step = self.tile(COLS).y - first.y;
        let room = self.band().y - PIN_BAND_GAP - first.y;
        ((room + (step - first.h)) / step).floor().max(1.0) as usize
    }

    pub fn per_page(self) -> usize {
        COLS * self.pin_rows()
    }

    /// Page dots on the right of the grid, centred on its rows.
    pub fn page_dot(self, i: usize, pages: usize) -> (f32, f32) {
        let (x, _) = page_dot(i, pages);
        let mid = (self.tile(0).y + self.tile(self.per_page() - 1).bottom()) / 2.0;
        (x, mid - (pages as f32 - 1.0) * 6.5 + i as f32 * 13.0)
    }

    #[cfg(windows)]
    pub fn tile_icon_top(self) -> f32 {
        TILE_ICON_TOP - self.reduction(8.0)
    }

    pub fn rec_baseline(self) -> f32 {
        REC_BASELINE - self.reduction(95.0)
    }

    pub fn rec(self, i: usize) -> Rect {
        let mut rect = rec(i);
        let reduce_row = self.reduction(12.0);
        rect.y -= self.reduction(96.0) + (i / REC_COLS) as f32 * reduce_row;
        rect.h -= reduce_row;
        rect
    }

    fn anchor_bottom(self, mut rect: Rect) -> Rect {
        rect.y -= H - self.height;
        rect
    }

    pub fn band(self) -> Rect {
        self.anchor_bottom(BAND)
    }

    pub fn user(self) -> Rect {
        self.anchor_bottom(USER)
    }

    pub fn power(self) -> Rect {
        self.anchor_bottom(POWER)
    }

    fn shorten(self, mut rect: Rect) -> Rect {
        rect.h -= H - self.height;
        rect
    }

    pub fn list(self) -> Rect {
        let mut list = self.shorten(LIST);
        let offset = self.reduction(20.0);
        list.y -= offset;
        list.h += offset;
        list
    }

    pub fn results(self) -> Rect {
        self.shorten(RESULTS)
    }

    pub fn preview(self) -> Rect {
        self.shorten(PREVIEW)
    }

    /// `all_w`: width of the "All" pill, sized to its label.
    pub fn hit_main(self, x: f32, y: f32, pins: usize, pages: usize, recs: usize, all_w: f32) -> Hit {
        if SEARCH.contains(x, y) {
            return Hit::Search;
        }
        if header_button(self.pinned_baseline(), all_w).contains(x, y) {
            return Hit::AllApps;
        }
        if let Some(i) = (0..pins).find(|&i| self.tile(i).contains(x, y)) {
            return Hit::Tile(i);
        }
        if pages > 1 {
            for p in 0..pages {
                let (cx, cy) = self.page_dot(p, pages);
                if (x - cx).abs() <= 8.0 && (y - cy).abs() <= 8.0 {
                    return Hit::PageDot(p);
                }
            }
        }
        if let Some(i) = (0..recs.min(REC_COLS * REC_ROWS)).find(|&i| self.rec(i).contains(x, y)) {
            return Hit::Rec(i);
        }
        self.hit_band(x, y)
    }

    pub fn hit_band(self, x: f32, y: f32) -> Hit {
        if self.user().contains(x, y) {
            Hit::User
        } else if self.power().contains(x, y) {
            Hit::Power
        } else {
            Hit::None
        }
    }
}

pub(crate) struct Placement {
    pub pixels: (i32, i32, i32, i32),
    pub scale: f32,
    pub geometry: Geometry,
}

/// The bottom Start sits on. An auto-hidden taskbar of `bar_height` pixels takes no work area, but
/// slides in with Start, so Start stays above it as on Windows 11.
pub(crate) fn start_bottom(work_bottom: i32, monitor_bottom: i32, bar_height: Option<i32>) -> i32 {
    match bar_height {
        Some(h) => work_bottom.min(monitor_bottom - h),
        None => work_bottom,
    }
}

pub(crate) fn fit_work_area(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    dpi_scale: f32,
) -> Placement {
    let width = (right - left).max(1);
    let height = (bottom - top).max(1);
    let scale = dpi_scale
        .min(width as f32 / W)
        .min(height as f32 / (COMPACT_H + GAP));
    let gap = (GAP * scale).round() as i32;
    let content = height - gap;
    let geometry = Geometry {
        height: (content as f32 / scale).min(H),
    };
    let w = (W * scale).round().clamp(1.0, width as f32) as i32;
    let h = (geometry.height * scale).round().clamp(1.0, content as f32) as i32;
    let x = left + (width - w) / 2;
    let y = bottom - gap - h;
    Placement {
        pixels: (x, y, w, h),
        scale,
        geometry,
    }
}
