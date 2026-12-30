//! The options of Windows 11 Settings > Personalization > Taskbar that explorust honours, kept
//! where Windows keeps them so a return to Explorer keeps every choice. Pure mapping: the window
//! code reads and writes the registry values these entries name.

/// The registry value behind one option, all under `HKCU`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    /// `Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced`, a DWORD.
    Advanced(&'static str),
    /// `...\Explorer\Advanced\TaskbarDeveloperSettings`, a DWORD.
    Developer(&'static str),
    /// `...\Explorer\StuckRects3` `Settings`, byte 8 bit 0 (auto-hide).
    AutoHide,
    /// explorust's own language ([`render::lang`]), a text: 1 is "en", 2 is "fr", none is automatic.
    Language,
}

pub const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
pub const DEVELOPER: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings";
pub const STUCK_RECTS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3";

impl Store {
    /// Key path and value name.
    pub fn location(self) -> (&'static str, &'static str) {
        match self {
            Store::Advanced(name) => (ADVANCED, name),
            Store::Developer(name) => (DEVELOPER, name),
            Store::AutoHide => (STUCK_RECTS, "Settings"),
            Store::Language => (render::lang::PATH, render::lang::VALUE),
        }
    }
}

/// One choice of a row: the DWORD Windows stores, English and French labels.
pub type Choice = (u32, &'static str, &'static str);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// On is any non-zero value, Windows writes 1 and 0.
    Toggle,
    Choices(&'static [Choice]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub en: &'static str,
    pub fr: &'static str,
    pub store: Store,
    pub kind: Kind,
    /// What Windows applies when the value is missing.
    pub default: u32,
}

const fn toggle(en: &'static str, fr: &'static str, store: Store, default: u32) -> Item {
    Item { en, fr, store, kind: Kind::Toggle, default }
}

const fn choices(en: &'static str, fr: &'static str, store: Store, list: &'static [Choice], default: u32) -> Item {
    Item { en, fr, store, kind: Kind::Choices(list), default }
}

/// The rows of the Taskbar page, by index.
pub const ALIGN: u8 = 0;
pub const HIDE: u8 = 1;
pub const BADGES: u8 = 2;
pub const FLASH: u8 = 3;
pub const CORNER: u8 = 4;
pub const RECENT: u8 = 5;
pub const END_TASK: u8 = 6;
pub const DISPLAYS: u8 = 7;
pub const EACH_APP: u8 = 8;
/// The one row of the page of explorust itself.
pub const LANGUAGE: u8 = 9;
/// How many rows have a stored value.
pub const ROWS: u8 = 10;

pub const TASKBAR: [Item; 9] = [
    choices("Icons", "Icônes", Store::Advanced("TaskbarAl"), &[(0, "Left", "À gauche"), (1, "Center", "Au centre")], 1),
    toggle("Hide automatically", "Masquer automatiquement", Store::AutoHide, 0),
    toggle("Badges on apps", "Badges sur les applications", Store::Advanced("TaskbarBadges"), 1),
    toggle("Flash apps that need attention", "Clignotement des applications en attente", Store::Advanced("TaskbarFlashing"), 1),
    toggle("Far corner shows the desktop", "Le coin de la barre affiche le bureau", Store::Advanced("TaskbarSd"), 1),
    toggle("Recent files on right-click", "Fichiers récents au clic droit", Store::Advanced("Start_TrackDocs"), 1),
    toggle("End task on right-click", "Terminer la tâche au clic droit", Store::Developer("TaskbarEndTask"), 0),
    toggle("On every display", "Sur tous les écrans", Store::Advanced("MMTaskbarEnabled"), 0),
    choices(
        "Apps are shown on",
        "Applications affichées sur",
        Store::Advanced("MMTaskbarMode"),
        &[
            (0, "Every taskbar", "Toutes les barres"),
            (1, "Main and their display", "Principale et leur écran"),
            (2, "Their display", "Leur écran"),
        ],
        0,
    ),
];

/// A language keeps its own name in the other one.
const LANGUAGE_ROW: Item =
    choices("Language", "Langue", Store::Language, &[(0, "Automatic", "Automatique"), (1, "English", "English"), (2, "Français", "Français")], 0);

/// The row `id`, None past the last one.
pub fn item(id: u8) -> Option<Item> {
    if id == LANGUAGE { Some(LANGUAGE_ROW) } else { TASKBAR.get(id as usize).copied() }
}

/// What the registry stores for a choice of [`Store::Language`], None for automatic.
pub fn language_name(value: u32) -> Option<&'static str> {
    match value {
        1 => Some("en"),
        2 => Some("fr"),
        _ => None,
    }
}

