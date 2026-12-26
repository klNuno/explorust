//! The menu as data, independent of Windows: entries read from an HMENU, how the Windows 11 menu
//! arranges them (top row of icon buttons, hidden verbs, separators, `Show more options`), the
//! glyphs and shortcuts it shows per verb, and the layout in DIPs.

/// One entry read from the HMENU.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// The command id (`idCmdFirst` included), 0 for separators and submenus.
    pub id: u32,
    /// The text without `&` and without the part after a tab.
    pub label: String,
    /// The letter after `&`, lowercase.
    pub mnemonic: Option<char>,
    /// Where that letter is in `label`, in UTF-16 units: underlined when the keyboard opened the menu.
    pub mnemonic_at: Option<u32>,
    /// The shortcut text after a tab, or the one Windows 11 shows for the verb.
    pub shortcut: String,
    /// The canonical verb from `GetCommandString(GCS_VERBW)`, empty when the handler gives none.
    pub verb: String,
    /// A Fluent glyph supplied by an explorust command menu.
    pub glyph: Option<char>,
    pub kind: Kind,
    pub enabled: bool,
    pub checked: bool,
    pub radio: bool,
    /// It can carry a mark, on or not: a menu of such rows keeps a column for it.
    pub choice: bool,
    pub default: bool,
    /// The submenu handle (an HMENU as an integer) for `Kind::Submenu`.
    pub submenu: isize,
    /// The item's bitmap as premultiplied BGRA (width, height, pixels), when it has one.
    pub bitmap: Option<(u32, u32, Vec<u8>)>,
    /// The item is drawn by its handler (`MFT_OWNERDRAW`): no text came with it.
    pub owner_draw: bool,
    /// A jump list destination: pinned to its list or not. It has a pin button and a menu.
    pub pin: Option<bool>,
}

/// Added to the id of a destination: its pin button was picked.
pub const PIN_BUTTON: u32 = 0x1000_0000;
/// Added to the id of a destination: its own menu was asked (right click, the menu key).
pub const ROW_MENU: u32 = 0x2000_0000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Command,
    Separator,
    Submenu,
    /// `Show more options`: the classic menu.
    More,
}

/// A row in an explorust command menu.
pub enum CommandItem {
    Item(u32, String, char),
    /// A command with its own icon: width, height, premultiplied BGRA.
    Icon(u32, String, (u32, u32, Vec<u8>)),
    /// A greyed command.
    Disabled(String, char),
    /// An option, on or off.
    Check(u32, String, bool, char),
    /// One choice of several, the current one with a bullet.
    Radio(u32, String, bool, char),
    Header(String),
    Separator,
    Sub(String, Vec<CommandItem>, char),
    /// A command that is a jump list destination, pinned to its list or not: it also answers with
    /// its id and [`PIN_BUTTON`] or [`ROW_MENU`].
    Destination(Box<CommandItem>, bool),
}

#[cfg(target_os = "windows")]
pub(crate) fn command_rows(items: &[CommandItem], submenus: &mut Vec<Vec<Entry>>) -> Vec<Entry> {
    items.iter().map(|item| {
        let (raw, mut entry) = match item {
            CommandItem::Destination(item, pinned) => {
                let mut rows = command_rows(std::slice::from_ref(item), submenus);
                return Entry { pin: Some(*pinned), ..rows.pop().unwrap_or_default() };
            }
            CommandItem::Item(id, text, glyph) => (
                text,
                Entry { id: *id, enabled: true, glyph: Some(*glyph), ..Default::default() },
            ),
            CommandItem::Icon(id, text, bitmap) => {
                (text, Entry { id: *id, enabled: true, bitmap: Some(bitmap.clone()), ..Default::default() })
            }
            CommandItem::Check(id, text, on, glyph) => {
                (text, Entry { id: *id, enabled: true, checked: *on, choice: true, glyph: Some(*glyph), ..Default::default() })
            }
            CommandItem::Radio(id, text, on, glyph) => {
                (text, Entry { id: *id, enabled: true, checked: *on, radio: true, choice: true, glyph: Some(*glyph), ..Default::default() })
            }
            CommandItem::Disabled(text, glyph) => (text, Entry { glyph: Some(*glyph), ..Default::default() }),
            CommandItem::Header(text) => (text, Entry::default()),
            CommandItem::Separator => return Entry { kind: Kind::Separator, ..Default::default() },
            CommandItem::Sub(text, items, glyph) => {
                let rows = command_rows(items, submenus);
                let submenu = submenus.len() as isize;
                submenus.push(rows);
                (text, Entry {
                    kind: Kind::Submenu,
                    enabled: !items.is_empty(),
                    glyph: Some(*glyph),
                    submenu,
                    ..Default::default()
                })
            }
        };
        (entry.label, entry.mnemonic, entry.shortcut) = parse_label(raw);
        entry.mnemonic_at = mnemonic_at(raw);
        entry
    }).collect()
}

