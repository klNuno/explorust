//! A button's jump list as data, in Windows' order: the app's pinned items, then the categories the
//! app gave (its own, recent or frequent items, its tasks) or its recent items when it gave none,
//! then the app name (starts a new instance), pin or unpin, and close window or close all windows.

pub const ID_LAUNCH: u32 = 1;
pub const ID_PIN: u32 = 2;
pub const ID_CLOSE: u32 = 3;
pub const ID_END_TASK: u32 = 4;
pub const ID_UNPIN: u32 = 5;
/// The items of every section, numbered through the whole list.
pub const ID_ITEM: u32 = 100;
const MAX_ITEMS: usize = 400;
/// Windows' own number of destinations per category. Tasks are all shown.
const MAX_PER_LIST: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Title {
    Pinned,
    Recent,
    Frequent,
    Tasks,
    /// A category the app named itself.
    Named(String),
}

impl Title {
    fn text(&self, french: bool) -> String {
        let t = |en: &str, fr: &str| if french { fr } else { en }.to_string();
        match self {
            Title::Pinned => t("Pinned", "Épinglé"),
            Title::Recent => t("Recent", "Récent"),
            Title::Frequent => t("Frequent", "Fréquent"),
            Title::Tasks => t("Tasks", "Tâches"),
            Title::Named(name) => name.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section<T> {
    pub title: Title,
    pub items: Vec<T>,
}

/// Puts a jump list in Windows' order. `categories`: what the app gave, `recent`: its recent items
/// (the frequent ones for File Explorer), shown when it gave nothing. A pinned item is not repeated
/// in the recent ones: `same` tells whether two items open the same thing.
pub fn sections<T>(
    pinned: Vec<T>, categories: Option<Vec<Section<T>>>, recent: Section<T>, same: impl Fn(&T, &T) -> bool,
) -> Vec<Section<T>> {
    let mut out = vec![Section { title: Title::Pinned, items: pinned }];
    out.extend(categories.unwrap_or_else(|| vec![recent]));
    let (pinned, rest) = out.split_first_mut().expect("the pinned section");
    for section in rest {
        section.items.retain(|item| section.title == Title::Tasks || !pinned.items.iter().any(|p| same(p, item)));
        if section.title != Title::Tasks {
            section.items.truncate(MAX_PER_LIST);
        }
    }
    out.retain(|section| !section.items.is_empty());
    out
}

pub const PROGRAM_FILES: &str = "{6D809377-6AF0-444B-8957-A3773F02200E}";
pub const PROGRAM_FILES_X86: &str = "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}";
pub const SYSTEM: &str = "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}";
pub const WINDOWS: &str = "{F38BF404-1D43-42F2-9305-67DE0B28FC23}";

/// The id Windows files the jump list of a program under when the program gives none: its path, with
/// the known folder it is in as a GUID. `folders`: (path, GUID), a folder before the one it is in.
pub fn implicit_id(path: &str, folders: &[(&str, &str)]) -> String {
    folders
        .iter()
        .find_map(|(folder, guid)| {
            let (start, rest) = (path.get(..folder.len())?, path.get(folder.len()..)?);
            (start.eq_ignore_ascii_case(folder) && rest.starts_with('\\')).then(|| format!("{guid}{rest}"))
        })
        .unwrap_or_else(|| path.to_string())
}

#[derive(Default)]
pub struct Input {
    pub app: String,
    /// The labels of each section, from [`sections`].
    pub sections: Vec<Section<String>>,
    pub pinned_to_bar: bool,
    pub windows: usize,
    /// Settings > System > For developers > End task is on.
    pub end_task: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Header(String),
    Item(u32, String),
    /// A document or folder of a list, pinned to it or not.
    Destination(u32, String, bool),
    Separator,
}

/// What a chosen id means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Launch,
    Pin,
    Unpin,
    Close,
    EndTask,
    /// The nth item of all the sections.
    Item(usize),
    /// Its pin button, and its own menu.
    PinItem(usize),
    ItemMenu(usize),
}

/// Added to an item's id by the menu (`menu::model`): its pin button, its own menu.
pub const PIN_BUTTON: u32 = 0x1000_0000;
pub const ROW_MENU: u32 = 0x2000_0000;

pub fn pick(id: u32) -> Option<Pick> {
    if id & (PIN_BUTTON | ROW_MENU) != 0 {
        return match pick(id & !(PIN_BUTTON | ROW_MENU))? {
            Pick::Item(n) if id & PIN_BUTTON != 0 => Some(Pick::PinItem(n)),
            Pick::Item(n) => Some(Pick::ItemMenu(n)),
            _ => None,
        };
    }
    Some(match id {
        ID_LAUNCH => Pick::Launch,
        ID_PIN => Pick::Pin,
        ID_UNPIN => Pick::Unpin,
        ID_CLOSE => Pick::Close,
        ID_END_TASK => Pick::EndTask,
        i if (ID_ITEM..ID_ITEM + MAX_ITEMS as u32).contains(&i) => Pick::Item((i - ID_ITEM) as usize),
        _ => return None,
    })
}

#[cfg(any(windows, test))]
pub(crate) fn pin_action_log(key: &str, pick: Pick) -> String {
    format!("jump list {}: {pick:?}", crate::model::app_key(key))
}

/// Escapes `&` so a file name is not read as an access key.
fn plain(s: &str) -> String {
    s.replace('&', "&&")
}

/// What the menu of a destination offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemVerb {
    Open,
    Pin,
    Unpin,
    Remove,
    Properties,
}

/// The menu of a destination, in Windows' order: a pinned one is unpinned, not removed.
pub fn item_menu(pinned: bool, french: bool) -> Vec<(ItemVerb, &'static str)> {
    let t = |en: &'static str, fr: &'static str| if french { fr } else { en };
    let mut out = vec![(ItemVerb::Open, t("Open", "Ouvrir"))];
    if pinned {
        out.push((ItemVerb::Unpin, t("Unpin from this list", "Détacher de cette liste")));
    } else {
        out.push((ItemVerb::Pin, t("Pin to this list", "Épingler à cette liste")));
        out.push((ItemVerb::Remove, t("Remove from this list", "Supprimer de cette liste")));
    }
    out.push((ItemVerb::Properties, t("Properties", "Propriétés")));
    out
}

pub fn build(i: &Input, french: bool) -> Vec<Entry> {
    let t = |en: &'static str, fr: &'static str| if french { fr } else { en };
    let mut out = Vec::new();
    let mut id = ID_ITEM;
    for section in &i.sections {
        out.push(Entry::Header(section.title.text(french)));
        for label in &section.items {
            out.push(match section.title {
                Title::Tasks => Entry::Item(id, plain(label)),
                _ => Entry::Destination(id, plain(label), section.title == Title::Pinned),
            });
            id += 1;
        }
    }
    if !out.is_empty() {
        out.push(Entry::Separator);
    }
    out.push(Entry::Item(ID_LAUNCH, plain(&i.app)));
    let (id, pin) = if i.pinned_to_bar {
        (ID_UNPIN, t("Unpin from taskbar", "Détacher de la barre des tâches"))
    } else {
        (ID_PIN, t("Pin to taskbar", "Épingler à la barre des tâches"))
    };
    out.push(Entry::Item(id, pin.to_string()));
    if i.end_task && i.windows > 0 {
        // Windows' own label, from Windows.UI.ShellCommon's resources.
        let label = if i.windows > 1 {
            t("End all tasks", "Terminer toutes les tâches")
        } else {
            t("End task", "Terminer la tâche")
        };
        out.push(Entry::Item(ID_END_TASK, label.to_string()));
    }
    match i.windows {
        0 => {}
        1 => out.push(Entry::Item(ID_CLOSE, t("Close window", "Fermer la fenêtre").to_string())),
        _ => out.push(Entry::Item(ID_CLOSE, t("Close all windows", "Fermer toutes les fenêtres").to_string())),
    }
    out
}

/// The user went to another window (`now` in front) since a list was asked for over `asked`: the
/// list would open over that window and take its keyboard. Null: no window is in front for a moment.
pub fn moved_on(asked: isize, now: isize) -> bool {
    asked != 0 && now != 0 && asked != now
}

#[cfg(test)]
mod tests {
    #[test]
    fn pin_action_log_omits_shortcut_arguments() {
        let key = "c:\\app.exe\0--profile private";
        assert_eq!(
            super::pin_action_log(key, super::Pick::Unpin),
            r"jump list c:\app.exe: Unpin"
        );
    }
    use super::*;

