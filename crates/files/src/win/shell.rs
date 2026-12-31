//! Shell namespace helpers: ID lists as owned bytes, names, parents, icons, the verbs the command
//! bar invokes, and the dark theme of the hosted view (uxtheme's private dark mode entry points,
//! the ones Explorer itself uses).

use std::{collections::HashSet, ffi::c_void};
use std::sync::{Arc, Mutex};
use crate::panes::Right;
use crate::start_folder::StartFolder;
use windows::Win32::Foundation::{E_ABORT, E_INVALIDARG, HANDLE, HWND, LPARAM, POINTL};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, GetLogicalDrives};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IDataObject};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE, IDropTarget};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_BINARY, REG_DWORD, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_SHIFT, SFGAO_BROWSABLE, SFGAO_FOLDER, SFGAO_LINK, SFGAO_STREAM};
use windows::Win32::UI::Controls::{SetWindowTheme, TVM_SETBKCOLOR, TVM_SETTEXTCOLOR};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetPropW, SW_SHOWNORMAL, SendMessageW, SetPropW, WM_THEMECHANGED,
};
use windows_core::{BOOL, HSTRING, Interface, PCSTR, PCWSTR, PWSTR, Result, w};

/// An ID list held as its bytes, terminator included: comparable, clonable, no COM memory.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Pidl(pub Vec<u8>);

impl Pidl {
    /// Copies and frees a COM-allocated ID list.
    pub fn take(p: *mut ITEMIDLIST) -> Option<Pidl> {
        if p.is_null() {
            return None;
        }
        // SAFETY: `p` is a valid ID list; ILGetSize counts its terminator.
        unsafe {
            let n = ILGetSize(Some(p)) as usize;
            let bytes = std::slice::from_raw_parts(p as *const u8, n).to_vec();
            CoTaskMemFree(Some(p as *const c_void));
            Some(Pidl(bytes))
        }
    }

    /// Copies an ID list the caller keeps.
    pub fn copy(p: *const ITEMIDLIST) -> Option<Pidl> {
        if p.is_null() {
            return None;
        }
        // SAFETY: as above, without freeing.
        unsafe {
            let n = ILGetSize(Some(p)) as usize;
            Some(Pidl(std::slice::from_raw_parts(p as *const u8, n).to_vec()))
        }
    }

    pub fn as_ptr(&self) -> *const ITEMIDLIST {
        self.0.as_ptr() as *const ITEMIDLIST
    }

    pub fn equivalent(&self, other: &Self) -> bool {
        unsafe { ILIsEqual(self.as_ptr(), other.as_ptr()).as_bool() }
    }

    pub fn item(&self) -> Result<IShellItem> {
        unsafe { SHCreateItemFromIDList(self.as_ptr()) }
    }

    pub fn of(item: &IShellItem) -> Option<Pidl> {
        unsafe { SHGetIDListFromObject(item).ok().and_then(Pidl::take) }
    }

    /// The parent folder's ID list, `None` for the desktop root.
    pub fn parent(&self) -> Option<Pidl> {
        let mut b = self.0.clone();
        // SAFETY: `b` is a copy of a valid ID list; ILRemoveLastID only shortens it in place.
        unsafe {
            if !ILRemoveLastID(Some(b.as_mut_ptr() as *mut ITEMIDLIST)).as_bool() {
                return None;
            }
            Pidl::copy(b.as_ptr() as *const ITEMIDLIST)
        }
    }

    /// The last item ID (relative to the parent), pointing into `self`.
    pub fn last(&self) -> *const ITEMIDLIST {
        unsafe { ILFindLastID(self.as_ptr()) }
    }

    /// Whether the item is a folder (ZIP folders included).
    pub fn is_folder(&self) -> bool {
        self.item()
            .and_then(|i| unsafe { i.GetAttributes(SFGAO_FOLDER | SFGAO_BROWSABLE) })
            .map(|a| a.0 != 0)
            .unwrap_or(false)
    }

    /// Its parsing name, for logs.
    pub fn display(&self) -> String {
        self.item().map(|i| name(&i, SIGDN_DESKTOPABSOLUTEPARSING)).unwrap_or_default()
    }

    /// Parses a path, a `shell:` name or a `search-ms:` URI.
    pub fn parse(name: &str) -> Option<Pidl> {
        Self::parse_result(name).ok()
    }

    pub fn parse_result(name: &str) -> Result<Pidl> {
        let root;
        let name = if matches!(name.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic()) {
            root = format!("{name}\\");
            &root
        } else {
            name
        };
        let w = shelldata::wide(name);
        let mut p = std::ptr::null_mut();
        unsafe { SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut p, 0, None)? };
        Pidl::take(p).ok_or_else(windows_core::Error::empty)
    }
}