/// Splits a menu text into its label, its mnemonic and the shortcut after a tab.
pub fn parse_label(raw: &str) -> (String, Option<char>, String) {
    let (text, shortcut) = match raw.split_once('\t') {
        Some((a, b)) => (a, b.trim().to_string()),
        None => (raw, String::new()),
    };
    let mut label = String::with_capacity(text.len());
    let mut mnemonic = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            match chars.next() {
                Some('&') => label.push('&'),
                Some(n) => {
                    if mnemonic.is_none() {
                        mnemonic = n.to_lowercase().next();
                    }
                    label.push(n);
                }
                None => {}
            }
        } else {
            label.push(c);
        }
    }
    // "(&N)" style mnemonics of East Asian menus leave "()" behind.
    let mut label = label;
    if let Some(m) = mnemonic {
        for c in [m, m.to_ascii_uppercase()] {
            label = label.replace(&format!("({c})"), "");
        }
    }
    let label = label.trim().to_string();
    (label, mnemonic, shortcut)
}

/// Where the access key of `raw` lands in `parse_label`'s label, in UTF-16 units; `None` when the
/// label has none or drops it ("(&N)" of East Asian menus).
pub fn mnemonic_at(raw: &str) -> Option<u32> {
    let text = raw.split_once('\t').map_or(raw, |(a, _)| a);
    let (label, _, _) = parse_label(raw);
    let mut units = 0usize;
    let mut chars = text.chars();
    let mut out = None;
    while let Some(c) = chars.next() {
        if c != '&' {
            units += c.len_utf16();
            continue;
        }
        match chars.next() {
            Some('&') => units += 1,
            Some(n) => {
                out = Some((units, n));
                break;
            }
            None => {}
        }
    }
    let (at, letter) = out?;
    let lead: usize = text.chars().take_while(|c| c.is_whitespace()).map(char::len_utf16).sum();
    let at = at.checked_sub(lead)?;
    let mut want = [0u16; 2];
    let want = letter.encode_utf16(&mut want);
    let units: Vec<u16> = label.encode_utf16().skip(at).take(want.len()).collect();
    (units.as_slice() == &*want).then_some(at as u32)
}

/// The top row of Windows 11's file menu, left to right.
pub const TOP_VERBS: [&str; 5] = ["cut", "copy", "rename", "Windows.ModernShare", "delete"];

/// Segoe Fluent Icons glyph of a top-row verb.
pub fn top_glyph(verb: &str) -> char {
    match verb {
        "cut" => '\u{E8C6}',
        "copy" => '\u{E8C8}',
        "rename" => '\u{E8AC}',
        "Windows.ModernShare" => '\u{E72D}',
        "delete" => '\u{E74D}',
        "paste" => '\u{E77F}',
        _ => '\u{E10C}',
    }
}

/// The tooltip of a top-row button in the UI language (a LANGID's primary language, 0x0C French).
pub fn top_tip(verb: &str, langid: u16) -> &'static str {
    let fr = langid & 0x3FF == 0x0C;
    match (verb, fr) {
        ("cut", false) => "Cut",
        ("cut", true) => "Couper",
        ("copy", false) => "Copy",
        ("copy", true) => "Copier",
        ("rename", false) => "Rename",
        ("rename", true) => "Renommer",
        ("Windows.ModernShare", false) => "Share",
        ("Windows.ModernShare", true) => "Partager",
        ("delete", false) => "Delete",
        ("delete", true) => "Supprimer",
        ("paste", false) => "Paste",
        ("paste", true) => "Coller",
        _ => "",
    }
}

/// The glyph Windows 11 shows beside a verb, `None` when the item keeps its own bitmap or none.
pub fn glyph(verb: &str) -> Option<char> {
    let v = verb.to_ascii_lowercase();
    Some(match v.as_str() {
        "open" | "opennewprocess" => '\u{E8E5}',
        "opennewwindow" => '\u{E8A7}',
        "opennewtab" => '\u{EC6C}',
        "openas" => '\u{E7AC}',
        "edit" => '\u{E70F}',
        "print" => '\u{E749}',
        "runas" | "runasuser" => '\u{E7EF}',
        "properties" => '\u{E90F}',
        "paste" => '\u{E77F}',
        "pastelink" => '\u{E71B}',
        "undo" => '\u{E7A7}',
        "redo" => '\u{E7A6}',
        "refresh" => '\u{E72C}',
        "copyaspath" => '\u{E8C8}',
        "link" => '\u{E71B}',
        "pintohome" | "pintostartscreen" | "pintotaskbar" => '\u{E718}',
        "unpinfromhome" | "unpinfromstart" => '\u{E77A}',
        "newfolder" => '\u{E8F4}',
        "windows.compresstozip" | "compressto" => '\u{F012}',
        "display" => '\u{E7F4}',
        "personalize" => '\u{E771}',
        "cut" | "copy" | "rename" | "delete" | "windows.modernshare" => top_glyph(verb),
        "find" => '\u{E721}',
        "mount" => '\u{E958}',
        "eject" => '\u{F847}',
        "format" => '\u{EDA2}',
        "setdesktopwallpaper" => '\u{E771}',
        "rotate90" => '\u{E7AD}',
        "rotate270" => '\u{E7AD}',
        _ => return None,
    })
}