/// The choice a stored text stands for.
pub fn language_value(name: &str) -> Option<u32> {
    (1..=2).find(|&value| language_name(value).is_some_and(|n| n.eq_ignore_ascii_case(name)))
}

/// Whether a row is shown: the choice of a bar for each app only means something once every
/// display has one.
pub fn shown(id: u8, values: &[Option<u32>]) -> bool {
    id != EACH_APP || on(DISPLAYS, values)
}

/// Whether the switch of row `id` is on, `values` holding the stored DWORDs of the rows.
pub fn on(id: u8, values: &[Option<u32>]) -> bool {
    item(id).is_some_and(|item| is_on(values.get(id as usize).copied().flatten(), item.default))
}

/// The choice picked in row `id` (0 for a switch).
pub fn picked(id: u8, values: &[Option<u32>]) -> usize {
    match item(id) {
        Some(Item { kind: Kind::Choices(list), default, .. }) => choice_index(list, values.get(id as usize).copied().flatten(), default),
        _ => 0,
    }
}

/// A toggle's state from its stored DWORD (missing: Windows' default).
pub fn is_on(raw: Option<u32>, default: u32) -> bool {
    raw.unwrap_or(default) != 0
}

/// The DWORD Windows writes for a toggle.
pub fn toggle_value(on: bool) -> u32 {
    u32::from(on)
}

/// The choice a stored DWORD selects (an unknown value shows the default entry).
pub fn choice_index(list: &[Choice], raw: Option<u32>, default: u32) -> usize {
    let value = raw.unwrap_or(default);
    list.iter()
        .position(|c| c.0 == value)
        .or_else(|| list.iter().position(|c| c.0 == default))
        .unwrap_or(0)
}

/// StuckRects3 `Settings`: auto-hide is bit 0 of byte 8 (Windows writes 3 on, 2 off).
pub fn autohide(stuck_rects: &[u8]) -> bool {
    stuck_rects.get(8).is_some_and(|v| v & 1 != 0)
}

/// The StuckRects3 blob with auto-hide set, every other byte kept; None when the blob is too short.
pub fn with_autohide(stuck_rects: &[u8], on: bool) -> Option<Vec<u8>> {
    let mut out = stuck_rects.to_vec();
    let b = out.get_mut(8)?;
    *b = if on { *b | 1 } else { *b & !1 };
    Some(out)
}