impl Pidl {
    /// The name a tab or a menu shows for this place.
    pub fn title(&self) -> String {
        self.item().map(|item| name(&item, SIGDN_NORMALDISPLAY)).unwrap_or_default()
    }
}

/// Folder links have an item of their own. Browse the target to avoid launching the folder verb.
pub fn folder_target(item: &IShellItem) -> Option<Pidl> {
    let flags = unsafe { item.GetAttributes(SFGAO_FOLDER | SFGAO_BROWSABLE | SFGAO_LINK).ok()? };
    if (flags.0 & SFGAO_LINK.0) != 0 {
        if let Ok(target) = unsafe { item.BindToHandler::<_, IShellItem>(None, &BHID_LinkTargetItem) } {
            if let Some(pidl) = Pidl::of(&target).filter(Pidl::is_folder) {
                return Some(pidl);
            }
        }
    }
    (flags.0 & (SFGAO_FOLDER | SFGAO_BROWSABLE).0 != 0).then(|| Pidl::of(item)).flatten()
}

pub fn single_selection(view: &IShellView) -> Option<IShellItem> {
    let items: IShellItemArray = unsafe { view.GetItemObject(SVGIO_SELECTION).ok()? };
    (unsafe { items.GetCount().ok()? } == 1).then(|| unsafe { items.GetItemAt(0).ok() }).flatten()
}

fn take_str(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: a COM-allocated string from the shell.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

pub fn name(item: &IShellItem, sigdn: SIGDN) -> String {
    unsafe { item.GetDisplayName(sigdn).map(take_str).unwrap_or_default() }
}

/// The file system path of a folder, `None` for virtual folders.
pub fn fs_path(item: &IShellItem) -> Option<String> {
    let s = name(item, SIGDN_FILESYSPATH);
    (!s.is_empty()).then_some(s)
}

/// The breadcrumb of `item`: its ancestors below the desktop, then itself, with display names.
pub fn crumbs(item: &IShellItem) -> Vec<(String, Pidl)> {
    let mut out = Vec::new();
    let mut cur = Some(item.clone());
    while let Some(it) = cur {
        let parent = unsafe { it.GetParent().ok() };
        if parent.is_none() && !out.is_empty() {
            // `it` is the desktop root: Explorer does not show it.
            break;
        }
        if let Some(p) = Pidl::of(&it) {
            out.push((name(&it, SIGDN_NORMALDISPLAY), p));
        }
        cur = parent;
    }
    out.reverse();
    out
}

/// The Home folder of Windows 11, else This PC.
pub fn home() -> Option<Pidl> {
    Pidl::parse("shell:::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}").or_else(|| Pidl::parse("shell:MyComputerFolder"))
}

/// This PC (`::{20D04FE0-3AEA-1069-A2D8-08002B30309D}`).
pub fn this_pc() -> Option<Pidl> {
    Pidl::parse("shell:MyComputerFolder")
}

/// Tells the views of This PC to read the free space of the drives again: one prepared ahead shows
/// what it was then. Windows' own notice, which no view waits for.
pub fn free_space_changed() {
    // SAFETY: a plain query, then one notice per drive whose root is copied before it returns.
    unsafe {
        let drives = GetLogicalDrives();
        for drive in (0..26u8).filter(|drive| drives & (1 << drive) != 0) {
            let root = [u16::from(b'A' + drive), u16::from(b':'), u16::from(b'\\'), 0];
            SHChangeNotify(SHCNE_FREESPACE, SHCNF_PATHW, Some(root.as_ptr().cast()), None);
        }
    }
}

pub fn is_recycle_bin(folder: Option<&Pidl>) -> bool {
    thread_local! {
        static BIN: Option<Pidl> = Pidl::parse("shell:RecycleBinFolder");
    }
    folder.is_some() && BIN.with(|bin| bin.as_ref() == folder)
}

/// The names of the selected files, a folder's empty. None past `most`.
pub fn selected_names(view: &IShellView, most: usize) -> Option<Vec<String>> {
    if let Ok(folder_view) = view.cast::<IFolderView2>() {
        let count = unsafe { folder_view.ItemCount(SVGIO_SELECTION).unwrap_or(0) };
        if count <= 0 {
            return Some(Vec::new());
        }
        if count as usize > most {
            return None;
        }
    }
    let Ok(items) = (unsafe { view.GetItemObject::<IShellItemArray>(SVGIO_SELECTION) }) else { return Some(Vec::new()) };
    unsafe {
        let count = items.GetCount().ok()?;
        if count as usize > most {
            return None;
        }
        (0..count).map(|i| {
            let item = items.GetItemAt(i).ok()?;
            // An archive is a file and a folder at once: only its file side counts.
            let kind = item.GetAttributes(SFGAO_FOLDER | SFGAO_STREAM).unwrap_or(SFGAO_FOLDER);
            let folder = kind.contains(SFGAO_FOLDER) && !kind.contains(SFGAO_STREAM);
            Some(if folder { String::new() } else { name(&item, SIGDN_PARENTRELATIVEPARSING) })
        }).collect()
    }
}

/// `HKCU\...\Explorer\Advanced\LaunchTo`, Folder Options' "Open File Explorer to".
fn launch_to() -> Option<u32> {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
            w!("LaunchTo"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    result.is_ok().then_some(value)
}

pub fn start_folder() -> StartFolder {
    StartFolder::from_launch_to(launch_to())
}

pub fn new_tab_folder() -> StartFolder {
    StartFolder::for_new_tab(launch_to())
}

const FILES_SETTINGS: PCWSTR = w!("Software\\explorust\\Files");
const NAVIGATION_PANE: PCWSTR = w!("NavigationPane");

pub fn navigation_pane_visible() -> bool {
    let mut value = 1u32;
    let mut size = size_of::<u32>() as u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, FILES_SETTINGS, NAVIGATION_PANE, RRF_RT_REG_DWORD, None,
            Some((&mut value as *mut u32).cast()), Some(&mut size)).is_err()
            || value != 0
    }
}