/// The shortcut Windows 11 shows for a verb when the handler's text has none.
pub fn shortcut(verb: &str, default: bool) -> &'static str {
    match verb.to_ascii_lowercase().as_str() {
        "properties" => "Alt+Enter",
        "copyaspath" => "Ctrl+Shift+C",
        "paste" => "Ctrl+V",
        "undo" => "Ctrl+Z",
        "redo" => "Ctrl+Y",
        "refresh" => "F5",
        _ if default => "Enter",
        _ => "",
    }
}

/// Verbs the Windows 11 menu leaves to `Show more options` (their place in the top row aside).
pub fn hidden(verb: &str) -> bool {
    matches!(
        verb.to_ascii_lowercase().as_str(),
        "cut" | "copy" | "rename" | "delete" | "windows.modernshare" | "link" | "sharing" | "restore previous versions"
            | "previousversions" | "sendto" | "includeinlibrary" | "pintohomefile" | "pintotaskbar"
    )
}

/// Where a keyboard menu opens for the focused item `item` of a view `view` (screen rects, left,
/// top, right, bottom): inside the item, near its icon and label. `None` when the rect is not an
/// item of the view (outside it, empty, or the whole list), so the caller uses its fallback.
pub fn keyboard_anchor(item: (i32, i32, i32, i32), view: (i32, i32, i32, i32)) -> Option<(i32, i32)> {
    let (w, h) = (item.2 - item.0, item.3 - item.1);
    let (vw, vh) = (view.2 - view.0, view.3 - view.1);
    if w <= 0 || h <= 0 || vw <= 0 || vh <= 0 {
        return None;
    }
    let inside = item.0 >= view.0 - 2 && item.1 >= view.1 - 2 && item.2 <= view.2 + 2 && item.3 <= view.3 + 2;
    let whole = (w as i64) * (h as i64) * 2 > (vw as i64) * (vh as i64);
    if !inside || whole {
        return None;
    }
    Some((item.0 + (w / 2).min(120), item.1 + h / 2))
}

/// Submenus of legacy handlers that Windows 11 leaves to `Show more options`: Send to, Give access
/// to, Include in library. Known by verb when the handler gives one, else by label (English,
/// French): these submenus come from shell32 and ntshrui, which give no verb on some builds.
pub fn hidden_submenu(verb: &str, label: &str) -> bool {
    if matches!(verb.to_ascii_lowercase().as_str(), "sendto" | "sharing" | "sharewith" | "giveaccessto" | "includeinlibrary" | "library") {
        return true;
    }
    let l = label.to_lowercase().replace('\u{2019}', "'");
    matches!(
        l.as_str(),
        "send to" | "envoyer vers" | "give access to" | "share with" | "donner l'accès à" | "partager avec" | "include in library"
            | "inclure dans la bibliothèque"
    )
}

/// The Windows 11 menu built from the classic entries: the top-row commands (verb, id, enabled)
/// and the list, with hidden verbs dropped, separators tidied and `Show more options` last.
pub fn arrange(entries: &[Entry], top_row: bool, more_label: &str) -> (Vec<(String, u32)>, Vec<Entry>) {
    let mut top = Vec::new();
    if top_row {
        for v in TOP_VERBS {
            if let Some(e) = entries.iter().find(|e| e.kind == Kind::Command && e.verb.eq_ignore_ascii_case(v) && e.enabled) {
                top.push((v.to_string(), e.id));
            }
        }
    }
    let mut list: Vec<Entry> = Vec::new();
    for e in entries {
        if e.kind == Kind::Command && (hidden(&e.verb) && (top_row || !e.verb.eq_ignore_ascii_case("rename"))) {
            continue;
        }
        if e.kind == Kind::Command && e.label.is_empty() && !e.owner_draw {
            continue;
        }
        if e.kind == Kind::Submenu && hidden_submenu(&e.verb, &e.label) {
            continue;
        }
        let mut e = e.clone();
        if e.kind == Kind::Command && e.shortcut.is_empty() {
            e.shortcut = shortcut(&e.verb, e.default).to_string();
        }
        list.push(e);
    }
    let mut list = tidy(list);
    if !list.is_empty() {
        list.push(Entry { kind: Kind::Separator, ..Default::default() });
    }
    list.push(Entry {
        kind: Kind::More,
        label: more_label.to_string(),
        shortcut: "Shift+F10".to_string(),
        enabled: true,
        ..Default::default()
    });
    (top, list)
}

/// Verbs Windows itself puts in the menu: shown at once from a menu of another kind, before the
/// handlers of this one have filled it.
pub fn inbox(verb: &str) -> bool {
    !verb.is_empty() && (glyph(verb).is_some() || verb.starts_with("Windows."))
}

/// The static part of an arranged menu: the top row, the rows of in-box verbs and `Show more
/// options`. Ids are those of the menu it came from.
pub fn static_part(list: &[Entry]) -> Vec<Entry> {
    let keep: Vec<Entry> = list
        .iter()
        .filter(|e| match e.kind {
            Kind::Separator | Kind::More => true,
            Kind::Command => inbox(&e.verb),
            Kind::Submenu => false,
        })
        .cloned()
        .collect();
    let mut out = tidy(keep.into_iter().filter(|e| e.kind != Kind::More).collect());
    if let Some(m) = list.iter().find(|e| e.kind == Kind::More) {
        if !out.is_empty() {
            out.push(Entry { kind: Kind::Separator, ..Default::default() });
        }
        out.push(m.clone());
    }
    out
}

