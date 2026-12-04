//! The Win+X menu (also a right-click on Start) as data: Windows 11's items in its order, their
//! labels in English and French with access keys (Windows' own strings: twinui.pcshell.dll and
//! ShutdownUX.dll), and what each one runs.

/// What an item does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// A URI or a file opened through ShellExecute.
    Open(&'static str),
    /// Windows Terminal (falls back to PowerShell), `admin` through the runas verb.
    Terminal { admin: bool },
    /// The Run dialog.
    Run,
    /// explorust's task manager (explorust-taskman.exe beside explorust.exe), else Windows' taskmgr.exe.
    TaskManager,
    /// A bus command answered by another part.
    Search,
    Files,
    Desktop,
    SignOut,
    Sleep,
    ShutDown,
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: u32,
    pub en: &'static str,
    pub fr: &'static str,
    pub act: Act,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Item(Item),
    Separator,
    /// The "Shut down or sign out" submenu.
    Power { en: &'static str, fr: &'static str },
}

const fn it(id: u32, en: &'static str, fr: &'static str, act: Act) -> Entry {
    Entry::Item(Item { id, en, fr, act })
}

/// The menu top to bottom, as Windows 11 24H2 shows it on a desktop PC (no Mobility Center).
pub const MENU: [Entry; 20] = [
    it(1, "Installed a&pps", "Applications i&nstallées", Act::Open("ms-settings:appsfeatures")),
    it(2, "Power &Options", "&Options d\u{2019}alimentation", Act::Open("ms-settings:powersleep")),
    it(3, "Event &Viewer", "Obser&vateur d\u{2019}événements", Act::Open("eventvwr.msc")),
    it(4, "S&ystem", "S&ystème", Act::Open("ms-settings:about")),
    it(5, "Device &Manager", "&Gestionnaire de périphériques", Act::Open("devmgmt.msc")),
    it(6, "Net&work Connections", "Conne&xions réseau", Act::Open("ms-settings:network")),
    it(7, "Dis&k Management", "Ges&tion des disques", Act::Open("diskmgmt.msc")),
    it(8, "Computer Mana&gement", "Ge&stion de l\u{2019}ordinateur", Act::Open("compmgmt.msc")),
    it(9, "Term&inal", "Term&inal", Act::Terminal { admin: false }),
    it(10, "Terminal (&Admin)", "Terminal (&administrateur)", Act::Terminal { admin: true }),
    Entry::Separator,
    it(11, "&Task Manager", "Gestionnaire des t&âches", Act::TaskManager),
    it(12, "Setti&ngs", "Para&mètres", Act::Open("ms-settings:")),
    it(13, "File &Explorer", "&Explorateur de fichiers", Act::Files),
    it(14, "&Search", "&Rechercher", Act::Search),
    it(15, "&Run", "Ex&écuter", Act::Run),
    Entry::Separator,
    Entry::Power { en: "Sh&ut down or sign out", fr: "Arrêter ou se &déconnecter" },
    it(16, "&Desktop", "&Bureau", Act::Desktop),
    Entry::Separator,
];

/// The submenu of `Entry::Power`.
pub const POWER: [Item; 4] = [
    Item { id: 20, en: "S&ign out", fr: "Se &déconnecter", act: Act::SignOut },
    Item { id: 21, en: "&Sleep", fr: "Mettre en &veille", act: Act::Sleep },
    Item { id: 22, en: "Sh&ut down", fr: "&Arrêter", act: Act::ShutDown },
    Item { id: 23, en: "&Restart", fr: "&Redémarrer", act: Act::Restart },
];

/// The entries to show: `MENU` without its trailing separator.
pub fn entries() -> &'static [Entry] {
    &MENU[..MENU.len() - 1]
}

impl Item {
    pub fn label(&self, french: bool) -> &'static str {
        if french { self.fr } else { self.en }
    }
}

/// The item a menu id stands for.
pub fn by_id(id: u32) -> Option<Item> {
    MENU.iter()
        .filter_map(|e| if let Entry::Item(i) = e { Some(*i) } else { None })
        .chain(POWER)
        .find(|i| i.id == id)
}

