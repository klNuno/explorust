//! The command bar's menus: sort, view and see more, and the buttons that come with the folder or
//! the selection. A menu runs a modal loop, so none is opened while the frame is borrowed.

use super::*;
use crate::contextual::Extra;
use crate::panes::Right;
use crate::win::columns::{self, Column};
use crate::win::folder_options::Choice;
use crate::win::verbs::Verbs;
use menu::CommandItem;
use windows::Win32::UI::Shell::{IFolderView2, IShellItemArray, SORT_ASCENDING, SORT_DESCENDING, SORTCOLUMN, SVGIO_ALLVIEW, SVGIO_BACKGROUND, SIATTRIBFLAGS_AND};
use windows::Win32::System::SystemServices::SFGAO_FOLDER;
use windows::Win32::Foundation::PROPERTYKEY;

const NO_GLYPH: char = ' ';
/// The ids of the sort menu: a column, the same under Group by, and the directions.
const GROUP: u32 = 1000;
const ASCENDING: u32 = 2000;
const DESCENDING: u32 = 2001;

/// What a menu needs from the frame, taken before it opens.
struct Bar {
    s: &'static Strings,
    at: POINT,
    items: IFolderView2,
    view: IShellView,
    panes: Panes,
    right: Right,
}

fn bar(hwnd: HWND, cmd: Cmd) -> Option<Bar> {
    with(hwnd, |f| {
        let tab = if cmd == Cmd::New { f.tab_to_fill()? } else { f.tab()? };
        let (items, view) = (tab.folder_view()?, tab.shell_view()?);
        let k = f.scale();
        // Explorer centers a menu on its button, and ends the one of See more at it.
        let (left, width) = f.command_span(cmd);
        let from = if cmd == Cmd::More { left + width } else { left + width / 2.0 };
        let mut at = POINT { x: (from * k) as i32, y: ((L::CMD_CY + 26.0) * k) as i32 };
        // SAFETY: converts a point of our own window.
        let _ = unsafe { ClientToScreen(hwnd, &mut at) };
        Some(Bar { s: f.s, at, items, view, panes: f.panes, right: f.right_pane() })
    })?
}

pub(super) fn show(hwnd: HWND, cmd: Cmd) {
    let Some(bar) = bar(hwnd, cmd) else { return };
    let done = match cmd {
        Cmd::New => {
            menu::new_menu(&bar.view, bar.at, bar.s.new);
            Ok(())
        }
        Cmd::Sort => sort(&bar),
        Cmd::View => view(hwnd, &bar),
        Cmd::More => more(hwnd, &bar),
        Cmd::Extra(extra) => run(hwnd, &bar, extra),
        _ => Ok(()),
    };
    if let Err(error) = done {
        log::line(&format!("command {cmd:?}: {error}"));
    }
    with(hwnd, |f| {
        f.hover = Hit::None;
        f.draw();
    });
}

fn same(a: &PROPERTYKEY, b: &PROPERTYKEY) -> bool {
    a.fmtid == b.fmtid && a.pid == b.pid
}

/// The columns as choices, `current` with the bullet.
fn choices(columns: &[Column], current: &PROPERTYKEY, first_id: u32) -> Vec<CommandItem> {
    columns.iter().zip(first_id..)
        .map(|(column, id)| CommandItem::Radio(id, column.name.replace('&', "&&"), same(&column.key, current), NO_GLYPH))
        .collect()
}

fn directions(ascending: bool, first_id: u32, s: &Strings) -> [CommandItem; 3] {
    [
        CommandItem::Separator,
        CommandItem::Radio(first_id, s.ascending.to_owned(), ascending, NO_GLYPH),
        CommandItem::Radio(first_id + 1, s.descending.to_owned(), !ascending, NO_GLYPH),
    ]
}

