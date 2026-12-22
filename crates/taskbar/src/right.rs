//! The right end of the bar, measured on explorer's bar at 100% (`captures/step1-fallback-kill.png`):
//! the chevron, the promoted tray icons, the quick settings button (network, volume, battery
//! glyphs), the clock and the show desktop strip, with the input indicator between the tray
//! icons and the quick settings when there is one (`input_lang`). All in DIPs from the bar's left
//! edge.

/// A hit on the right side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Chevron,
    /// The nth promoted icon, left to right.
    Icon(usize),
    /// The input indicator.
    Lang,
    QuickSettings,
    Clock,
    ShowDesktop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tip {
    Start,
    Pin(usize),
    Tray(usize),
    Lang,
    Clock,
    Status,
}

/// One icon of the quick settings button, left to right; each has its own context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quick {
    Network,
    Volume,
    Battery,
}

pub fn tip(hit: Option<Hit>, slot: Option<usize>, closed_pin: bool) -> Option<Tip> {
    match (hit, slot, closed_pin) {
        (Some(Hit::Icon(i)), _, _) => Some(Tip::Tray(i)),
        (Some(Hit::Clock), _, _) => Some(Tip::Clock),
        (Some(Hit::Lang), _, _) => Some(Tip::Lang),
        (Some(Hit::QuickSettings), _, _) => Some(Tip::Status),
        (None, Some(0), _) => Some(Tip::Start),
        (None, Some(i), true) => Some(Tip::Pin(i)),
        _ => None,
    }
}

/// A click on an item mutes its tip until the pointer moves to another item or leaves, as
/// Explorer does: the tip never comes back over the flyout or panel the click opened.
pub fn gate_tip(muted: &mut Option<Tip>, tip: Option<Tip>) -> Option<Tip> {
    if tip.is_some() && tip == *muted {
        return None;
    }
    *muted = None;
    tip
}

/// The clock's tip: the long date, then the short day and time with the zone label, as
/// Windows 11 shows it ("Saturday, December 12, 2026" then "Sat 12:46 AM (Local time)").
pub fn clock_tip(date: &str, day: &str, time: &str, french: bool) -> String {
    if day.is_empty() || time.is_empty() {
        return date.to_owned();
    }
    let zone = if french { "Heure locale" } else { "Local time" };
    format!("{date}\n{day} {time} ({zone})")
}

pub const TRAY_SLOT: f32 = 32.0;
pub const TRAY_ICON: f32 = 16.0;
pub const GLYPH: f32 = 16.0;
pub const GLYPH_STEP: f32 = 30.0;
pub const GLYPH_TOP: f32 = 16.0;
pub const SHOW_DESKTOP_W: f32 = 12.0;
pub const BUTTON_TOP: f32 = 4.0;
pub const BUTTON_H: f32 = 40.0;
/// Gap between the last glyph and the clock text's left edge.
const GLYPH_TO_CLOCK: f32 = 16.0;
/// Gap between the first glyph and the tray slots.
const SLOT_TO_GLYPH: f32 = 8.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Left, right of each button in DIPs.
    pub chevron: Option<(f32, f32)>,
    pub icons: Vec<(f32, f32)>,
    /// The input indicator's button, when it shows.
    pub lang: Option<(f32, f32)>,
    pub quick: (f32, f32),
    /// Left edge of each status glyph box, left to right.
    pub glyphs: Vec<f32>,
    pub clock: (f32, f32),
    pub show_desktop: (f32, f32),
    /// Left edge of the clock text.
    pub clock_text_left: f32,
}

impl Layout {
    /// `clock_text_right` is where the clock text ends, `clock_w` its width.
    pub fn new(width: f32, clock_text_right: f32, clock_w: f32, icons: usize, chevron: bool, glyphs: usize) -> Layout {
        Layout::with_lang(width, clock_text_right, clock_w, icons, chevron, glyphs, 0.0)
    }

    /// The right side of a bar on another monitor, as Windows has it: the clock and the show
    /// desktop corner, without tray icons, quick settings or input indicator.
    pub fn clock_only(width: f32, clock_text_right: f32, clock_w: f32) -> Layout {
        let mut l = Layout::with_lang(width, clock_text_right, clock_w, 0, false, 0, 0.0);
        l.quick = (l.clock.0, l.clock.0);
        l
    }