pub fn set_navigation_pane_visible(visible: bool) {
    let value = u32::from(visible);
    unsafe {
        let _ = SHSetValueW(HKEY_CURRENT_USER, FILES_SETTINGS, NAVIGATION_PANE, REG_DWORD.0,
            Some((&value as *const u32).cast()), size_of::<u32>() as u32);
    }
}

const RIGHT_PANE_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Modules\\GlobalSettings\\DetailsContainer");
const RIGHT_PANE: PCWSTR = w!("DetailsContainer");

/// The pane File Explorer keeps on the right of the items, ours and Windows' own alike.
pub fn right_pane() -> Right {
    let mut value = [0u8; 8];
    let mut size = value.len() as u32;
    let read = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, RIGHT_PANE_KEY, RIGHT_PANE, RRF_RT_REG_BINARY, None,
            Some(value.as_mut_ptr().cast()), Some(&mut size))
    };
    if read.is_ok() { Right::from_bytes(&value[..size as usize]) } else { Right::None }
}

pub fn set_right_pane(right: Right) {
    let value = right.bytes();
    unsafe {
        let _ = SHSetValueW(HKEY_CURRENT_USER, RIGHT_PANE_KEY, RIGHT_PANE, REG_BINARY.0,
            Some(value.as_ptr().cast()), value.len() as u32);
    }
}

pub fn open_start_folder(folder: StartFolder) -> Option<Pidl> {
    match folder {
        StartFolder::Home => home(),
        StartFolder::ThisPc => this_pc(),
        // The known-folder ID list keeps the same Shell identity after redirection. Parse the
        // current path to bind this view and its display name to the actual folder.
        StartFolder::Downloads => unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) }
            .ok().map(take_str).and_then(|path| Pidl::parse(&path))
            .or_else(home),
    }
}

pub fn data_object(items: &[Pidl]) -> Result<IDataObject> {
    if items.is_empty() {
        return Err(E_INVALIDARG.into());
    }
    let children: Vec<_> = items.iter().map(Pidl::as_ptr).collect();
    // Absolute IDs are relative to the desktop. A selection can span multiple folders.
    let desktop = Pidl(vec![0, 0]);
    unsafe { SHCreateDataObject(Some(desktop.as_ptr()), Some(&children), None::<&IDataObject>) }
}

