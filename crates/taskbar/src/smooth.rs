//! Smooth (github.com/fursonek/smooth), a bar that takes the taskbar's place, runs over explorust:
//! what its settings say about the strip it needs and the keys it answers. Pure logic; finding it
//! is in `win::smooth`.

use crate::appbar::Rect;
use bus::yielded;

/// The strip Smooth keeps maximized windows off, at 100 %.
const STRIP: f32 = 58.0;

/// The settings that matter here, from Smooth's `config.toml`. A missing or unreadable value has
/// Smooth's own default.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    /// It takes the taskbar's place. Off, it is a window like another beside the bar.
    pub replace_taskbar: bool,
    win_key: bool,
    alt_tab: bool,
    clips_key: bool,
    /// Its interface size, on top of the display's scale.
    size: f32,
    top: bool,
    always_shown: bool,
    reserve_space: bool,
    all_screens: bool,
    notifications: bool,
    clipboard: bool,
    /// It leaves the keys to a fullscreen game.
    step_aside: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            replace_taskbar: true,
            win_key: true,
            alt_tab: true,
            clips_key: true,
            size: 1.0,
            top: false,
            always_shown: true,
            reserve_space: true,
            all_screens: true,
            notifications: true,
            clipboard: true,
            step_aside: true,
        }
    }
}