/// The menus shown last, one per kind (`items:<ext>`, `items:folder`, `bg:<view>`): what the
/// next menu of a kind shows before its handlers answer.
#[derive(Default)]
pub struct Recent {
    menus: Vec<(String, Vec<(String, u32)>, Vec<Entry>)>,
}

impl Recent {
    pub fn store(&mut self, key: &str, top: &[(String, u32)], list: &[Entry]) {
        self.menus.retain(|(k, _, _)| k != key);
        let list = list.iter().map(|e| Entry { bitmap: None, ..e.clone() }).collect();
        self.menus.insert(0, (key.to_string(), top.to_vec(), list));
        self.menus.truncate(16);
    }

    /// The previous menu of `key`; else the static part of the latest menu of the same family
    /// (the part of the key before `:`). `true` when it is the same kind.
    pub fn get(&self, key: &str) -> Option<(Vec<(String, u32)>, Vec<Entry>, bool)> {
        if let Some((_, t, l)) = self.menus.iter().find(|(k, _, _)| k == key) {
            return Some((t.clone(), l.clone(), true));
        }
        let family = key.split(':').next().unwrap_or("");
        let (_, t, l) = self.menus.iter().find(|(k, _, _)| k.split(':').next() == Some(family))?;
        Some((t.clone(), static_part(l), false))
    }
}

/// Drops leading, trailing and doubled separators.
pub fn tidy(list: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::with_capacity(list.len());
    for e in list {
        if e.kind == Kind::Separator && out.last().is_none_or(|l| l.kind == Kind::Separator) {
            continue;
        }
        out.push(e);
    }
    while out.last().is_some_and(|l| l.kind == Kind::Separator) {
        out.pop();
    }
    out
}

/// The verb of Explorer's `Open in new tab`.
pub const NEW_TAB: &str = "opennewtab";
/// Its id, above the ones given to the handlers.
pub const NEW_TAB_ID: u32 = 0x8000;

/// `entries` with Explorer's `Open in new tab` above `Open in new window`. Windows' own command
/// hides itself in any window but Explorer's, so a window with tabs adds the row and answers it.
pub fn with_new_tab(mut entries: Vec<Entry>, langid: u16) -> Vec<Entry> {
    let is = |e: &Entry, verb: &str| e.kind == Kind::Command && e.enabled && e.verb.eq_ignore_ascii_case(verb);
    if let Some(at) = entries.iter().position(|e| is(e, "opennewwindow")) && !entries.iter().any(|e| is(e, NEW_TAB)) {
        let label = if langid & 0x3FF == 0x0C { "Ouvrir dans un nouvel onglet" } else { "Open in new tab" };
        entries.insert(at, Entry { id: NEW_TAB_ID, label: label.into(), verb: NEW_TAB.into(), enabled: true, ..Default::default() });
    }
    entries
}

/// The verb of the row that opens or closes a folder's branch in a navigation pane, and its id.
pub const BRANCH: &str = "togglebranch";
pub const BRANCH_ID: u32 = 0x8001;

/// `entries` as Explorer's navigation pane shows them: no `Open`, which a click does there, and
/// first the row that opens or closes the branch, for a folder that has one.
pub fn for_branch(mut entries: Vec<Entry>, expanded: Option<bool>, langid: u16) -> Vec<Entry> {
    entries.retain(|e| !e.verb.eq_ignore_ascii_case("open"));
    if let Some(expanded) = expanded {
        let (label, glyph) = match (expanded, langid & 0x3FF == 0x0C) {
            (false, false) => ("Expand", '\u{F164}'),
            (false, true) => ("D\u{E9}velopper", '\u{F164}'),
            (true, false) => ("Collapse", '\u{F166}'),
            (true, true) => ("R\u{E9}duire", '\u{F166}'),
        };
        let row = Entry { id: BRANCH_ID, label: label.into(), verb: BRANCH.into(), glyph: Some(glyph), enabled: true, ..Default::default() };
        entries.splice(0..0, [row, Entry { kind: Kind::Separator, ..Default::default() }]);
    }
    entries
}

/// What `Entry::submenu` holds for `Compress to`, which no handler's menu backs, and the id of its
/// first command.
pub const COMPRESS_MENU: isize = -1;
pub const COMPRESS_ID: u32 = 0x8010;

/// `entries` with Explorer's `Compress to` where it has it: above `Copy as path`.
pub fn with_compress(mut entries: Vec<Entry>, row: Entry) -> Vec<Entry> {
    let at = entries.iter().position(|e| e.verb.eq_ignore_ascii_case("copyaspath")).unwrap_or(entries.len());
    entries.insert(at, row);
    entries
}