pub fn paste(owner: HWND, folder: &Pidl, source: &mut super::clipboard::Source) -> Result<()> {
    let destination = folder.item()?;
    if source.items.is_empty() || fs_path(&destination).is_none() {
        let shell_folder: IShellFolder = unsafe { destination.BindToHandler(None, &BHID_SFObject)? };
        return native_paste(unsafe { shell_folder.CreateViewObject(owner)? }, source);
    }
    let children: Vec<_> = source.items.iter().map(Pidl::as_ptr).collect();
    let same_folder = source.items.iter().all(|item| item.parent().as_ref() == Some(folder));
    let mut flags = FOF_ALLOWUNDO | FOFX_ADDUNDORECORD;
    if !source.is_cut() && same_folder {
        flags |= FOF_RENAMEONCOLLISION;
    }
    unsafe {
        let items = SHCreateShellItemArrayFromIDLists(&children)?;
        let op = file_operation(owner, flags)?;
        if source.is_cut() {
            let moved = Arc::new(Mutex::new(Vec::new()));
            let sink: IFileOperationProgressSink = super::move_progress::Progress(moved.clone()).into();
            let cookie = op.Advise(&sink)?;
            let result = op.MoveItems(&items, &destination).and_then(|()| complete_operation(&op));
            let _ = op.Unadvise(cookie);
            let moved = std::mem::take(&mut *moved.lock().unwrap());
            let exact: HashSet<_> = moved.iter().collect();
            // A provider can also report moves of children of a selected folder.
            let completed: Vec<_> = source.items.iter().filter(|item| {
                exact.contains(item) || moved.iter().any(|done| ILIsEqual(done.as_ptr(), item.as_ptr()).as_bool())
            }).cloned().collect();
            let complete = completed.len() == source.items.len();
            source.finish_move(completed, complete);
            return result.and_then(|()| if complete { Ok(()) } else { Err(E_ABORT.into()) });
        }
        op.CopyItems(&items, &destination)?;
        complete_operation(&op)
    }
}

pub fn paste_into(owner: HWND, selection: &Pidl, source: &mut super::clipboard::Source) -> Result<()> {
    let item = selection.item()?;
    if let Some(folder) = folder_target(&item) {
        paste(owner, &folder, source)
    } else {
        let target = unsafe { item.BindToHandler(None, &BHID_SFUIObject)? };
        native_paste(target, source)
    }
}

fn native_paste(target: IDropTarget, source: &mut super::clipboard::Source) -> Result<()> {
    let data = source.for_drop()?;
    let (keys, mut effect) = if source.is_cut() { (MK_SHIFT, DROPEFFECT_MOVE) } else { (MK_CONTROL, DROPEFFECT_COPY) };
    let at = POINTL::default();
    unsafe {
        target.DragEnter(&data, keys, at, &mut effect)?;
        if effect == DROPEFFECT_NONE {
            let _ = target.DragLeave();
            return Err(E_ABORT.into());
        }
        target.Drop(&data, keys, at, &mut effect)?;
    }
    source.drop_completed(&data);
    Ok(())
}

pub fn open_item(owner: HWND, item: &Pidl) -> Result<()> {
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_IDLIST,
        hwnd: owner,
        lpIDList: item.as_ptr().cast_mut().cast(),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }
}

/// `text` with its `%VARIABLES%` replaced; the unknown ones stay as typed.
pub fn expand_variables(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let source = HSTRING::from(text);
    let mut out = vec![0u16; 32_768];
    let written = unsafe { ExpandEnvironmentStringsW(&source, Some(&mut out)) } as usize;
    if written == 0 || written > out.len() {
        return text.to_owned();
    }
    String::from_utf16_lossy(&out[..written - 1])
}

/// Runs a command typed in the address box, in the folder on screen. Windows says itself what it
/// cannot find.
pub fn run_command(owner: HWND, text: &str, folder: Option<&str>) -> Result<()> {
    let (program, arguments) = crate::command_line::split(text, |path| std::path::Path::new(path).is_file());
    let (program, arguments, folder) = (HSTRING::from(program), HSTRING::from(arguments), folder.map(HSTRING::from));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        hwnd: owner,
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        lpDirectory: folder.as_ref().map_or(PCWSTR::null(), |folder| PCWSTR(folder.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }
}

pub fn new_folder(owner: HWND, folder: &IShellItem, name: &str) -> Result<()> {
    unsafe {
        let op = file_operation(owner, FOF_RENAMEONCOLLISION | FOF_NOCONFIRMMKDIR)?;
        op.NewItem(folder, FILE_ATTRIBUTE_DIRECTORY.0, &HSTRING::from(name), PCWSTR::null(), None::<&IFileOperationProgressSink>)?;
        complete_operation(&op)
    }
}

pub fn delete_items(owner: HWND, items: &[Pidl]) -> Result<()> {
    let children: Vec<_> = items.iter().map(Pidl::as_ptr).collect();
    unsafe {
        let selection = SHCreateShellItemArrayFromIDLists(&children)?;
        let op = file_operation(owner, FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOFX_RECYCLEONDELETE)?;
        op.DeleteItems(&selection)?;
        complete_operation(&op)
    }
}

fn file_operation(owner: HWND, flags: FILEOPERATION_FLAGS) -> Result<IFileOperation> {
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        if !owner.is_invalid() {
            op.SetOwnerWindow(owner)?;
        }
        op.SetOperationFlags(flags)?;
        Ok(op)
    }
}