impl Config {
    /// Reads the file Smooth writes: one `key = value` a line under `[section]` headers.
    pub fn parse(text: &str) -> Config {
        let mut c = Config::default();
        let mut section = "";
        for line in text.lines().map(str::trim) {
            if let Some(header) = line.strip_prefix('[') {
                section = header.split(']').next().unwrap_or("").trim();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let flag = |field: &mut bool| match value.split('#').next().map(str::trim) {
                Some("true") => *field = true,
                Some("false") => *field = false,
                _ => {}
            };
            // The text between the first pair of quotes, of either kind.
            let word = value.trim().split(['"', '\'']).nth(1).unwrap_or("");
            match (section, key.trim()) {
                ("general", "replace_taskbar") => flag(&mut c.replace_taskbar),
                ("general", "win_key") => flag(&mut c.win_key),
                ("general", "alt_tab") => flag(&mut c.alt_tab),
                ("general", "clips_key") => flag(&mut c.clips_key),
                ("general", "size") => {
                    c.size = match word {
                        "small" => 0.88,
                        "large" => 1.14,
                        "larger" => 1.3,
                        _ => 1.0,
                    }
                }
                ("bar", "edge") => c.top = word == "top",
                ("bar", "hide") => c.always_shown = !matches!(word, "covered" | "always"),
                ("bar", "reserve_space") => flag(&mut c.reserve_space),
                ("bar", "all_screens") => flag(&mut c.all_screens),
                ("home", "notifications") => flag(&mut c.notifications),
                ("feeds", "clipboard") => flag(&mut c.clipboard),
                ("games", "step_aside") => flag(&mut c.step_aside),
                _ => {}
            }
        }
        c
    }

    /// The strip Smooth's bar needs on `monitor`, as tall as the one it asks Windows for, to the
    /// pixel: it asks again as long as the work area covers less. Empty, on the bottom edge, when
    /// it has no bar there or lets windows cover it.
    pub fn strip(&self, monitor: Rect, dpi: u32, primary: bool) -> Rect {
        let shown = self.always_shown && self.reserve_space && (primary || self.all_screens);
        let height = if shown { (STRIP * (dpi as f32 / 96.0 * self.size)).round() as i32 } else { 0 };
        if self.top && height > 0 {
            Rect { bottom: monitor.top + height, ..monitor }
        } else {
            Rect { top: monitor.bottom - height, ..monitor }
        }
    }

    /// The keys Smooth answers (`bus::yielded`). `game`: one is fullscreen in front.
    pub fn keys(&self, game: bool) -> u32 {
        let playing = game && self.step_aside;
        let mut keys = 0;
        let mut add = |on: bool, key| if on { keys |= key };
        add(self.win_key, yielded::WIN_TAP);
        add(self.win_key && !playing, yielded::WIN_CHORDS);
        add(self.win_key && self.notifications && !playing, yielded::NOTIFICATIONS);
        add(self.clips_key && self.clipboard && !playing, yielded::CLIPBOARD);
        add(self.alt_tab, yielded::ALT_TAB);
        keys
    }
}

/// What the taskbar publishes for a Smooth that runs (`bus::yielded`). `in_place`: its bar has the
/// taskbar's place. Without the place it means to have it is only being tried out, or not up yet,
/// and answers no key.
pub fn left_to(config: &Config, in_place: bool, game: bool) -> u32 {
    let keys = if in_place || !config.replace_taskbar { config.keys(game) } else { 0 };
    keys | if in_place { yielded::BAR_ASIDE } else { 0 }
}

/// Whether the bar still leaves its place to a Smooth that starts with the session. `was_seen`: it
/// ran at the last look. `now`: it runs, and whether its bar has the place.
pub fn still_expected(expected: bool, was_seen: bool, now: Option<bool>, config: &Config) -> bool {
    expected
        && match now {
            None => !was_seen,
            Some(in_place) => !in_place && config.replace_taskbar,
        }
}

/// Whether Smooth takes a fullscreen window of the program at `exe` for a game: Steam's folder, or
/// `listed`, the ones Windows has seen. The games added by hand in its settings are not read.
pub fn is_game(exe: &str, mut listed: impl Iterator<Item = String>) -> bool {
    exe.to_lowercase().contains(r"\steamapps\common\") || listed.any(|path| path.eq_ignore_ascii_case(exe))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: Rect = Rect { left: -1440, top: -200, right: 0, bottom: 2360 };
    const ALL: u32 = yielded::WIN_TAP | yielded::WIN_CHORDS | yielded::NOTIFICATIONS | yielded::CLIPBOARD | yielded::ALT_TAB;

    #[test]
    fn a_missing_file_or_value_means_smooths_defaults() {
        assert_eq!(Config::parse(""), Config::default());
        let broken = "[general]\nwin_key = \"lots\"\nsize = \"gigantic\"\n[bar]\nedge = 3\norder = [\n    \"apps\",\n]\n";
        assert_eq!(Config::parse(broken), Config::default());
    }

    #[test]
    fn reads_the_file_smooth_writes() {
        let text = "[general]\nlanguage = \"auto\"\nsize = \"large\"\nreplace_taskbar = false\nwin_key = false # by hand\n\n\
                    [look]\nedge = \"top\"\n\n[bar]\nedge = \"top\"\nhide = 'covered'\nall_screens = false\n\n[bar.icons]\nhide = \"never\"\n\n\
                    [home]\nnotifications = false\n\n[feeds]\nclipboard = false\n";
        let want = Config {
            size: 1.14, replace_taskbar: false, win_key: false, top: true, always_shown: false, all_screens: false,
            notifications: false, clipboard: false, ..Config::default()
        };
        assert_eq!(Config::parse(text), want);
    }

    #[test]
    fn the_strip_follows_its_edge_the_scale_and_the_size() {
        let c = Config::default();
        assert_eq!(c.strip(MONITOR, 96, true), Rect { top: 2302, ..MONITOR });
        assert_eq!(c.strip(MONITOR, 144, false), Rect { top: 2360 - 87, ..MONITOR });
        assert_eq!(Config { size: 1.14, ..c }.strip(MONITOR, 192, true), Rect { top: 2360 - 132, ..MONITOR });
        assert_eq!(Config { top: true, ..c }.strip(MONITOR, 96, true), Rect { bottom: -142, ..MONITOR });
    }

    #[test]
    fn a_bar_that_is_not_there_or_can_be_covered_needs_no_strip() {
        let none = Rect { top: MONITOR.bottom, ..MONITOR };
        let c = Config::default();
        for c in [Config { always_shown: false, ..c }, Config { reserve_space: false, ..c }, Config { reserve_space: false, top: true, ..c }] {
            assert_eq!(c.strip(MONITOR, 96, true), none, "{c:?}");
            assert_eq!(MONITOR.less(c.strip(MONITOR, 96, true)), MONITOR);
        }
        let main = Config { all_screens: false, ..c };
        assert_eq!(main.strip(MONITOR, 96, false), none);
        assert_ne!(main.strip(MONITOR, 96, true), none);
    }

    #[test]
    fn a_video_or_a_browser_in_fullscreen_is_no_game() {
        let listed = || [r"C:\Games\Quake\quake.exe".to_string()].into_iter();
        assert!(!is_game(r"C:\Program Files\Browser\browser.exe", listed()));
        assert!(!is_game("", listed()));
        assert!(is_game(r"c:\games\quake\QUAKE.EXE", listed()));
        assert!(is_game(r"D:\Steam\SteamApps\common\Game\game.exe", listed()));
    }

    #[test]
    fn the_bar_is_aside_even_with_every_key_kept() {
        let c = Config::default();
        let kept = Config { win_key: false, clipboard: false, alt_tab: false, ..c };
        assert_eq!(left_to(&kept, true, false), yielded::BAR_ASIDE);
        assert_eq!(left_to(&c, true, false), ALL | yielded::BAR_ASIDE);
        assert_eq!(left_to(&c, true, true), c.keys(true) | yielded::BAR_ASIDE, "a game does not bring the bar back");
        assert_eq!(left_to(&c, false, false), 0, "without the place it means to have, it is not up yet");
        assert_eq!(left_to(&Config { replace_taskbar: false, ..c }, false, false), ALL, "beside the bar it has its keys alone");
        assert_eq!(ALL & yielded::BAR_ASIDE, 0);
    }

    #[test]
    fn the_place_is_kept_until_smooth_has_it_or_goes() {
        let c = Config::default();
        assert!(still_expected(true, false, None, &c), "not started yet");
        assert!(still_expected(true, false, Some(false), &c), "started, its bar is not up yet");
        assert!(still_expected(true, true, Some(false), &c));
        assert!(!still_expected(true, true, Some(true), &c), "it has the place: nothing to wait for");
        assert!(!still_expected(true, true, None, &c), "it ended before its bar was up");
        assert!(!still_expected(true, false, Some(false), &Config { replace_taskbar: false, ..c }), "it runs beside the bar");
        assert!(!still_expected(false, false, None, &c));
    }

    #[test]
    fn only_the_keys_smooth_answers_are_left_to_it() {
        let c = Config::default();
        assert_eq!(c.keys(false), ALL);
        assert_eq!(c.keys(true), yielded::WIN_TAP | yielded::ALT_TAB, "a game keeps the others");
        assert_eq!(Config { step_aside: false, ..c }.keys(true), ALL);
        assert_eq!(Config { win_key: false, ..c }.keys(false), yielded::CLIPBOARD | yielded::ALT_TAB);
        assert_eq!(Config { clipboard: false, notifications: false, ..c }.keys(false), yielded::WIN_TAP | yielded::WIN_CHORDS | yielded::ALT_TAB);
        assert_eq!(Config { win_key: false, alt_tab: false, clips_key: false, ..c }.keys(false), 0);
    }
}