    #[test]
    fn displayed_pin_and_unpin_actions_decode_differently_after_a_refresh() {
        fn pin_choice(pinned_to_bar: bool) -> Pick {
            let input = Input { pinned_to_bar, ..Input::default() };
            build(&input, false).into_iter().find_map(|entry| match entry {
                Entry::Item(id, label) if label.ends_with("from taskbar") || label.ends_with("to taskbar") => pick(id),
                _ => None,
            }).unwrap()
        }

        assert_eq!(pin_choice(false), Pick::Pin);
        assert_eq!(pin_choice(true), Pick::Unpin);
    }

    #[test]
    fn running_app_without_lists() {
        let e = build(&Input { app: "Notepad".into(), windows: 1, ..Default::default() }, false);
        assert_eq!(
            e,
            [
                Entry::Item(ID_LAUNCH, "Notepad".into()),
                Entry::Item(ID_PIN, "Pin to taskbar".into()),
                Entry::Item(ID_CLOSE, "Close window".into()),
            ]
        );
    }

    fn section(title: Title, items: &[&str]) -> Section<String> {
        Section { title, items: items.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn sections_follow_each_other_and_a_separator_ends_them() {
        let i = Input {
            app: "A & B".into(),
            sections: vec![section(Title::Pinned, &["p & q"]), section(Title::Tasks, &["New window", "New tab"])],
            pinned_to_bar: true,
            windows: 2,
            ..Default::default()
        };
        assert_eq!(
            build(&i, true),
            [
                Entry::Header("Épinglé".into()),
                Entry::Destination(ID_ITEM, "p && q".into(), true),
                Entry::Header("Tâches".into()),
                Entry::Item(ID_ITEM + 1, "New window".into()),
                Entry::Item(ID_ITEM + 2, "New tab".into()),
                Entry::Separator,
                Entry::Item(ID_LAUNCH, "A && B".into()),
                Entry::Item(ID_UNPIN, "Détacher de la barre des tâches".into()),
                Entry::Item(ID_CLOSE, "Fermer toutes les fenêtres".into()),
            ]
        );
        assert_eq!(pick(ID_ITEM + 2), Some(Pick::Item(2)));
    }

    #[test]
    fn a_pinned_item_is_not_repeated_among_the_frequent_ones() {
        let frequent = section(Title::Frequent, &["Desktop", "Public", "Music"]);
        let got = sections(vec!["Desktop".to_string(), "Music".to_string()], None, frequent, |a, b| a == b);
        assert_eq!(got, [section(Title::Pinned, &["Desktop", "Music"]), section(Title::Frequent, &["Public"])]);
    }

    #[test]
    fn the_apps_own_categories_replace_the_recent_items() {
        let many: Vec<String> = (0..12).map(|n| format!("r{n}")).collect();
        let own = vec![
            Section { title: Title::Named("Bookmarks".into()), items: many.clone() },
            Section { title: Title::Tasks, items: many.clone() },
            section(Title::Recent, &[]),
        ];
        let got = sections(Vec::new(), Some(own), section(Title::Recent, &["x"]), |a, b| a == b);
        assert_eq!(got.len(), 2, "empty sections are left out: {got:?}");
        assert_eq!((got[0].title.text(false).as_str(), got[0].items.len()), ("Bookmarks", 10));
        assert_eq!((got[1].title.text(false).as_str(), got[1].items.len()), ("Tasks", 12));
        let recent = sections(Vec::new(), None, section(Title::Recent, &["x"]), |a, b| a == b);
        assert_eq!(recent, [section(Title::Recent, &["x"])]);
    }

    #[test]
    fn end_task_when_enabled_and_running() {
        let i = Input { app: "Spotify".into(), windows: 1, end_task: true, ..Default::default() };
        assert_eq!(
            build(&i, true),
            [
                Entry::Item(ID_LAUNCH, "Spotify".into()),
                Entry::Item(ID_PIN, "Épingler à la barre des tâches".into()),
                Entry::Item(ID_END_TASK, "Terminer la tâche".into()),
                Entry::Item(ID_CLOSE, "Fermer la fenêtre".into()),
            ]
        );
        let closed = Input { app: "Spotify".into(), end_task: true, ..Default::default() };
        assert!(!build(&closed, false).contains(&Entry::Item(ID_END_TASK, "End task".into())));
        let off = Input { app: "Spotify".into(), windows: 1, ..Default::default() };
        assert!(build(&off, false).iter().all(|e| !matches!(e, Entry::Item(ID_END_TASK, _))));
        let two = Input { app: "Edge".into(), windows: 2, end_task: true, ..Default::default() };
        assert!(build(&two, true).contains(&Entry::Item(ID_END_TASK, "Terminer toutes les tâches".into())));
        assert!(build(&two, false).contains(&Entry::Item(ID_END_TASK, "End all tasks".into())));
        assert_eq!(pick(ID_END_TASK), Some(Pick::EndTask));
    }

    #[test]
    fn a_late_list_does_not_open_over_another_window() {
        assert!(moved_on(11, 22));
        assert!(!moved_on(11, 11));
        assert!(!moved_on(11, 0) && !moved_on(0, 22));
    }

    #[test]
    fn picks() {
        assert_eq!(pick(ID_ITEM), Some(Pick::Item(0)));
        assert_eq!(pick(ID_CLOSE), Some(Pick::Close));
        assert_eq!(pick(0), None);
        assert_eq!(pick((ID_ITEM + 3) | PIN_BUTTON), Some(Pick::PinItem(3)));
        assert_eq!(pick((ID_ITEM + 3) | ROW_MENU), Some(Pick::ItemMenu(3)));
        assert_eq!(pick(ID_CLOSE | PIN_BUTTON), None);
    }

    #[test]
    fn a_program_without_an_id_is_known_by_its_folder() {
        let folders = [
            (r"C:\Program Files (x86)", PROGRAM_FILES_X86), (r"C:\Program Files", PROGRAM_FILES),
            (r"C:\Windows\System32", SYSTEM), (r"C:\Windows", WINDOWS),
        ];
        let id = |path: &str| implicit_id(path, &folders);
        assert_eq!(id(r"c:\program files\VideoLAN\vlc.exe"), r"{6D809377-6AF0-444B-8957-A3773F02200E}\VideoLAN\vlc.exe");
        assert_eq!(id(r"C:\Program Files (x86)\a\b.exe"), r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\a\b.exe");
        assert_eq!(id(r"C:\Windows\System32\cmd.exe"), r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe");
        assert_eq!(id(r"D:\Games\g.exe"), r"D:\Games\g.exe");
        assert_eq!(id(r"C:\Windowsold\g.exe"), r"C:\Windowsold\g.exe");
    }
}