/// The tooltip of a destination's pin button.
pub fn pin_tip(pinned: bool, langid: u16) -> &'static str {
    match (pinned, langid & 0x3FF == 0x0C) {
        (false, false) => "Pin to this list",
        (false, true) => "\u{C9}pingler \u{E0} cette liste",
        (true, false) => "Unpin from this list",
        (true, true) => "D\u{E9}tacher de cette liste",
    }
}

/// `Show more options` in the UI language (a LANGID's primary language, 0x0C French).
pub fn more_label(langid: u16) -> &'static str {
    if langid & 0x3FF == 0x0C { "Afficher d\u{2019}autres options" } else { "Show more options" }
}

/// Metrics of the Windows 11 menu at 100% scale, in DIPs.
pub mod metrics {
    /// Space above the first row and below the last.
    pub const PAD: f32 = 4.0;
    pub const ITEM_H: f32 = 32.0;
    pub const SEP_H: f32 = 9.0;
    pub const TOP_H: f32 = 48.0;
    pub const TOP_BUTTON: f32 = 40.0;
    /// Inset of the hover highlight from the menu's sides.
    pub const INSET: f32 = 4.0;
    pub const ICON_X: f32 = 16.0;
    pub const ICON: f32 = 16.0;
    pub const TEXT_X: f32 = 48.0;
    pub const RIGHT: f32 = 16.0;
    pub const CHEVRON_W: f32 = 24.0;
    pub const SHORTCUT_GAP: f32 = 40.0;
    pub const MIN_W: f32 = 220.0;
    pub const MAX_W: f32 = 560.0;
    pub const RADIUS: f32 = 4.0;
    pub const CORNER_RADIUS: f32 = 8.0;
    /// The pin button at the right of a destination, inside the row's highlight.
    pub const PIN_W: f32 = 32.0;
}

/// Where each row sits, in DIPs from the menu's top left.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    /// Top row buttons, (x, y, w, h).
    pub top: Vec<(f32, f32, f32, f32)>,
    /// Per entry, (y, h).
    pub rows: Vec<(f32, f32)>,
    pub columns: Columns,
}

/// The left edges of a menu's columns, and its smallest width, in DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Columns {
    /// The check mark or bullet. Where the icon is, it takes the icon's place.
    pub mark: f32,
    pub icon: f32,
    pub text: f32,
    pub min: f32,
    pub separator: f32,
}

impl Columns {
    /// A context menu's.
    pub const CONTEXT: Columns = Columns { mark: metrics::ICON_X, icon: metrics::ICON_X, text: metrics::TEXT_X, min: metrics::MIN_W, separator: metrics::SEP_H };

    /// A command bar's menu, as wide as its rows: a column for marks when a row can carry one, a
    /// column for icons when a row has one. Measured on Explorer's.
    pub fn command_bar(entries: &[Entry]) -> Columns {
        let marks = entries.iter().any(|e| e.choice);
        let icons = entries.iter().any(|e| e.bitmap.is_some() || e.glyph.is_some_and(|glyph| glyph != ' '));
        let (icon, text) = match (marks, icons) {
            (true, true) => (43.0, 70.0),
            (true, false) => (13.0, 43.0),
            (false, true) => (13.0, 38.0),
            (false, false) => (13.0, 17.0),
        };
        // Explorer's menus of choices are of another kind than the ones of commands.
        let separator = if marks { 3.0 } else { metrics::SEP_H };
        Columns { mark: 13.0, icon, text, min: 96.0, separator }
    }
}

/// Lays out `n_top` top buttons and the entries, given each entry's measured label and shortcut
/// widths.
pub fn layout(n_top: usize, entries: &[Entry], widths: &[(f32, f32)], columns: Columns) -> Layout {
    use metrics::*;
    let mut width = columns.min;
    for (e, &(lw, sw)) in entries.iter().zip(widths) {
        let mut w = columns.text + lw + RIGHT;
        if sw > 0.0 {
            w += SHORTCUT_GAP + sw;
        }
        if e.kind == Kind::Submenu {
            w += CHEVRON_W;
        }
        if e.pin.is_some() {
            w += PIN_W - (RIGHT - INSET);
        }
        width = width.max(w);
    }
    let width = width.min(MAX_W).ceil();
    let mut y = PAD;
    let mut top = Vec::new();
    if n_top > 0 {
        let total = n_top as f32 * TOP_BUTTON;
        let gap = ((width - 2.0 * INSET - total) / (n_top as f32 + 1.0)).max(0.0);
        for i in 0..n_top {
            let x = INSET + gap + i as f32 * (TOP_BUTTON + gap);
            top.push((x.round(), y + (TOP_H - TOP_BUTTON) / 2.0 - 2.0, TOP_BUTTON, TOP_BUTTON - 4.0));
        }
        y += TOP_H - 4.0;
        // The line under the top row.
        y += SEP_H - 4.0;
    }
    let mut rows = Vec::with_capacity(entries.len());
    for e in entries {
        let h = if e.kind == Kind::Separator { columns.separator } else { ITEM_H };
        rows.push((y, h));
        y += h;
    }
    Layout { width, height: (y + PAD).ceil(), top, rows, columns }
}

/// What a point in the menu hits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Top(usize),
    Row(usize),
    /// The pin button of a destination's row.
    Pin(usize),
}

