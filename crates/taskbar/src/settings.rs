//! The bar's settings as Windows keeps them (the bar only reads them):
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced` (TaskbarAl, TaskbarGlomLevel,
//! MMTaskbarEnabled, MMTaskbarMode, MMTaskbarGlomLevel, TaskbarSmallIcons, IconSizePreference,
//! TaskbarBadges, TaskbarFlashing, TaskbarSd) and `...\Explorer\StuckRects3` `Settings`
//! (auto-hide at byte 8, the edge at byte 12). explorust-settings writes them like Windows'
//! Settings and broadcasts WM_SETTINGCHANGE "TraySettings"; the bar rereads them then.

use crate::appbar::Rect;

/// How buttons of one app combine (TaskbarGlomLevel, MMTaskbarGlomLevel).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Combine {
    /// 0: always combine, hide labels (Windows 11's default).
    #[default]
    Always,
    /// 1: combine when the bar is full.
    WhenFull,
    /// 2: never combine.
    Never,
}

impl Combine {
    pub fn from_dword(v: Option<u32>) -> Combine {
        match v {
            Some(1) => Combine::WhenFull,
            Some(2) => Combine::Never,
            _ => Combine::Always,
        }
    }
}

/// Which bars show a window's button when the bar is on all displays (MMTaskbarMode).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MultiMode {
    /// 0: every bar shows every button.
    #[default]
    All,
    /// 1: the main bar shows all, the others their monitor's windows.
    MainAndWhereOpen,
    /// 2: each bar shows its monitor's windows.
    WhereOpen,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Settings {
    /// TaskbarAl = 0: buttons from the left edge (Windows 11 centers them by default).
    pub align_left: bool,
    /// StuckRects3 byte 8, bit 0.
    pub autohide: bool,
    /// Smaller buttons: TaskbarSmallIcons = 1 or IconSizePreference = 1 (always).
    pub small: bool,
    pub combine: Combine,
    /// MMTaskbarEnabled = 1: a bar on every display.
    pub all_displays: bool,
    pub multi_mode: MultiMode,
    pub combine_other: Combine,
    /// TaskbarBadges (default on): overlay badges on buttons.
    pub badges: bool,
    /// TaskbarFlashing (default on): a window asking for attention flashes its button.
    pub flashing: bool,
    /// TaskbarSd (default on): the far right corner shows the desktop.
    pub show_desktop: bool,
    /// Another bar runs in this one's place (`smooth`).
    pub aside: bool,
}

/// The raw values, None where Windows has no value (its default applies).
#[derive(Clone, Debug, Default)]
pub struct Raw {
    pub taskbar_al: Option<u32>,
    pub glom: Option<u32>,
    pub mm_enabled: Option<u32>,
    pub mm_mode: Option<u32>,
    pub mm_glom: Option<u32>,
    pub small_icons: Option<u32>,
    pub icon_size: Option<u32>,
    pub stuck_rects: Option<Vec<u8>>,
    pub badges: Option<u32>,
    pub flashing: Option<u32>,
    pub show_desktop: Option<u32>,
}

impl Settings {
    pub fn from_raw(r: &Raw) -> Settings {
        Settings {
            align_left: r.taskbar_al == Some(0),
            autohide: r.stuck_rects.as_deref().is_some_and(autohide_bit),
            small: r.small_icons == Some(1) || r.icon_size == Some(1),
            combine: Combine::from_dword(r.glom),
            all_displays: r.mm_enabled == Some(1),
            multi_mode: match r.mm_mode {
                Some(1) => MultiMode::MainAndWhereOpen,
                Some(2) => MultiMode::WhereOpen,
                _ => MultiMode::All,
            },
            combine_other: Combine::from_dword(r.mm_glom.or(r.glom)),
            badges: r.badges.unwrap_or(1) != 0,
            flashing: r.flashing.unwrap_or(1) != 0,
            show_desktop: r.show_desktop.unwrap_or(1) != 0,
            aside: false,
        }
    }

    /// These settings while another bar runs in this one's place: hidden as by auto-hide, which
    /// `aside` keeps from showing again.
    pub fn set_aside(self) -> Settings {
        Settings { autohide: true, aside: true, ..self }
    }

    /// Space this taskbar removes from the monitor's work area.
    pub fn reserved_height(self, bar_height: i32) -> i32 {
        if self.autohide { 0 } else { bar_height }
    }
}

/// StuckRects3 `Settings`: byte 8 holds the auto-hide bit (3 with auto-hide, 2 without).
pub fn autohide_bit(b: &[u8]) -> bool {
    b.get(8).is_some_and(|v| v & 1 != 0)
}

/// Auto-hide switched while the bar runs: where the bar slides from and to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Switch {
    /// Slide position to start from (0 hidden, 1 shown).
    pub from: f32,
    /// True when the bar heads to shown.
    pub show: bool,
    /// False when the bar is already where it heads.
    pub slide: bool,
}

/// Like Windows: turning auto-hide on slides the shown bar out, turning it off slides it back in.
pub fn autohide_switched(now_on: bool, shown: f32) -> Switch {
    let from = shown.clamp(0.0, 1.0);
    let show = !now_on;
    Switch { from, show, slide: from != if show { 1.0 } else { 0.0 } }
}

/// Pointer distance from the bottom that wakes a hidden taskbar.
const REVEAL_EDGE_PX: i32 = 2;
/// The show slide of the owner's Windhawk mod `taskbar-autohide-instant-show`.
pub const SHOW_MS: f32 = 200.0;
pub const HIDE_MS: f32 = 200.0;
/// How long the pointer must be away before the bar hides again.
pub const HIDE_DELAY_MS: u32 = 400;

/// Only the bottom edge of this bar's monitor wakes it.
pub fn at_reveal_edge(monitor: Rect, x: i32, y: i32) -> bool {
    let edge = Rect { top: monitor.bottom - REVEAL_EDGE_PX, ..monitor };
    contains(edge, x, y)
}

/// What keeps the shown bar up under the pointer: its window's rows across its whole monitor, so
/// the columns `geom::bar_span` keeps off a neighbour monitor hold it like the edge that reveals it.
pub fn hold_rect(monitor: Rect, window: Rect) -> Rect {
    Rect::new(monitor.left, window.top, monitor.right, window.bottom)
}

pub fn should_hide(bar: Rect, x: i32, y: i32, held_open: bool) -> bool {
    !held_open && !contains(bar, x, y)
}

fn contains(rect: Rect, x: i32, y: i32) -> bool {
    (rect.left..rect.right).contains(&x) && (rect.top..rect.bottom).contains(&y)
}

/// A maximized framed window's invisible resize borders can cover the whole monitor.
pub fn fullscreen_cover(window: Rect, monitor: Rect, maximized_framed: bool) -> bool {
    !maximized_framed && window.covers(&monitor)
}

/// A maximized app can draw its own caption and keep only the native resize frame.
pub fn maximized_framed(maximized: bool, caption: bool, resize_frame: bool) -> bool {
    maximized && (caption || resize_frame)
}

/// Ease-out of the slide, `t` in 0..=1.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
}

/// The bar's top edge for a slide position `shown` (0 hidden, 1 shown) on a monitor whose bottom is `bottom`.
pub fn slide_top(bottom: i32, bar_h: i32, shown: f32) -> i32 {
    bottom - (bar_h as f32 * shown.clamp(0.0, 1.0)).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stuck_rects() {
        let mut b = vec![0u8; 48];
        b[8] = 3;
        assert!(autohide_bit(&b));
        b[8] = 2;
        assert!(!autohide_bit(&b));
        assert!(!autohide_bit(&[0, 1]));
    }

    #[test]
    fn from_raw() {
        let s = Settings::from_raw(&Raw::default());
        assert!(!s.align_left && !s.autohide && !s.small && !s.all_displays);
        assert!(s.badges && s.flashing && s.show_desktop);
        let off = Raw { badges: Some(0), flashing: Some(0), show_desktop: Some(0), ..Default::default() };
        let off = Settings::from_raw(&off);
        assert!(!off.badges && !off.flashing && !off.show_desktop);
        assert_eq!(s.combine, Combine::Always);
        let r = Raw { taskbar_al: Some(0), glom: Some(2), mm_enabled: Some(1), mm_mode: Some(2), stuck_rects: Some(vec![0x30, 0, 0, 0, 0xfe, 0xff, 0xff, 0xff, 3]), ..Default::default() };
        let s = Settings::from_raw(&r);
        assert!(s.align_left && s.autohide && s.all_displays);
        assert_eq!(s.combine, Combine::Never);
        assert_eq!(s.combine_other, Combine::Never);
        assert_eq!(s.multi_mode, MultiMode::WhereOpen);
    }

    #[test]
    fn autohide_switch_slides_like_windows() {
        assert_eq!(autohide_switched(true, 1.0), Switch { from: 1.0, show: false, slide: true });
        assert_eq!(autohide_switched(false, 0.0), Switch { from: 0.0, show: true, slide: true });
        assert_eq!(autohide_switched(false, 0.4), Switch { from: 0.4, show: true, slide: true });
        assert_eq!(autohide_switched(false, 1.0), Switch { from: 1.0, show: true, slide: false });
    }

    #[test]
    fn slide() {
        assert_eq!(slide_top(800, 48, 0.0), 800);
        assert_eq!(slide_top(800, 48, 1.0), 752);
        assert!(ease_out(0.5) > 0.5);
        assert_eq!(ease_out(2.0), 1.0);
    }

    #[test]
    fn auto_hide_reserves_no_work_area() {
        let regular = Settings::default();
        let auto_hide = Settings { autohide: true, ..regular };
        assert_eq!(regular.reserved_height(48), 48);
        assert_eq!(auto_hide.reserved_height(48), 0);
    }

    #[test]
    fn reveal_uses_the_bottom_edge_of_its_own_monitor() {
        let left = Rect::new(-1920, -40, 0, 1040);
        let primary = Rect::new(0, 0, 1280, 800);
        assert!(at_reveal_edge(left, -1, 1039));
        assert!(at_reveal_edge(left, -1920, 1038));
        assert!(!at_reveal_edge(left, -1, 1040));
        assert!(!at_reveal_edge(left, 0, 1039));
        assert!(!at_reveal_edge(left, -1, 1037));
        assert!(at_reveal_edge(primary, 0, 799));
        assert!(!at_reveal_edge(left, 0, 799));
    }

    #[test]
    fn hide_when_the_pointer_leaves_and_nothing_holds_it_open() {
        let bar = Rect::new(0, 752, 1280, 800);
        assert!(!should_hide(bar, 640, 799, false));
        assert!(should_hide(bar, 640, 751, false));
        assert!(should_hide(bar, 1280, 799, false));
        assert!(!should_hide(bar, 640, 751, true));
    }

    #[test]
    fn the_columns_kept_off_a_neighbour_monitor_hold_the_bar() {
        let monitor = Rect::new(0, 0, 3840, 2160);
        let window = Rect::new(1, 2112, 3839, 2160);
        assert!(at_reveal_edge(monitor, 0, 2159), "the corner reveals the bar");
        assert!(should_hide(window, 0, 2159, false), "the window alone would hide it again");
        let hold = hold_rect(monitor, window);
        assert!(!should_hide(hold, 0, 2159, false));
        assert!(!should_hide(hold, 3839, 2159, false));
        assert!(should_hide(hold, 0, 2111, false));
    }

    #[test]
    fn maximize_borders_do_not_make_a_window_fullscreen() {
        let monitor = Rect::new(0, 0, 1280, 800);
        assert!(!fullscreen_cover(Rect::new(-8, -8, 1288, 808), monitor, true));
        assert!(!fullscreen_cover(monitor, monitor, true));
        assert!(fullscreen_cover(monitor, monitor, false));
        assert!(!fullscreen_cover(Rect::new(0, 0, 1280, 798), monitor, false));
    }

    #[test]
    fn maximized_resize_frame_does_not_need_a_caption() {
        let monitor = Rect::new(0, 0, 1280, 800);
        let custom_frame = maximized_framed(true, false, true);
        assert!(!fullscreen_cover(monitor, monitor, custom_frame));
        assert!(!maximized_framed(true, false, false));
        assert!(!maximized_framed(false, true, true));
    }

    #[test]
    fn fullscreen_coverage_is_independent_for_each_monitor() {
        let primary = Rect::new(0, 0, 1280, 800);
        let secondary = Rect::new(-1920, -280, 0, 800);
        let spilling_past_secondary = Rect::new(-1920, -280, 600, 800);
        assert!(fullscreen_cover(spilling_past_secondary, secondary, false));
        assert!(!fullscreen_cover(spilling_past_secondary, primary, false));
        let spanning = Rect::new(-1920, -280, 1280, 800);
        assert!(fullscreen_cover(spanning, secondary, false));
        assert!(fullscreen_cover(spanning, primary, false));
    }
}
