//! The Taskbar and Start options of Windows 11 Settings > Personalization, kept where Windows
//! keeps them so a return to Explorer keeps every choice. Pure mapping: the window code reads
//! and writes the registry values these entries name.

/// The registry value behind one option, all under `HKCU`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    /// `Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced`, a DWORD.
    Advanced(&'static str),
    /// `...\Explorer\Advanced\TaskbarDeveloperSettings`, a DWORD.
    Developer(&'static str),
    /// `Software\Microsoft\Windows\CurrentVersion\Search`, a DWORD.
    Search(&'static str),
    /// `...\Explorer\StuckRects3` `Settings`, byte 8 bit 0 (auto-hide).
    AutoHide,
}

pub const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
pub const DEVELOPER: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings";
pub const SEARCH: &str = r"Software\Microsoft\Windows\CurrentVersion\Search";
pub const STUCK_RECTS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3";

impl Store {
    /// Key path and value name.
    pub fn location(self) -> (&'static str, &'static str) {
        match self {
            Store::Advanced(name) => (ADVANCED, name),
            Store::Developer(name) => (DEVELOPER, name),
            Store::Search(name) => (SEARCH, name),
            Store::AutoHide => (STUCK_RECTS, "Settings"),
        }
    }
}

/// One choice of a drop-down: the DWORD Windows stores, English and French labels.
pub type Choice = (u32, &'static str, &'static str);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// On is any non-zero value, Windows writes 1 and 0.
    Toggle,
    Choices(&'static [Choice]),
}

/// Whether explorust honours the option today.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Works,
    /// Shown greyed with an "i" saying it is coming.
    Coming,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub en: &'static str,
    pub fr: &'static str,
    pub store: Store,
    pub kind: Kind,
    /// What Windows applies when the value is missing.
    pub default: u32,
    pub status: Status,
}

/// A titled group of rows, like Windows' expanders.
pub struct Section {
    pub en: &'static str,
    pub fr: &'static str,
    pub items: &'static [Item],
}

const fn toggle(en: &'static str, fr: &'static str, store: Store, default: u32, status: Status) -> Item {
    Item { en, fr, store, kind: Kind::Toggle, default, status }
}

const fn choices(en: &'static str, fr: &'static str, store: Store, list: &'static [Choice], default: u32, status: Status) -> Item {
    Item { en, fr, store, kind: Kind::Choices(list), default, status }
}

use Status::{Coming, Works};

const SEARCH_MODES: &[Choice] = &[
    (0, "Hide", "Masquer"),
    (1, "Search icon only", "Icône de recherche uniquement"),
    (3, "Search icon and label", "Icône et étiquette de recherche"),
    (2, "Search box", "Zone de recherche"),
];
const ALIGNMENT: &[Choice] = &[(0, "Left", "Gauche"), (1, "Center", "Centre")];
const MULTI_MODE: &[Choice] = &[
    (0, "All taskbars", "Toutes les barres des tâches"),
    (1, "Main taskbar and taskbar where window is open", "Barre des tâches principale et barre des tâches où la fenêtre est ouverte"),
    (2, "Taskbar where window is open", "Barre des tâches où la fenêtre est ouverte"),
];
const COMBINE: &[Choice] = &[
    (0, "Always", "Toujours"),
    (1, "When taskbar is full", "Quand la barre des tâches est pleine"),
    (2, "Never", "Jamais"),
];
const SMALL_BUTTONS: &[Choice] = &[
    (1, "Always", "Toujours"),
    (2, "When taskbar is full", "Quand la barre des tâches est pleine"),
    (0, "Never", "Jamais"),
];
const START_LAYOUT: &[Choice] = &[
    (1, "More pins", "Plus d’épingles"),
    (0, "Default", "Par défaut"),
    (2, "More recommendations", "Plus de recommandations"),
];

pub const TASKBAR: &[Section] = &[
    Section {
        en: "Taskbar items",
        fr: "Éléments de la barre des tâches",
        items: &[
            choices("Search", "Rechercher", Store::Search("SearchboxTaskbarMode"), SEARCH_MODES, 2, Coming),
            toggle("Task view", "Vue des tâches", Store::Advanced("ShowTaskViewButton"), 1, Coming),
            toggle("Widgets", "Widgets", Store::Advanced("TaskbarDa"), 1, Coming),
        ],
    },
    Section {
        en: "Taskbar behaviors",
        fr: "Comportements de la barre des tâches",
        items: &[
            choices("Taskbar icon alignment", "Alignement des icônes de la barre des tâches", Store::Advanced("TaskbarAl"), ALIGNMENT, 1, Works),
            toggle("Automatically hide the taskbar", "Masquer automatiquement la barre des tâches", Store::AutoHide, 0, Works),
            toggle("Show badges on taskbar apps", "Afficher les badges sur les applications de la barre des tâches", Store::Advanced("TaskbarBadges"), 1, Works),
            toggle("Show flashing on taskbar apps", "Afficher le clignotement sur les applications de la barre des tâches", Store::Advanced("TaskbarFlashing"), 1, Works),
            toggle("Show my taskbar on all displays", "Afficher ma barre des tâches sur tous les écrans", Store::Advanced("MMTaskbarEnabled"), 0, Coming),
            choices(
                "When using multiple displays, show my taskbar apps on",
                "Lors de l’utilisation de plusieurs écrans, afficher mes applications de barre des tâches sur",
                Store::Advanced("MMTaskbarMode"),
                MULTI_MODE,
                0,
                Coming,
            ),
            toggle(
                "Select the far corner of the taskbar to show the desktop",
                "Sélectionner le coin éloigné de la barre des tâches pour afficher le bureau",
                Store::Advanced("TaskbarSd"),
                1,
                Works,
            ),
            choices(
                "Combine taskbar buttons and hide labels",
                "Combiner les boutons de la barre des tâches et masquer les étiquettes",
                Store::Advanced("TaskbarGlomLevel"),
                COMBINE,
                0,
                Coming,
            ),
            choices(
                "Combine taskbar buttons and hide labels on other taskbars",
                "Combiner les boutons et masquer les étiquettes sur les autres barres des tâches",
                Store::Advanced("MMTaskbarGlomLevel"),
                COMBINE,
                0,
                Coming,
            ),
            choices(
                "Show smaller app icons",
                "Afficher des icônes d’application plus petites",
                Store::Advanced("IconSizePreference"),
                SMALL_BUTTONS,
                2,
                Coming,
            ),
            toggle("End task (right-click a taskbar app)", "Terminer la tâche (clic droit sur une application de la barre des tâches)", Store::Developer("TaskbarEndTask"), 0, Works),
        ],
    },
];

pub const START: &[Section] = &[Section {
    en: "Start",
    fr: "Démarrer",
    items: &[
        choices("Layout", "Disposition", Store::Advanced("Start_Layout"), START_LAYOUT, 0, Coming),
        toggle("Show most used apps", "Afficher les applications les plus utilisées", Store::Advanced("Start_TrackProgs"), 1, Coming),
        toggle(
            "Show recommended files in Start, recent files in File Explorer, and items in Jump Lists",
            "Afficher les fichiers recommandés dans Démarrer, les fichiers récents dans l’Explorateur de fichiers et les éléments des listes de raccourcis",
            Store::Advanced("Start_TrackDocs"),
            1,
            Works,
        ),
        toggle(
            "Show recommendations for tips, shortcuts, new apps, and more",
            "Afficher des recommandations pour des conseils, des raccourcis, de nouvelles applications, etc.",
            Store::Advanced("Start_IrisRecommendations"),
            1,
            Coming,
        ),
        toggle("Show account-related notifications", "Afficher les notifications liées au compte", Store::Advanced("Start_AccountNotifications"), 1, Coming),
    ],
}];

/// A toggle's state from its stored DWORD (missing: Windows' default).
pub fn is_on(raw: Option<u32>, default: u32) -> bool {
    raw.unwrap_or(default) != 0
}

/// The DWORD Windows writes for a toggle.
pub fn toggle_value(on: bool) -> u32 {
    u32::from(on)
}

/// The drop-down entry a stored DWORD selects (an unknown value shows the default entry).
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

/// Shown and working counts over pages.
pub fn counts(pages: &[&[Section]]) -> (usize, usize) {
    let items = pages.iter().flat_map(|p| p.iter()).flat_map(|s| s.items.iter());
    items.fold((0, 0), |(works, shown), i| (works + usize::from(i.status == Works), shown + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(pages: &[Section], name: &str) -> Item {
        *pages.iter().flat_map(|s| s.items.iter()).find(|i| i.store.location().1 == name || i.en == name).unwrap()
    }

    #[test]
    fn toggles_read_windows_defaults_and_write_one_or_zero() {
        let badges = find(TASKBAR, "TaskbarBadges");
        assert!(is_on(None, badges.default));
        assert!(!is_on(Some(0), badges.default));
        assert!(is_on(Some(1), badges.default));
        assert_eq!(flipped(None, badges.default), 0);
        assert_eq!(flipped(Some(0), badges.default), 1);
        let end = find(TASKBAR, "TaskbarEndTask");
        assert!(!is_on(None, end.default));
        assert_eq!(end.store.location().0, DEVELOPER);
        assert_eq!(flipped(None, end.default), 1);
    }

    #[test]
    fn choices_map_windows_values() {
        let al = find(TASKBAR, "TaskbarAl");
        let Kind::Choices(list) = al.kind else { panic!() };
        assert_eq!(list[choice_index(list, None, al.default)].1, "Center");
        assert_eq!(list[choice_index(list, Some(0), al.default)].1, "Left");
        let search = find(TASKBAR, "SearchboxTaskbarMode");
        assert_eq!(search.store.location().0, SEARCH);
        let Kind::Choices(list) = search.kind else { panic!() };
        assert_eq!(list[choice_index(list, Some(3), search.default)].1, "Search icon and label");
        assert_eq!(list[choice_index(list, Some(9), search.default)].1, "Search box");
        let glom = find(TASKBAR, "TaskbarGlomLevel");
        let Kind::Choices(list) = glom.kind else { panic!() };
        assert_eq!(list[choice_index(list, Some(2), glom.default)].0, 2);
        let layout = find(START, "Start_Layout");
        let Kind::Choices(list) = layout.kind else { panic!() };
        assert_eq!(list[choice_index(list, None, layout.default)].1, "Default");
        assert_eq!(list[choice_index(list, Some(1), layout.default)].1, "More pins");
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
        for item in TASKBAR.iter().chain(START).flat_map(|s| s.items.iter()) {
            let loc = item.store.location();
            assert!(!seen.contains(&loc), "{loc:?} twice");
            seen.push(loc);
            assert!(!item.en.is_empty() && !item.fr.is_empty());
            if let Kind::Choices(list) = item.kind {
                assert!(list.iter().any(|c| c.0 == item.default), "{} default", item.en);
            }
        }
        assert_eq!(counts(&[TASKBAR, START]), (7, 19));
    }
}
