//! Sizes Start for its pins and places it in the monitor's work area.

use super::{COLS, GAP, Geometry, W};

/// Rows of pins on a page: few pins do not shrink Start under three rows (the results and All apps
/// share the height), and many do not make a wall of icons (the others go to a next page).
const MIN_ROWS: usize = 3;
const MAX_ROWS: usize = 4;
/// On a short screen, the rows go down to this before the scale does.
const SHORTEST: Geometry = Geometry { rows: 2 };

/// The rows a page wants for `pins` pins.
pub(crate) fn rows_for(pins: usize) -> usize {
    pins.div_ceil(COLS).clamp(MIN_ROWS, MAX_ROWS)
}

#[derive(Debug, PartialEq)]
pub(crate) struct Placement {
    /// Left, top, width and height in physical pixels.
    pub pixels: (i32, i32, i32, i32),
    pub scale: f32,
    pub geometry: Geometry,
}

/// The height of the taskbar `bar` when it is the one of `monitor` (both left, top, right, bottom):
/// it stands on the monitor's bottom edge, or waits just below it while auto-hidden.
pub(crate) fn bar_height(bar: (i32, i32, i32, i32), monitor: (i32, i32, i32, i32)) -> Option<i32> {
    let height = bar.3 - bar.1;
    let on_edge = bar.1 <= monitor.3 && bar.3 >= monitor.3;
    (height > 0 && bar.0 < monitor.2 && bar.2 > monitor.0 && on_edge).then_some(height)
}

/// The bottom Start sits on. An auto-hidden taskbar of `bar_height` pixels takes no work area, but
/// slides in with Start, so Start stays above it as on Windows 11.
pub(crate) fn start_bottom(work_bottom: i32, monitor_bottom: i32, bar_height: Option<i32>) -> i32 {
    match bar_height {
        Some(h) => work_bottom.min(monitor_bottom - h),
        None => work_bottom,
    }
}

/// Centred above the bottom of the work area, with `rows` rows of pins or as many as fit.
pub(crate) fn fit_work_area(left: i32, top: i32, right: i32, bottom: i32, dpi_scale: f32, rows: usize) -> Placement {
    let width = (right - left).max(1);
    let height = (bottom - top).max(1);
    let scale = dpi_scale.min(width as f32 / W).min(height as f32 / (SHORTEST.height() + GAP));
    let gap = (GAP * scale).round() as i32;
    let room = (height - gap).max(1);
    let geometry = (SHORTEST.rows..=rows)
        .rev()
        .map(|rows| Geometry { rows })
        .find(|g| (g.height() * scale).round() as i32 <= room)
        .unwrap_or(SHORTEST);
    let w = ((W * scale).round() as i32).clamp(1, width);
    let h = ((geometry.height() * scale).round() as i32).clamp(1, room);
    Placement { pixels: (left + (width - w) / 2, bottom - gap - h, w, h), scale, geometry }
}

#[cfg(test)]
mod tests {
    use super::super::scale_for_dpi;
    use super::*;

    #[test]
    fn the_height_follows_the_pins_within_bounds() {
        assert_eq!([0, 7, 15, 16, 20, 21, 90].map(rows_for), [3, 3, 3, 4, 4, 4, 4]);
        let shown = |pins| fit_work_area(0, 0, 1920, 1032, 1.0, rows_for(pins)).geometry.rows;
        assert_eq!((shown(3), shown(18), shown(60)), (3, 4, 4));
    }

    #[test]
    fn a_short_screen_drops_rows_before_it_shrinks_the_text() {
        // 1080p at 150 %: 1008 pixels above the taskbar, 672 DIPs.
        let fit = fit_work_area(0, 0, 1920, 1008, 1.5, 4);
        assert_eq!((fit.scale, fit.geometry.rows), (1.5, 4));
        assert_eq!(fit.pixels, (420, 1008 - 18 - 843, 1080, 843));
        // 1280x800 at 125 %.
        let fit = fit_work_area(0, 0, 1280, 740, 1.25, 4);
        assert_eq!((fit.scale, fit.geometry.rows), (1.25, 4));
        let fit = fit_work_area(0, 0, 1366, 708, 1.5, 4);
        assert_eq!((fit.scale, fit.geometry.rows), (1.5, 3));
        // Under two rows, the scale gives in.
        let fit = fit_work_area(0, 0, 1000, 400, 1.5, 4);
        assert_eq!(fit.geometry.rows, 2);
        assert!(fit.scale < 1.5);
        assert!(fit.pixels.1 >= 0);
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
    fn each_monitor_finds_its_own_taskbar() {
        let (main, below, left) = ((0, 0, 1920, 1080), (0, 1080, 1920, 2160), (-1080, -400, 0, 1520));
        assert_eq!(bar_height((0, 1032, 1920, 1080), main), Some(48));
        // Hidden under the main monitor's edge, the bar crosses the monitor below it.
        assert_eq!(bar_height((0, 1080, 1920, 1128), main), Some(48));
        assert_eq!(bar_height((0, 1080, 1920, 1128), below), None);
        assert_eq!(bar_height((0, 1032, 1920, 1080), left), None);
        assert_eq!(bar_height((-1080, 1518, 0, 1590), left), Some(72));
    }

    #[test]
    fn placement_stays_inside_an_offset_work_area() {
        let fit = fit_work_area(-980, -120, -20, 600, 2.0, 4);
        let (x, y, w, h) = fit.pixels;
        assert!(x >= -980 && x + w <= -20);
        assert!(y >= -120 && y + h < 600);
        assert!(fit.scale < 2.0);
    }

    #[test]
    fn placement_uses_the_destination_monitor_dpi_before_drawing() {
        let scale = scale_for_dpi(144, 1.0);
        let (x, _, w, _) = fit_work_area(-1920, 0, 0, 1368, scale, 3).pixels;
        assert_eq!((x, w), (-1500, 1080));
        assert_eq!(scale_for_dpi(96, scale), 1.0);
        assert_eq!(scale_for_dpi(0, 1.25), 1.25);
    }
}