    /// The same with an input indicator `lang` DIPs wide (0: none) left of the quick settings.
    pub fn with_lang(width: f32, clock_text_right: f32, clock_w: f32, icons: usize, chevron: bool, glyphs: usize, lang: f32) -> Layout {
        let lc = (clock_text_right - clock_w).round();
        let last = lc - GLYPH_TO_CLOCK - GLYPH;
        let g0 = last - GLYPH_STEP * glyphs.saturating_sub(1) as f32;
        let glyph_lefts: Vec<f32> = (0..glyphs).map(|i| g0 + GLYPH_STEP * i as f32).collect();
        let quick_left = g0 - SLOT_TO_GLYPH;
        let lang = (lang > 0.0).then_some((quick_left - lang, quick_left));
        let slots_right = lang.map_or(quick_left, |l| l.0);
        let icon_rects: Vec<(f32, f32)> =
            (0..icons).map(|i| (slots_right - TRAY_SLOT * (icons - i) as f32, slots_right - TRAY_SLOT * (icons - i - 1) as f32)).collect();
        let first = slots_right - TRAY_SLOT * icons as f32;
        Layout {
            chevron: chevron.then_some((first - TRAY_SLOT, first)),
            icons: icon_rects,
            lang,
            quick: (quick_left, lc - SLOT_TO_GLYPH),
            glyphs: glyph_lefts,
            clock: (lc - SLOT_TO_GLYPH, width - SHOW_DESKTOP_W),
            show_desktop: (width - SHOW_DESKTOP_W, width),
            clock_text_left: lc,
        }
    }

    /// Leftmost x the right side uses, so task buttons can stay clear of it.
    pub fn left(&self) -> f32 {
        self.chevron.map(|c| c.0).or(self.icons.first().map(|i| i.0)).unwrap_or(self.icons_right())
    }

    /// Where the promoted icons end: the input indicator's left edge, else the quick settings'.
    pub fn icons_right(&self) -> f32 {
        self.lang.map_or(self.quick.0, |l| l.0)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let inside = |r: (f32, f32)| x >= r.0 && x < r.1;
        if y < 0.0 {
            return None;
        }
        if inside(self.show_desktop) {
            return Some(Hit::ShowDesktop);
        }
        if inside(self.clock) {
            return Some(Hit::Clock);
        }
        if inside(self.quick) {
            return Some(Hit::QuickSettings);
        }
        if self.lang.is_some_and(inside) {
            return Some(Hit::Lang);
        }
        if let Some(i) = self.icons.iter().position(|r| inside(*r)) {
            return Some(Hit::Icon(i));
        }
        if self.chevron.is_some_and(inside) {
            return Some(Hit::Chevron);
        }
        None
    }

    pub fn speaker_at(&self, x: f32, y: f32) -> bool {
        self.glyphs.get(1).is_some_and(|left| {
            let center = left + GLYPH / 2.0;
            (center - GLYPH_STEP / 2.0..center + GLYPH_STEP / 2.0).contains(&x)
                && (BUTTON_TOP..BUTTON_TOP + BUTTON_H).contains(&y)
        })
    }

    /// The quick settings icon nearest to x: network, volume, then battery when there is one.
    pub fn quick_at(&self, x: f32) -> Quick {
        let i = self
            .glyphs
            .iter()
            .enumerate()
            .min_by(|a, b| {
                let d = |l: f32| (x - (l + GLYPH / 2.0)).abs();
                d(*a.1).total_cmp(&d(*b.1))
            })
            .map_or(0, |(i, _)| i);
        [Quick::Network, Quick::Volume, Quick::Battery][i.min(2)]
    }

    /// The (left, right) of a hit's button.
    pub fn span(&self, h: Hit) -> Option<(f32, f32)> {
        match h {
            Hit::Chevron => self.chevron,
            Hit::Icon(i) => self.icons.get(i).copied(),
            Hit::Lang => self.lang,
            Hit::QuickSettings => Some(self.quick),
            Hit::Clock => Some(self.clock),
            Hit::ShowDesktop => Some(self.show_desktop),
        }
    }
}

/// Overflow flyout grid: icons per row and the cell size, in DIPs.
pub const FLYOUT_COLS: usize = 5;
pub const FLYOUT_CELL: f32 = 40.0;
pub const FLYOUT_PAD: f32 = 12.0;

/// The flyout's size for `n` icons, (width, height) in DIPs.
pub fn flyout_size(n: usize) -> (f32, f32) {
    let cols = n.clamp(1, FLYOUT_COLS);
    let rows = n.max(1).div_ceil(FLYOUT_COLS);
    (cols as f32 * FLYOUT_CELL + 2.0 * FLYOUT_PAD, rows as f32 * FLYOUT_CELL + 2.0 * FLYOUT_PAD)
}

/// The icon cell under (x, y) in the flyout.
pub fn flyout_hit(n: usize, x: f32, y: f32) -> Option<usize> {
    let (cx, cy) = (x - FLYOUT_PAD, y - FLYOUT_PAD);
    if cx < 0.0 || cy < 0.0 || cx >= FLYOUT_COLS as f32 * FLYOUT_CELL {
        return None;
    }
    let i = (cy / FLYOUT_CELL) as usize * FLYOUT_COLS + (cx / FLYOUT_CELL) as usize;
    (i < n).then_some(i)
}