fn sort(bar: &Bar) -> windows_core::Result<()> {
    let (s, view) = (bar.s, &bar.items);
    let columns = columns::of(view, s);
    let mut sorted = [SORTCOLUMN::default()];
    let mut group = PROPERTYKEY::default();
    let mut group_up = windows_core::BOOL(1);
    // SAFETY: reads into locals.
    unsafe {
        let _ = view.GetSortColumns(&mut sorted);
        let _ = view.GetGroupBy(&mut group, Some(&mut group_up));
    }
    let [sorted] = sorted;
    let grouped = !same(&group, &PROPERTYKEY::default());
    let mut groups = choices(&columns, &group, GROUP + 1);
    if grouped {
        groups.push(CommandItem::Radio(GROUP, s.no_group.to_owned(), false, NO_GLYPH));
        groups.extend(directions(group_up.as_bool(), GROUP + ASCENDING, s));
    }
    let mut items = choices(&columns, &sorted.propkey, 1);
    let others = items.split_off(columns::FIRST.min(items.len()));
    if !others.is_empty() {
        items.push(CommandItem::Sub(s.more.to_owned(), others, NO_GLYPH));
    }
    items.extend(directions(sorted.direction != SORT_DESCENDING, ASCENDING, s));
    items.push(CommandItem::Separator);
    items.push(CommandItem::Sub(s.group_by.to_owned(), groups, NO_GLYPH));
    let Some(id) = menu::track_command_bar(bar.at, &items, true) else { return Ok(()) };
    let column = |first: u32| columns.get((id - first) as usize).map(|column| column.key);
    // SAFETY: calls on the view of this thread.
    unsafe {
        match id {
            GROUP => view.SetGroupBy(&PROPERTYKEY::default(), true),
            ASCENDING => view.SetSortColumns(&[SORTCOLUMN { direction: SORT_ASCENDING, ..sorted }]),
            DESCENDING => view.SetSortColumns(&[SORTCOLUMN { direction: SORT_DESCENDING, ..sorted }]),
            _ if id >= GROUP + ASCENDING => view.SetGroupBy(&group, id == GROUP + ASCENDING),
            _ if id > GROUP => column(GROUP + 1).map_or(Ok(()), |key| view.SetGroupBy(&key, true)),
            _ => column(1).map_or(Ok(()), |propkey| view.SetSortColumns(&[SORTCOLUMN { propkey, ..sorted }])),
        }
    }
}

fn view(hwnd: HWND, bar: &Bar) -> windows_core::Result<()> {
    const DETAILS: u32 = 20;
    const PREVIEW: u32 = 21;
    const NAVIGATION: u32 = 22;
    const OPTIONS: [Choice; 4] = [Choice::Compact, Choice::CheckBoxes, Choice::Extensions, Choice::Hidden];
    const FIRST_OPTION: u32 = 30;
    let s = bar.s;
    let current = menus::current_view(&bar.items);
    let mut items: Vec<_> = (0..).zip(s.views).zip(menus::VIEW_GLYPHS)
        .map(|((i, name), glyph)| CommandItem::Radio(i as u32 + 1, name.to_owned(), current == Some(i), glyph))
        .collect();
    let names = [
        (s.compact_view, '\u{E8FD}'),
        (s.check_boxes, '\u{E73A}'),
        (s.extensions, '\u{E7C3}'),
        (s.hidden_items, '\u{E7B3}'),
    ];
    let mut shown = vec![CommandItem::Check(NAVIGATION, s.navigation_pane.to_owned(), bar.panes.navigation, '\u{E90C}')];
    shown.extend((FIRST_OPTION..).zip(OPTIONS).zip(names).map(|((id, option), (name, glyph))| CommandItem::Check(id, name.to_owned(), option.on(), glyph)));
    shown.insert(2, CommandItem::Separator);
    items.extend([
        CommandItem::Separator,
        CommandItem::Radio(DETAILS, s.details_pane.to_owned(), bar.right == Right::Details, '\u{E8A0}'),
        CommandItem::Radio(PREVIEW, s.preview_pane.to_owned(), bar.right == Right::Preview, '\u{E90D}'),
        CommandItem::Separator,
        CommandItem::Sub(s.show.to_owned(), shown, NO_GLYPH),
    ]);
    let Some(id) = menu::track_command_bar(bar.at, &items, true) else { return Ok(()) };
    let pane = |change: fn(&mut Frame) -> windows_core::Result<()>| with(hwnd, change).unwrap_or(Ok(()));
    match id {
        DETAILS => pane(Frame::choose_details),
        PREVIEW => pane(Frame::choose_preview),
        NAVIGATION => pane(Frame::toggle_navigation_pane),
        _ => match id.checked_sub(FIRST_OPTION).and_then(|i| OPTIONS.get(i as usize)) {
            Some(option) => {
                let on = !option.on();
                option.set(on);
                log::line(&format!("folder option {option:?}: {on}"));
                Ok(())
            }
            None => menus::set_view(&bar.items, id as usize - 1),
        },
    }
}