/// French UI when the user's UI language is French (primary language id 0x0C), English otherwise.
pub fn is_french(langid: u16) -> bool {
    langid & 0x3ff == 0x0c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access_keys(labels: Vec<&str>) -> Vec<char> {
        labels
            .iter()
            .map(|l| {
                let i = l.find('&').expect(l);
                l[i + 1..].chars().next().unwrap().to_lowercase().next().unwrap()
            })
            .collect()
    }

    #[test]
    fn ids_are_unique_and_found() {
        let mut ids: Vec<u32> = MENU.iter().filter_map(|e| if let Entry::Item(i) = e { Some(i.id) } else { None }).collect();
        ids.extend(POWER.iter().map(|i| i.id));
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n);
        assert_eq!(by_id(13).unwrap().act, Act::Files);
        assert_eq!(by_id(22).unwrap().act, Act::ShutDown);
        assert!(by_id(99).is_none());
    }

    #[test]
    fn access_keys_are_unique_per_language() {
        for french in [false, true] {
            let mut labels: Vec<&str> = entries()
                .iter()
                .filter_map(|e| match e {
                    Entry::Item(i) => Some(i.label(french)),
                    Entry::Power { en, fr } => Some(if french { *fr } else { *en }),
                    Entry::Separator => None,
                })
                .collect();
            let keys = access_keys(labels.clone());
            let mut k = keys.clone();
            k.sort();
            k.dedup();
            assert_eq!(k.len(), keys.len(), "french {french}: {keys:?}");
            labels = POWER.iter().map(|i| i.label(french)).collect();
            let keys = access_keys(labels);
            let mut k = keys.clone();
            k.sort();
            k.dedup();
            assert_eq!(k.len(), keys.len(), "power french {french}: {keys:?}");
        }
    }

    fn mnemonic(label: &str) -> Option<char> {
        menu::model::parse_label(label).1
    }

    #[test]
    fn french_win_x_then_d_then_a_shuts_down() {
        let power: Vec<&Entry> =
            entries().iter().filter(|e| matches!(e, Entry::Power { fr, .. } if mnemonic(fr) == Some('d'))).collect();
        assert_eq!(power.len(), 1, "one French entry answers D");
        let items: Vec<&Item> = entries().iter().filter_map(|e| if let Entry::Item(i) = e { Some(i) } else { None }).collect();
        assert!(items.iter().all(|i| mnemonic(i.fr) != Some('d')), "D opens the power submenu at once");
        let shut: Vec<Act> = POWER.iter().filter(|i| mnemonic(i.fr) == Some('a')).map(|i| i.act).collect();
        assert_eq!(shut, [Act::ShutDown]);
    }

    fn rows(labels: impl Iterator<Item = (&'static str, bool)>) -> Vec<menu::model::Entry> {
        use menu::model::{Entry as Row, Kind};
        labels.map(|(raw, sub)| {
            if raw.is_empty() {
                return Row { kind: Kind::Separator, ..Default::default() };
            }
            let (label, mnemonic, shortcut) = menu::model::parse_label(raw);
            Row { id: 1, label, mnemonic, shortcut, enabled: true, kind: if sub { Kind::Submenu } else { Kind::Command }, ..Default::default() }
        }).collect()
    }

    #[test]
    fn keys_d_then_a_shut_down_and_arrows_reach_the_power_submenu() {
        use menu::keys::{Action, Key, on_key};
        use menu::model::Hit;
        for french in [true, false] {
            let root = rows(entries().iter().map(|e| match e {
                Entry::Item(i) => (i.label(french), false),
                Entry::Power { en, fr } => (if french { *fr } else { *en }, true),
                Entry::Separator => ("", false),
            }));
            let sub = rows(POWER.iter().map(|i| (i.label(french), false)));
            let power = entries().iter().position(|e| matches!(e, Entry::Power { .. })).unwrap();
            let (open, shut) = if french { ('d', 'a') } else { ('u', 'u') };
            assert_eq!(on_key(&root, 0, None, 0, Key::Char(open)), Action::Activate(Hit::Row(power)), "french {french}");
            let Action::Activate(Hit::Row(i)) = on_key(&sub, 0, Some(Hit::Row(0)), 1, Key::Char(shut)) else { panic!("french {french}") };
            assert_eq!(POWER[i].act, Act::ShutDown);
            // End then Up twice: Desktop, then the power submenu, Right opens it.
            let Action::Select(Some(Hit::Row(last))) = on_key(&root, 0, None, 0, Key::End) else { panic!() };
            let Action::Select(Some(Hit::Row(up))) = on_key(&root, 0, Some(Hit::Row(last)), 0, Key::Up) else { panic!() };
            assert_eq!(up, power);
            assert_eq!(on_key(&root, 0, Some(Hit::Row(up)), 0, Key::Right), Action::Open(power));
            assert_eq!(on_key(&root, 0, Some(Hit::Row(last)), 0, Key::Down), Action::Select(Some(Hit::Row(0))));
        }
    }

    /// twinui.pcshell.dll.mui and ShutdownUX.dll.mui (fr-FR, en-US), Windows 11 24H2.
    #[test]
    fn labels_are_windows_own_strings() {
        let labels = |french: bool| -> Vec<&str> {
            entries().iter().filter_map(|e| match e {
                Entry::Item(i) => Some(i.label(french)),
                Entry::Power { en, fr } => Some(if french { *fr } else { *en }),
                Entry::Separator => None,
            }).chain(POWER.iter().map(|i| i.label(french))).collect()
        };
        assert_eq!(labels(true), [
            "Applications i&nstallées", "&Options d\u{2019}alimentation", "Obser&vateur d\u{2019}événements", "S&ystème",
            "&Gestionnaire de périphériques", "Conne&xions réseau", "Ges&tion des disques", "Ge&stion de l\u{2019}ordinateur",
            "Term&inal", "Terminal (&administrateur)", "Gestionnaire des t&âches", "Para&mètres", "&Explorateur de fichiers",
            "&Rechercher", "Ex&écuter", "Arrêter ou se &déconnecter", "&Bureau",
            "Se &déconnecter", "Mettre en &veille", "&Arrêter", "&Redémarrer",
        ]);
        assert_eq!(labels(false), [
            "Installed a&pps", "Power &Options", "Event &Viewer", "S&ystem", "Device &Manager", "Net&work Connections",
            "Dis&k Management", "Computer Mana&gement", "Term&inal", "Terminal (&Admin)", "&Task Manager", "Setti&ngs",
            "File &Explorer", "&Search", "&Run", "Sh&ut down or sign out", "&Desktop",
            "S&ign out", "&Sleep", "Sh&ut down", "&Restart",
        ]);
    }

    #[test]
    fn order_and_language() {
        let e = entries();
        assert_eq!(e.len(), 19);
        assert!(matches!(e[0], Entry::Item(Item { id: 1, .. })));
        assert!(matches!(e[10], Entry::Separator));
        assert!(matches!(e[17], Entry::Power { .. }));
        assert!(matches!(e[18], Entry::Item(Item { act: Act::Desktop, .. })));
        assert!(is_french(0x040c) && is_french(0x0c0c) && !is_french(0x0409));
    }
}