/// Top-left of cell `i` in the flyout.
pub fn flyout_cell(i: usize) -> (f32, f32) {
    (FLYOUT_PAD + (i % FLYOUT_COLS) as f32 * FLYOUT_CELL, FLYOUT_PAD + (i / FLYOUT_COLS) as f32 * FLYOUT_CELL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_mutes_the_tip_until_the_pointer_moves_on() {
        let mut muted = Some(Tip::Clock);
        assert_eq!(gate_tip(&mut muted, Some(Tip::Clock)), None, "still over the clicked clock");
        assert_eq!(gate_tip(&mut muted, Some(Tip::Clock)), None);
        assert_eq!(gate_tip(&mut muted, Some(Tip::Status)), Some(Tip::Status), "another item tips at once");
        assert_eq!(muted, None);
        assert_eq!(gate_tip(&mut muted, Some(Tip::Clock)), Some(Tip::Clock), "back on the clock after leaving it");
        let mut muted = Some(Tip::Clock);
        assert_eq!(gate_tip(&mut muted, None), None);
        assert_eq!(muted, None, "leaving the item clears the mute");
        let mut muted = tip(None, Some(0), false);
        assert_eq!(gate_tip(&mut muted, Some(Tip::Start)), None, "Start's tip stays off its open menu");
        let mut none = None;
        assert_eq!(gate_tip(&mut none, Some(Tip::Tray(1))), Some(Tip::Tray(1)));
    }

    #[test]
    fn the_clock_tip_has_the_date_then_the_local_time() {
        assert_eq!(
            clock_tip("Saturday, December 12, 2026", "Sat", "12:46 AM", false),
            "Saturday, December 12, 2026\nSat 12:46 AM (Local time)"
        );
        assert_eq!(clock_tip("samedi 12 décembre 2026", "sam.", "00:46", true), "samedi 12 décembre 2026\nsam. 00:46 (Heure locale)");
        assert_eq!(clock_tip("Saturday, December 12, 2026", "", "", false), "Saturday, December 12, 2026", "no time read: the date alone");
    }

    #[test]
    fn static_tooltips_leave_running_buttons_to_the_thumbnails() {
        assert_eq!(tip(None, Some(0), false), Some(Tip::Start));
        assert_eq!(tip(None, Some(2), true), Some(Tip::Pin(2)));
        assert_eq!(tip(None, Some(2), false), None);
        assert_eq!(tip(Some(Hit::Clock), Some(2), true), Some(Tip::Clock));
        assert_eq!(tip(Some(Hit::QuickSettings), None, false), Some(Tip::Status));
        assert_eq!(tip(Some(Hit::Icon(4)), None, false), Some(Tip::Tray(4)));
        assert_eq!(tip(Some(Hit::Chevron), None, false), None);
    }

    #[test]
    fn matches_explorer_at_100_percent() {
        // Clock ink 1200..1260 in the capture, one promoted icon, network and volume.
        let l = Layout::new(1280.0, 1261.0, 61.0, 1, true, 2);
        assert_eq!(l.glyphs, vec![1138.0, 1168.0]);
        assert_eq!(l.icons, vec![(1098.0, 1130.0)]);
        // Icon drawn 16 px centered in its slot: 1106..1122 as in the capture.
        assert_eq!((l.icons[0].0 + l.icons[0].1) / 2.0 - TRAY_ICON / 2.0, 1106.0);
        // Chevron centered at 1082 (ink 1077..1086).
        let c = l.chevron.unwrap();
        assert_eq!((c.0 + c.1) / 2.0, 1082.0);
        assert_eq!(l.hit(1110.0, 20.0), Some(Hit::Icon(0)));
        assert_eq!(l.hit(1150.0, 20.0), Some(Hit::QuickSettings));
        assert_eq!(l.hit(1230.0, 20.0), Some(Hit::Clock));
        assert_eq!(l.hit(1275.0, 20.0), Some(Hit::ShowDesktop));
        assert_eq!(l.hit(1080.0, 20.0), Some(Hit::Chevron));
        assert_eq!(l.hit(900.0, 20.0), None);
        assert_eq!(l.left(), 1066.0);
    }

    #[test]
    fn the_input_indicator_sits_between_the_icons_and_the_quick_settings() {
        // Explorer's bar at 100% with one promoted icon: icon ink 1062..1077, the indicator's
        // hover 1087..1130 with its text centered at 1108, the network glyph from 1138.
        let l = Layout::with_lang(1280.0, 1261.0, 61.0, 1, true, 2, 44.0);
        assert_eq!(l.lang, Some((1086.0, 1130.0)));
        assert_eq!(l.quick.0, 1130.0);
        assert_eq!(l.glyphs[0], 1138.0);
        assert_eq!(l.icons, vec![(1054.0, 1086.0)]);
        assert_eq!((l.icons[0].0 + l.icons[0].1) / 2.0 - TRAY_ICON / 2.0, 1062.0);
        assert_eq!(l.icons_right(), 1086.0);
        assert_eq!(l.hit(1100.0, 20.0), Some(Hit::Lang));
        assert_eq!(l.hit(1131.0, 20.0), Some(Hit::QuickSettings));
        assert_eq!(l.hit(1080.0, 20.0), Some(Hit::Icon(0)));
        assert_eq!(l.span(Hit::Lang), Some((1086.0, 1130.0)));
        assert_eq!(tip(Some(Hit::Lang), None, false), Some(Tip::Lang));
        // No indicator: the layout Explorer draws without one.
        let none = Layout::with_lang(1280.0, 1261.0, 61.0, 1, true, 2, 0.0);
        assert_eq!(none, Layout::new(1280.0, 1261.0, 61.0, 1, true, 2));
        assert_eq!(none.lang, None);
        assert_eq!(none.icons_right(), none.quick.0);
        // No promoted icon: the indicator is the left end.
        let alone = Layout::with_lang(1280.0, 1261.0, 61.0, 0, false, 2, 44.0);
        assert_eq!(alone.left(), 1086.0);
    }

    #[test]
    fn a_secondary_bar_has_the_clock_and_the_corner_only() {
        let l = Layout::clock_only(1920.0, 1901.0, 60.0);
        assert_eq!(l.hit(1919.0, 20.0), Some(Hit::ShowDesktop));
        assert_eq!(l.hit(1850.0, 20.0), Some(Hit::Clock));
        assert_eq!(l.hit(l.clock.0 - 1.0, 20.0), None);
        assert_eq!(l.left(), l.clock.0, "the buttons may use everything before it");
        assert!(l.icons.is_empty() && l.glyphs.is_empty() && l.lang.is_none() && l.chevron.is_none());
    }

    #[test]
    fn battery_shifts_left() {
        let l = Layout::new(1280.0, 1261.0, 61.0, 0, false, 3);
        assert_eq!(l.glyphs, vec![1108.0, 1138.0, 1168.0]);
        assert_eq!(l.chevron, None);
        assert_eq!(l.left(), 1100.0);
    }

    #[test]
    fn speaker_wheel_only_hits_the_speaker_cell() {
        for glyphs in [2, 3] {
            let l = Layout::new(1280.0, 1261.0, 61.0, 0, false, glyphs);
            assert!(l.speaker_at(l.glyphs[1] + GLYPH / 2.0, 24.0));
            assert!(!l.speaker_at(l.glyphs[1] + GLYPH / 2.0, -1.0));
            assert!(!l.speaker_at(l.glyphs[0] + GLYPH / 2.0, 24.0));
            assert!(!l.speaker_at(l.clock_text_left, 24.0));
            if glyphs == 3 {
                assert!(!l.speaker_at(l.glyphs[2] + GLYPH / 2.0, 24.0));
            }
        }
    }

    #[test]
    fn each_quick_settings_icon_has_its_own_menu() {
        let l = Layout::new(1280.0, 1261.0, 61.0, 1, true, 2);
        // Network glyph 1138..1154, volume 1168..1184, the button 1130..1192.
        assert_eq!(l.quick_at(1131.0), Quick::Network);
        assert_eq!(l.quick_at(1150.0), Quick::Network);
        assert_eq!(l.quick_at(1175.0), Quick::Volume);
        assert_eq!(l.quick_at(1191.0), Quick::Volume);
        let l = Layout::new(1280.0, 1261.0, 61.0, 0, false, 3);
        assert_eq!(l.quick_at(l.glyphs[0] + 8.0), Quick::Network);
        assert_eq!(l.quick_at(l.glyphs[1] + 8.0), Quick::Volume);
        assert_eq!(l.quick_at(l.glyphs[2] + 8.0), Quick::Battery);
    }

    #[test]
    fn flyout_grid() {
        assert_eq!(flyout_size(3), (144.0, 64.0));
        assert_eq!(flyout_size(7), (224.0, 104.0));
        assert_eq!(flyout_hit(7, 13.0, 13.0), Some(0));
        assert_eq!(flyout_hit(7, 13.0 + 40.0, 13.0 + 40.0), Some(6));
        assert_eq!(flyout_hit(7, 13.0 + 80.0, 13.0 + 40.0), None);
        assert_eq!(flyout_cell(6), (52.0, 52.0));
    }
}