fn complete_operation(op: &IFileOperation) -> Result<()> {
    unsafe {
        op.PerformOperations()?;
        if op.GetAnyOperationsAborted()?.as_bool() {
            return Err(windows::Win32::Foundation::E_ABORT.into());
        }
        Ok(())
    }
}

pub fn selection(view: &IShellView) -> Result<Vec<Pidl>> {
    let selection: IShellItemArray = unsafe { view.GetItemObject(SVGIO_SELECTION)? };
    item_ids(&selection)
}

pub fn view_folder(view: &IShellView) -> Option<Pidl> {
    unsafe {
        let folder: IPersistFolder2 = view.cast::<IFolderView2>().ok()?.GetFolder().ok()?;
        Pidl::take(folder.GetCurFolder().ok()?)
    }
}

pub fn item_ids(items: &IShellItemArray) -> Result<Vec<Pidl>> {
    unsafe {
        (0..items.GetCount()?)
            .map(|i| Pidl::of(&items.GetItemAt(i)?).ok_or_else(windows_core::Error::empty))
            .collect()
    }
}

pub fn has_selection(view: &IFolderView2) -> bool {
    unsafe { view.ItemCount(SVGIO_SELECTION).unwrap_or(0) > 0 }
}

/// uxtheme ordinals: 133 AllowDarkModeForWindow, 135 SetPreferredAppMode, 136 FlushMenuThemes.
fn uxtheme(ordinal: usize) -> Option<unsafe extern "system" fn() -> isize> {
    unsafe {
        let m = LoadLibraryW(w!("uxtheme.dll")).ok()?;
        GetProcAddress(m, PCSTR(ordinal as *const u8))
    }
}

/// Dark menus and dark common controls for the whole process (`SetPreferredAppMode(ForceDark)`).
pub fn dark_process() {
    unsafe {
        if let Some(f) = uxtheme(135) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set(2);
        }
        if let Some(f) = uxtheme(136) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}

pub fn allow_dark(hwnd: HWND) {
    unsafe {
        if let Some(f) = uxtheme(133) {
            let allow: unsafe extern "system" fn(HWND, BOOL) -> BOOL = std::mem::transmute(f);
            let _ = allow(hwnd, true.into());
        }
    }
}

/// The color of Explorer's dark navigation pane that `msg` sets, when it sets one.
pub fn tree_color(msg: u32) -> Option<LPARAM> {
    match msg {
        TVM_SETBKCOLOR => Some(LPARAM(0x0019_1919)),
        TVM_SETTEXTCOLOR => Some(LPARAM(0x00FF_FFFF)),
        _ => None,
    }
}

/// Property of a window that has the dark theme.
const THEMED: PCWSTR = w!("explorust.themed");

unsafe extern "system" fn dark_child(h: HWND, _: LPARAM) -> BOOL {
    // The navigation pane outlives the views. Themed again at each folder, its scroll bar turned
    // white until it painted again.
    if !unsafe { GetPropW(h, THEMED) }.is_invalid() {
        return true.into();
    }
    let _ = unsafe { SetPropW(h, THEMED, Some(HANDLE(h.0))) };
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    let class = String::from_utf16_lossy(&buf[..n]);
    let theme = match class.as_str() {
        "DirectUIHWND" => Some(w!("DarkMode_ItemsView")),
        "SysListView32" => Some(w!("DarkMode_ItemsView")),
        "SysTreeView32" | "SysHeader32" | "ScrollBar" | "NamespaceTreeControl" => Some(w!("DarkMode_Explorer")),
        _ => None,
    };
    allow_dark(h);
    if let Some(t) = theme {
        unsafe {
            let _ = SetWindowTheme(h, t, PCWSTR::null());
        }
    }
    unsafe {
        if class == "SysTreeView32" {
            for msg in [TVM_SETBKCOLOR, TVM_SETTEXTCOLOR] {
                SendMessageW(h, msg, None, tree_color(msg));
            }
        }
        SendMessageW(h, WM_THEMECHANGED, None, None)
    };
    true.into()
}

/// Dark theme on every window the browser created under `root` since the last call.
pub fn dark_children(root: HWND) {
    unsafe {
        let _ = EnumChildWindows(Some(root), Some(dark_child), LPARAM(0));
    }
}

/// The icon of `item` as premultiplied BGRA at `px`.
pub fn icon(item: &IShellItem, px: i32) -> Option<(u32, u32, Vec<u8>)> {
    shelldata::icons::premultiplied_icon_for_item(item, px)
}