fn more(hwnd: HWND, bar: &Bar) -> windows_core::Result<()> {
    const UNDO: u32 = 1;
    const REDO: u32 = 2;
    const COPY_PATH: u32 = 3;
    const ALL: u32 = 4;
    const NONE: u32 = 5;
    const INVERT: u32 = 6;
    const PROPERTIES: u32 = 7;
    const OPTIONS: u32 = 8;
    const MAP: u32 = 9;
    const DISCONNECT: u32 = 10;
    const COMPRESS: u32 = 11;
    const PIN: u32 = 12;
    const ADD_PLACE: u32 = 13;
    const UNDO_VERBS: [&str; 2] = ["undo", "redo"];
    const PIN_VERBS: [&str; 2] = ["pintohome", "unpinfromhome"];
    const PINS: [(&str, char); 2] = [("pintohome", '\u{E718}'), ("unpinfromhome", '\u{E77A}')];
    /// The buttons a narrow window has no room for.
    const EXTRAS: u32 = 100;
    let s = bar.s;
    let asked = std::time::Instant::now();
    let background = Verbs::of(&bar.view, SVGIO_BACKGROUND, &UNDO_VERBS);
    let has = |verb: &str| background.as_ref().is_some_and(|verbs| verbs.has(verb));
    let selected = shell::has_selection(&bar.items);
    let row = |id, name: &str, glyph, enabled| {
        if enabled { CommandItem::Item(id, name.to_owned(), glyph) } else { CommandItem::Disabled(name.to_owned(), glyph) }
    };
    let mut items = Vec::new();
    if has("undo") {
        items.push(row(UNDO, s.undo, '\u{E7A7}', true));
    }
    if has("redo") {
        items.push(row(REDO, s.redo, '\u{E7A6}', true));
    }
    if !items.is_empty() {
        items.push(CommandItem::Separator);
    }
    let hidden = with(hwnd, |f| f.extras_without_room()).unwrap_or_default();
    items.extend(hidden.iter().zip(EXTRAS..).map(|(extra, id)| row(id, s.extras[*extra as usize], extra.glyph(), true)));
    let picked: Option<IShellItemArray> = selected.then(|| unsafe { bar.view.GetItemObject(SVGIO_SELECTION) }.ok()).flatten();
    let compress = picked.as_ref().and_then(menu::Compress::of);
    if compress.is_some() {
        items.push(row(COMPRESS, s.compress, '\u{F012}', true));
    }
    // Folders alone are pinned: the menu of files, which every program adds to, is not asked for.
    // SAFETY: reads attributes the items already carry.
    let folders = picked.as_ref().is_some_and(|items| unsafe { items.GetAttributes(SIATTRIBFLAGS_AND, SFGAO_FOLDER) } == Ok(SFGAO_FOLDER));
    let home = match selected {
        true if folders => Verbs::of(&bar.view, SVGIO_SELECTION, &PIN_VERBS),
        true => None,
        false => with(hwnd, |f| f.folder_verbs(&PIN_VERBS)).flatten(),
    };
    let pin = home.as_ref().and_then(|verbs| PINS.into_iter().find(|(verb, _)| verbs.has(verb)));
    if let Some((verb, glyph)) = pin {
        items.push(row(PIN, if verb == PINS[0].0 { s.pin_home } else { s.unpin_home }, glyph, true));
    }
    if selected {
        items.push(row(COPY_PATH, s.copy_path, '\u{E8C8}', true));
    }
    if with(hwnd, |f| f.on_this_pc()) == Some(true) {
        items.push(row(ADD_PLACE, s.add_place, '\u{E8F4}', true));
        items.push(row(MAP, s.map_drive, '\u{E8CE}', true));
        items.push(row(DISCONNECT, s.disconnect_drive, '\u{E8CD}', true));
    }
    if !matches!(items.last(), None | Some(CommandItem::Separator)) {
        items.push(CommandItem::Separator);
    }
    items.extend([
        row(ALL, s.select_all, '\u{E8B3}', true),
        row(NONE, s.select_none, '\u{E8E6}', true),
        row(INVERT, s.invert_selection, '\u{E746}', true),
        CommandItem::Separator,
        row(PROPERTIES, s.properties, '\u{E90F}', true),
        row(OPTIONS, s.options, '\u{E713}', true),
    ]);
    log::line(&format!("see more: {} rows in {} ms", items.len(), asked.elapsed().as_millis()));
    let Some(id) = menu::track_command_bar(bar.at, &items, false) else { return Ok(()) };
    let undo = |verb| {
        if let Some(verbs) = &background {
            verbs.run(hwnd, verb, bar.at);
        }
        Ok(())
    };
    match id {
        UNDO => undo("undo"),
        REDO => undo("redo"),
        COMPRESS => {
            if let Some(compress) = &compress {
                compress.run(0, bar.view.cast().ok().as_ref());
            }
            Ok(())
        }
        PIN => {
            if let (Some(verbs), Some((verb, _))) = (&home, pin) {
                verbs.run(hwnd, verb, bar.at);
            }
            Ok(())
        }
        COPY_PATH => {
            let paths: Vec<_> = shell::selection(&bar.view)?.iter()
                .filter_map(|item| shell::fs_path(&item.item().ok()?))
                .map(|path| format!("\"{path}\""))
                .collect();
            menus::copy_text(hwnd, &paths.join("\r\n"));
            Ok(())
        }
        ALL | NONE | INVERT => menus::select(&bar.items, |was| id == ALL || id == INVERT && !was),
        PROPERTIES => {
            with(hwnd, |f| f.show_properties(&bar.view, selected));
            Ok(())
        }
        OPTIONS => shell::run_command(hwnd, "control.exe folders", None),
        ADD_PLACE => shell::run_command(hwnd, "rundll32.exe shwebsvc.dll,AddNetPlaceRunDll", None),
        // SAFETY: Windows' own dialogs, owned by this window.
        MAP => unsafe { windows::Win32::NetworkManagement::WNet::WNetConnectionDialog(hwnd, 1) }.ok(),
        DISCONNECT => unsafe { windows::Win32::NetworkManagement::WNet::WNetDisconnectDialog(Some(hwnd), 1) }.ok(),
        _ => hidden.get((id - EXTRAS) as usize).map_or(Ok(()), |extra| run(hwnd, bar, *extra)),
    }
}

/// Runs a button that came with the folder or the selection.
fn run(hwnd: HWND, bar: &Bar, extra: Extra) -> windows_core::Result<()> {
    if extra == Extra::EmptyBin {
        // SAFETY: Windows asks before it empties the Recycle Bin.
        return unsafe { windows::Win32::UI::Shell::SHEmptyRecycleBinW(Some(hwnd), PCWSTR::null(), 0) };
    }
    let what = if extra == Extra::RestoreAll { SVGIO_ALLVIEW } else { SVGIO_SELECTION };
    // In an open archive nothing is selected: the command is the folder's own.
    let folder = extra == Extra::ExtractAll && !shell::has_selection(&bar.items);
    let wanted = [extra.verb()];
    let verbs = if folder { with(hwnd, |f| f.folder_verbs(&wanted)).flatten() } else { Verbs::of(&bar.view, what, &wanted) };
    if let Some(verbs) = verbs {
        let ran = verbs.run(hwnd, extra.verb(), bar.at);
        log::line(&format!("{extra:?}: {ran}"));
    }
    Ok(())
}