pub fn hit(l: &Layout, entries: &[Entry], x: f32, y: f32) -> Option<Hit> {
    if x < 0.0 || x >= l.width || y < 0.0 || y >= l.height {
        return None;
    }
    for (i, &(bx, by, bw, bh)) in l.top.iter().enumerate() {
        if x >= bx && x < bx + bw && y >= by && y < by + bh {
            return Some(Hit::Top(i));
        }
    }
    for (i, &(ry, rh)) in l.rows.iter().enumerate() {
        if y >= ry && y < ry + rh {
            if entries[i].pin.is_some() && x >= l.width - metrics::INSET - metrics::PIN_W {
                return Some(Hit::Pin(i));
            }
            return (entries[i].kind != Kind::Separator).then_some(Hit::Row(i));
        }
    }
    None
}

/// The next selectable row from `from` in direction `step` (+1 or -1), wrapping around.
pub fn next_row(entries: &[Entry], from: Option<usize>, step: i32) -> Option<usize> {
    let n = entries.len() as i32;
    if n == 0 {
        return None;
    }
    let mut i = match from {
        Some(f) => f as i32,
        None if step > 0 => -1,
        None => n,
    };
    for _ in 0..n {
        i = (i + step).rem_euclid(n);
        let e = &entries[i as usize];
        if e.kind != Kind::Separator && e.enabled {
            return Some(i as usize);
        }
    }
    None
}

/// The rows whose mnemonic is `c`, else whose label starts with it.
pub fn by_mnemonic(entries: &[Entry], c: char) -> Vec<usize> {
    let c = c.to_lowercase().next().unwrap_or(c);
    let m: Vec<usize> =
        entries.iter().enumerate().filter(|(_, e)| e.enabled && e.mnemonic == Some(c)).map(|(i, _)| i).collect();
    if !m.is_empty() {
        return m;
    }
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.enabled && e.kind != Kind::Separator && e.label.to_lowercase().starts_with(c))
        .map(|(i, _)| i)
        .collect()
}

/// Where a menu of size (w, h) opens at point (x, y) inside the work area (l, t, r, b): below and
/// right of the point, flipped left or up when it does not fit.
pub fn place(x: i32, y: i32, w: i32, h: i32, area: (i32, i32, i32, i32)) -> (i32, i32) {
    let (l, t, r, b) = area;
    let px = if x + w > r { (x - w).max(l) } else { x.max(l) };
    let py = if y + h > b { (y - h).max(t) } else { y.max(t) };
    (px, py)
}

/// Where a menu a button opens goes: under the point, centered on it or ending at it, inside the
/// work area.
pub fn place_under(x: i32, y: i32, w: i32, h: i32, centered: bool, area: (i32, i32, i32, i32)) -> (i32, i32) {
    let (l, t, r, b) = area;
    let left = if centered { x - w / 2 } else { x - w };
    (left.clamp(l, (r - w).max(l)), y.clamp(t, (b - h).max(t)))
}