/// StuckRects3 `Settings` as Windows 11 writes it for a bottom taskbar (48 bytes on 26H2, read in
/// a guest on build 26300): size 0x30, version -2, flags (byte 8: 2, or 3 with auto-hide), edge 3
/// (bottom), the bar's minimum size, its rect on the primary monitor, the DPI and 1. Explorer
/// recomputes the rect at its next start.
pub fn default_stuck_rects(screen: (i32, i32), dpi: u32, on: bool) -> Vec<u8> {
    let h = (48 * dpi.max(96) / 96) as i32;
    let (w, sh) = screen;
    let fields: [i32; 12] = [0x30, -2, if on { 3 } else { 2 }, 3, h, h, 0, sh - h, w, sh, dpi.max(96) as i32, 1];
    fields.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// The StuckRects3 blob to store for the auto-hide toggle: the current one with bit 0 of byte 8
/// set or cleared, or Windows' default layout when the value is missing, too short or cut short.
pub fn autohide_blob(current: Option<&[u8]>, on: bool, screen: (i32, i32), dpi: u32) -> Vec<u8> {
    current.filter(|b| whole_layout(b)).and_then(|b| with_autohide(b, on)).unwrap_or_else(|| default_stuck_rects(screen, dpi, on))
}

/// A StuckRects3 value whose leading size field matches its length and reaches the flags byte.
/// A cut value keeps its size field, so writing it back with only the flag changed would store
/// a layout Explorer cannot read.
fn whole_layout(b: &[u8]) -> bool {
    b.get(..4).map(|n| u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize).is_some_and(|n| n == b.len() && n >= 9)
}

/// The value a toggle row stores after a click.
pub fn flipped(raw: Option<u32>, default: u32) -> u32 {
    toggle_value(!is_on(raw, default))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(name: &str) -> Item {
        *TASKBAR.iter().find(|i| i.store.location().1 == name).unwrap()
    }

    #[test]
    fn toggles_read_windows_defaults_and_write_one_or_zero() {
        let badges = find("TaskbarBadges");
        assert!(is_on(None, badges.default));
        assert!(!is_on(Some(0), badges.default));
        assert!(is_on(Some(1), badges.default));
        assert_eq!(flipped(None, badges.default), 0);
        assert_eq!(flipped(Some(0), badges.default), 1);
        let end = find("TaskbarEndTask");
        assert!(!is_on(None, end.default));
        assert_eq!(end.store.location().0, DEVELOPER);
        assert_eq!(flipped(None, end.default), 1);
    }

    #[test]
    fn choices_map_windows_values() {
        let al = find("TaskbarAl");
        let Kind::Choices(list) = al.kind else { panic!() };
        assert_eq!(list[choice_index(list, None, al.default)].1, "Center");
        assert_eq!(list[choice_index(list, Some(0), al.default)].1, "Left");
        let mode = find("MMTaskbarMode");
        let Kind::Choices(list) = mode.kind else { panic!() };
        assert_eq!(list[choice_index(list, Some(2), mode.default)].1, "Their display");
        assert_eq!(list[choice_index(list, Some(9), mode.default)].1, "Every taskbar", "an unknown value shows the default");
    }

    #[test]
    fn the_named_rows_are_the_values_they_say() {
        for (id, name) in [
            (ALIGN, "TaskbarAl"),
            (HIDE, "Settings"),
            (BADGES, "TaskbarBadges"),
            (FLASH, "TaskbarFlashing"),
            (CORNER, "TaskbarSd"),
            (RECENT, "Start_TrackDocs"),
            (END_TASK, "TaskbarEndTask"),
            (DISPLAYS, "MMTaskbarEnabled"),
            (EACH_APP, "MMTaskbarMode"),
        ] {
            assert_eq!(TASKBAR[id as usize].store.location().1, name);
        }
    }

    #[test]
    fn the_language_row_stores_what_every_program_reads() {
        let row = item(LANGUAGE).unwrap();
        assert_eq!(row.store.location(), (r"Software\explorust", "Language"));
        assert_eq!(picked(LANGUAGE, &[None; ROWS as usize]), 0, "automatic until one is picked");
        let Kind::Choices(list) = row.kind else { panic!() };
        assert_eq!(list.iter().map(|c| (c.1, c.2)).collect::<Vec<_>>(), [("Automatic", "Automatique"), ("English", "English"), ("Français", "Français")]);
        let (english, french) = (0x0409, 0x040C);
        for (value, over_english, over_french) in [(0, false, true), (1, false, false), (2, true, true)] {
            let name = language_name(value);
            assert_eq!(render::lang::french_for(name, english), over_english);
            assert_eq!(render::lang::french_for(name, french), over_french);
            assert_eq!(name.and_then(language_value).unwrap_or(0), value);
        }
        assert_eq!(language_value("de"), None);
        assert!(item(ROWS).is_none() && (0..ROWS).all(|id| item(id).is_some()));
    }

    #[test]
    fn the_bar_of_each_app_is_asked_only_when_every_display_has_one() {
        let mut values = vec![None; TASKBAR.len()];
        assert!(!shown(EACH_APP, &values), "Windows' default is one bar");
        values[DISPLAYS as usize] = Some(1);
        assert!((0..TASKBAR.len() as u8).all(|id| shown(id, &values)));
        values[EACH_APP as usize] = Some(2);
        assert_eq!(picked(EACH_APP, &values), 2);
        assert_eq!(picked(ALIGN, &values), 1);
    }

    #[test]
    fn auto_hide_flips_only_bit_zero_of_byte_eight() {
        let mut blob = vec![0x30, 0, 0, 0, 0xfe, 0xff, 0xff, 0xff, 2, 3, 0, 0, 3, 0];
        let on = with_autohide(&blob, true).unwrap();
        assert!(autohide(&on));
        assert_eq!(on[8], 3);
        blob[8] = 3;
        assert_eq!(on, blob);
        let off = with_autohide(&on, false).unwrap();
        assert_eq!(off[8], 2);
        assert!(!autohide(&off));
        assert_eq!(&off[..8], &on[..8]);
        assert_eq!(&off[9..], &on[9..]);
        assert_eq!(with_autohide(&[0; 4], true), None);
    }

    #[test]
    fn auto_hide_writes_windows_layout_when_stuck_rects_is_missing_or_short() {
        // StuckRects3 Settings read in the guest (1280x800 at 96 DPI, auto-hide off).
        let g1: [u8; 48] = [
            0x30, 0, 0, 0, 0xFE, 0xFF, 0xFF, 0xFF, 2, 0, 0, 0, 3, 0, 0, 0, 0x30, 0, 0, 0, 0x30, 0, 0, 0, 0, 0, 0, 0, 0xF0, 2, 0,
            0, 0, 5, 0, 0, 0x20, 3, 0, 0, 0x60, 0, 0, 0, 1, 0, 0, 0,
        ];
        assert_eq!(default_stuck_rects((1280, 800), 96, false), g1);
        let on = autohide_blob(None, true, (1280, 800), 96);
        assert_eq!(on.len(), 48);
        assert!(autohide(&on));
        assert_eq!(&on[..8], &g1[..8]);
        assert_eq!(&on[9..], &g1[9..]);
        assert_eq!(autohide_blob(Some(&[0x30, 0, 0]), true, (1280, 800), 96), on, "short value replaced");
        let off = autohide_blob(Some(&on), false, (1280, 800), 96);
        assert_eq!(off, g1, "a valid value keeps every other byte");
        // A value cut short: its size field says 48 but fewer bytes follow.
        for len in 9..48 {
            assert_eq!(autohide_blob(Some(&g1[..len]), true, (1280, 800), 96), on, "{len} bytes replaced by the full layout");
        }
        // Another valid size (an older 40-byte layout) is kept as it is, flag aside.
        let mut older = g1[..40].to_vec();
        older[0] = 40;
        let flipped = autohide_blob(Some(&older), true, (1280, 800), 96);
        assert_eq!(flipped.len(), 40);
        assert!(autohide(&flipped));
        assert_eq!(&flipped[9..], &older[9..]);
        // 2560x1440 at 150 %: a 72 px bar from y 1368.
        let big = default_stuck_rects((2560, 1440), 144, true);
        assert_eq!(big[16..20], 72i32.to_le_bytes());
        assert_eq!(big[24..40], [0, 0, 0, 0, 0x58, 5, 0, 0, 0, 0x0A, 0, 0, 0xA0, 5, 0, 0][..]);
        assert_eq!(big[40..44], 144i32.to_le_bytes());
    }

    #[test]
    fn every_shown_option_names_one_value() {
        let mut seen = Vec::new();
        for item in &TASKBAR {
            let loc = item.store.location();
            assert!(!seen.contains(&loc), "{loc:?} twice");
            seen.push(loc);
            assert!(!item.en.is_empty() && !item.fr.is_empty());
            if let Kind::Choices(list) = item.kind {
                assert!(list.iter().any(|c| c.0 == item.default), "{} default", item.en);
            }
        }
    }
}