/// Where a submenu of size (w, h) opens beside its parent row (row rect in screen pixels).
pub fn place_sub(row: (i32, i32, i32, i32), w: i32, h: i32, area: (i32, i32, i32, i32), overlap: i32) -> (i32, i32) {
    let (rl, rt, rr, _) = row;
    let (l, t, r, b) = area;
    let x = if rr - overlap + w <= r { rr - overlap } else { (rl + overlap - w).max(l) };
    let y = (rt).min(b - h).max(t);
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_destination_has_a_pin_button_at_its_right() {
        let entries = [
            Entry { id: 7, label: "Desktop".into(), enabled: true, pin: Some(true), ..Default::default() },
            Entry { id: 8, label: "Task".into(), enabled: true, ..Default::default() },
        ];
        let l = layout(0, &entries, &[(60.0, 0.0), (30.0, 0.0)], Columns::CONTEXT);
        let y = |i: usize| l.rows[i].0 + l.rows[i].1 / 2.0;
        assert_eq!(hit(&l, &entries, l.width - 20.0, y(0)), Some(Hit::Pin(0)));
        assert_eq!(hit(&l, &entries, l.width - 60.0, y(0)), Some(Hit::Row(0)));
        assert_eq!(hit(&l, &entries, l.width - 20.0, y(1)), Some(Hit::Row(1)));
    }

    #[test]
    fn the_access_key_position_is_the_letter_after_the_ampersand() {
        assert_eq!(mnemonic_at("Applications i&nstallées"), Some(14));
        assert_eq!(mnemonic_at("&Bureau"), Some(0));
        assert_eq!(mnemonic_at("Gestionnaire des t&âches"), Some(18));
        assert_eq!(mnemonic_at("Save && &quit\tCtrl+Q"), Some(7));
        assert_eq!(mnemonic_at("  Applications et &fonctionnalités"), Some(16));
        assert_eq!(mnemonic_at("No key"), None);
        assert_eq!(mnemonic_at("新建(&N)"), None);
        let (label, _, _) = parse_label("Save && &quit\tCtrl+Q");
        assert_eq!(label.encode_utf16().nth(7), Some(u16::from(b'q')));
    }

    fn cmd(id: u32, label: &str, verb: &str) -> Entry {
        let (label, mnemonic, shortcut) = parse_label(label);
        Entry { id, label, mnemonic, shortcut, verb: verb.into(), enabled: true, ..Default::default() }
    }

    fn sep() -> Entry {
        Entry { kind: Kind::Separator, ..Default::default() }
    }

    #[test]
    fn labels() {
        assert_eq!(parse_label("&Open"), ("Open".into(), Some('o'), String::new()));
        assert_eq!(parse_label("Undo &Rename\tCtrl+Z"), ("Undo Rename".into(), Some('r'), "Ctrl+Z".into()));
        assert_eq!(parse_label("Tom && Jerry"), ("Tom & Jerry".into(), None, String::new()));
        assert_eq!(parse_label("新建(&W)"), ("新建".into(), Some('w'), String::new()));
    }

    #[test]
    fn arrange_file_menu() {
        let mut open = cmd(1, "&Open", "open");
        open.default = true;
        let entries = vec![
            open,
            sep(),
            cmd(2, "Cu&t", "cut"),
            cmd(3, "&Copy", "copy"),
            sep(),
            cmd(4, "Create &shortcut", "link"),
            cmd(5, "&Delete", "delete"),
            cmd(6, "Rena&me", "rename"),
            sep(),
            cmd(7, "P&roperties", "properties"),
        ];
        let (top, list) = arrange(&entries, true, "Show more options");
        assert_eq!(top, vec![("cut".into(), 2), ("copy".into(), 3), ("rename".into(), 6), ("delete".into(), 5)]);
        let labels: Vec<&str> = list.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["Open", "", "Properties", "", "Show more options"]);
        assert_eq!(list[0].shortcut, "Enter");
        assert_eq!(list[2].shortcut, "Alt+Enter");
        assert_eq!(list[4].kind, Kind::More);
    }

    #[test]
    fn a_navigation_pane_folder_has_its_branch_first_and_no_open() {
        let folder = vec![
            Entry { id: 5, label: "Open".into(), verb: "open".into(), enabled: true, ..Default::default() },
            Entry { id: 6, label: "Open in new window".into(), verb: "opennewwindow".into(), enabled: true, ..Default::default() },
        ];
        let labels = |expanded, langid| for_branch(folder.clone(), expanded, langid).into_iter().map(|e| e.label).collect::<Vec<_>>();
        assert_eq!(labels(None, 0x409), ["Open in new window"]);
        assert_eq!(labels(Some(true), 0x409), ["Collapse", "", "Open in new window"]);
        assert_eq!(labels(Some(false), 0x40C)[0], "D\u{E9}velopper");
    }

    #[test]
    fn a_folder_opens_in_a_new_tab_above_a_new_window() {
        let folder = vec![cmd(1, "&Open", "open"), cmd(2, "Op&en in new window", "opennewwindow"), cmd(3, "Pin to Start", "pintostart")];
        let labels = |e: &[Entry]| e.iter().map(|e| e.label.clone()).collect::<Vec<_>>();
        let with = with_new_tab(folder.clone(), 0x409);
        assert_eq!(labels(&with), ["Open", "Open in new tab", "Open in new window", "Pin to Start"]);
        assert_eq!((with[1].id, with[1].verb.as_str(), with[1].enabled), (NEW_TAB_ID, "opennewtab", true));
        assert_eq!(with_new_tab(folder, 0x40C)[1].label, "Ouvrir dans un nouvel onglet");
        assert_eq!(with_new_tab(with.clone(), 0x409), with, "a row Windows already gives stays alone");
        let file = vec![cmd(1, "&Open", "open"), cmd(2, "Edit", "edit")];
        assert_eq!(with_new_tab(file.clone(), 0x409), file, "a file has no tab");
    }

    #[test]
    fn keyboard_anchor_in_the_item() {
        let view = (100, 100, 900, 700);
        assert_eq!(keyboard_anchor((110, 130, 710, 152), view), Some((230, 141)));
        assert_eq!(keyboard_anchor((110, 130, 150, 190), view), Some((130, 160)));
        assert_eq!(keyboard_anchor((100, 100, 900, 700), view), None);
        assert_eq!(keyboard_anchor((0, 0, 50, 20), view), None);
        assert_eq!(keyboard_anchor((0, 0, 0, 0), view), None);
    }

    #[test]
    fn legacy_submenus_hidden() {
        let sub = |label: &str, verb: &str| Entry { kind: Kind::Submenu, label: label.into(), verb: verb.into(), enabled: true, ..Default::default() };
        let entries = vec![cmd(1, "&Open", "open"), sub("Open with", ""), sub("Send to", ""), sub("Give access to", "Sharing"), sub("Envoyer vers", ""), sub("New", "")];
        let (_, list) = arrange(&entries, true, "Show more options");
        let labels: Vec<&str> = list.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["Open", "Open with", "New", "", "Show more options"]);
    }

    #[test]
    fn background_keeps_its_verbs() {
        let entries = vec![cmd(1, "&Paste", "paste"), sep(), sep(), cmd(2, "&Undo Rename\tCtrl+Z", "undo")];
        let (top, list) = arrange(&entries, false, "Show more options");
        assert!(top.is_empty());
        assert_eq!(list.len(), 5);
        assert_eq!(list[1].kind, Kind::Separator);
        assert_eq!(list[2].shortcut, "Ctrl+Z");
    }

    #[test]
    fn layout_and_hits() {
        let entries = vec![cmd(1, "Open", "open"), sep(), cmd(2, "Properties", "properties")];
        let l = layout(2, &entries, &[(40.0, 0.0), (0.0, 0.0), (70.0, 40.0)], Columns::CONTEXT);
        assert_eq!(l.width, metrics::MIN_W);
        assert_eq!(l.top.len(), 2);
        let (y0, h0) = l.rows[0];
        assert_eq!(hit(&l, &entries, 100.0, y0 + h0 / 2.0), Some(Hit::Row(0)));
        let (y1, h1) = l.rows[1];
        assert_eq!(hit(&l, &entries, 100.0, y1 + h1 / 2.0), None);
        let (bx, by, _, _) = l.top[1];
        assert_eq!(hit(&l, &entries, bx + 1.0, by + 1.0), Some(Hit::Top(1)));
        let wide = layout(0, &entries, &[(600.0, 0.0), (0.0, 0.0), (70.0, 200.0)], Columns::CONTEXT);
        assert_eq!(wide.width, metrics::MAX_W);
    }

    #[test]
    fn keyboard() {
        let mut off = cmd(3, "Off", "x");
        off.enabled = false;
        let entries = vec![cmd(1, "&Open", "open"), sep(), off, cmd(2, "&Properties", "properties")];
        assert_eq!(next_row(&entries, None, 1), Some(0));
        assert_eq!(next_row(&entries, Some(0), 1), Some(3));
        assert_eq!(next_row(&entries, Some(3), 1), Some(0));
        assert_eq!(next_row(&entries, None, -1), Some(3));
        assert_eq!(by_mnemonic(&entries, 'P'), vec![3]);
    }

    #[test]
    fn placement() {
        let area = (0, 0, 1280, 760);
        assert_eq!(place(100, 100, 300, 400, area), (100, 100));
        assert_eq!(place(1200, 700, 300, 400, area), (900, 300));
        assert_eq!(place_sub((100, 100, 400, 132), 250, 300, area, 4), (396, 100));
        assert_eq!(place_sub((1000, 600, 1270, 632), 250, 300, area, 4), (754, 460));
    }

    #[test]
    fn recent_menus() {
        let (top, list) = arrange(
            &[cmd(1, "&Open", "open"), cmd(2, "Edit in Notepad", ""), sep(), cmd(3, "&Copy", "copy"), cmd(4, "P&roperties", "properties")],
            true,
            "Show more options",
        );
        let mut r = Recent::default();
        assert!(r.get("items:.txt").is_none());
        r.store("items:.txt", &top, &list);
        let (t, l, same) = r.get("items:.txt").unwrap();
        assert!(same);
        assert_eq!((t, l.len()), (top.clone(), list.len()));
        let (t, l, same) = r.get("items:.png").unwrap();
        assert!(!same);
        assert_eq!(t, top);
        let labels: Vec<&str> = l.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["Open", "", "Properties", "", "Show more options"]);
        assert!(r.get("bg:files").is_none());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_command_bar_menu_has_only_the_columns_its_rows_use() {
        let rows = |items: &[CommandItem]| command_rows(items, &mut Vec::new());
        let name = || String::from("Name");
        let sort = rows(&[CommandItem::Radio(1, name(), true, ' '), CommandItem::Sub(name(), vec![], ' ')]);
        let view = rows(&[CommandItem::Radio(1, name(), false, 'x'), CommandItem::Check(2, name(), true, 'y')]);
        let more = rows(&[CommandItem::Item(1, name(), 'x')]);
        let [sort, view, more] = [sort, view, more].map(|rows: Vec<Entry>| Columns::command_bar(&rows));
        assert!(sort.text > sort.mark && sort.text < view.text);
        assert!(view.mark < view.icon && view.icon < view.text);
        assert!(more.text < sort.text);
    }

    #[test]
    fn a_button_s_menu_stays_in_the_work_area() {
        let area = (0, 0, 1000, 700);
        assert_eq!(place_under(500, 100, 200, 300, true, area), (400, 100));
        assert_eq!(place_under(500, 100, 200, 300, false, area), (300, 100));
        assert_eq!(place_under(50, 600, 200, 300, true, area), (0, 400));
    }

    #[test]
    fn compress_to_stands_above_copy_as_path() {
        let entry = |verb: &str| Entry { verb: verb.into(), ..Default::default() };
        let row = Entry { submenu: COMPRESS_MENU, ..Default::default() };
        let place = |entries: Vec<Entry>| with_compress(entries, row.clone()).iter().position(|e| e.submenu == COMPRESS_MENU);
        assert_eq!(place(vec![entry("open"), entry("copyaspath"), entry("properties")]), Some(1));
        assert_eq!(place(vec![entry("open")]), Some(1));
    }
}
