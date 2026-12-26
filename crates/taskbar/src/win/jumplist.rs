//! A button's jump list data through Windows' own lists, by AppUserModelID: the pinned, recent and
//! frequent items Windows keeps for the app, and the categories and tasks the app gave
//! (`ICustomDestinationList`). The documented interfaces only write these lists, or give the
//! recent items; the ones Explorer reads them with are declared here, their methods in the vtable
//! order of Microsoft's public symbols. When Windows no longer has them, the recent items stay.

#![allow(non_snake_case)]

use super::actions::{Launch, Shortcut};
use super::{log, trayhost};
use crate::jump::{self, Section, Title};
use shelldata::{Image, items};
use std::ffi::c_void;
use windows::Win32::Storage::EnhancedStorage::PKEY_Title;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, GetDriveTypeW};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistStream, STREAM_SEEK_END, STREAM_SEEK_SET};
use windows::Win32::UI::Shell::Common::{IObjectArray, ITEMIDLIST};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    ADLT_RECENT, ApplicationDocumentLists, DestinationList, IApplicationDocumentLists, IShellItem, IShellLinkW,
    SHCreateItemFromIDList, SHCreateItemFromParsingName, SHCreateMemStream, SHLoadIndirectString, SIGDN_DESKTOPABSOLUTEPARSING,
    SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, SIGDN_NORMALDISPLAY,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, PrivateExtractIconsW};
use windows_core::{BOOL, GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, PWSTR, interface};

const DRIVE_REMOTE: u32 = 4;
const AUTOMATIC_LIST: GUID = GUID::from_u128(0xf0ae1542_f497_484b_a175_a20db09144ba);
/// `DESTLISTTYPE`.
const PINNED: i32 = 0;
const RECENT: i32 = 1;
const FREQUENT: i32 = 2;
/// Pinned items come with the recent ones, so more are read than shown.
const READ: u32 = 30;

/// `CAutomaticDestinationList`.
#[interface("e9c5ef8d-fd41-4f72-ba87-eb03bad5817c")]
unsafe trait IAutomaticDestinationList: IUnknown {
    fn Initialize(&self, app: PCWSTR, _path: PCWSTR, _name: PCWSTR) -> HRESULT;
    fn HasList(&self, has: *mut BOOL) -> HRESULT;
    fn GetList(&self, kind: i32, max: u32, flags: u32, iid: *const GUID, list: *mut *mut c_void) -> HRESULT;
    fn AddUsagePoint(&self, item: *mut c_void) -> HRESULT;
    /// `index`: the place among the pinned items, or [`PIN_LAST`], or [`UNPIN`].
    fn PinItem(&self, item: *mut c_void, index: i32) -> HRESULT;
    fn IsPinned(&self, item: *mut c_void, pinned: *mut BOOL) -> HRESULT;
    fn RemoveDestination(&self, item: *mut c_void) -> HRESULT;
}

const PIN_LAST: i32 = -1;
const UNPIN: i32 = -2;

/// `CDestinationList`'s `IInternalCustomDestinationList`.
#[interface("507101cd-f6ad-46c8-8e20-eeb9e6bac47f")]
unsafe trait ICustomLists: IUnknown {
    fn SetMinItems(&self, count: u32) -> HRESULT;
    fn SetApplicationID(&self, app: PCWSTR) -> HRESULT;
    fn GetSlotCount(&self, count: *mut u32) -> HRESULT;
    fn GetCategoryCount(&self, count: *mut u32) -> HRESULT;
    fn GetCategory(&self, index: u32, flags: i32, category: *mut Category) -> HRESULT;
    fn DeleteCategory(&self, index: u32, _all: BOOL) -> HRESULT;
    fn EnumerateCategoryDestinations(&self, index: u32, iid: *const GUID, list: *mut *mut c_void) -> HRESULT;
    fn RemoveDestination(&self, item: *mut c_void) -> HRESULT;
}

/// `APPDESTCATEGORY`, with room after the fields of this build.
#[repr(C)]
#[derive(Default)]
struct Category {
    /// 0 named by the app, 1 known (recent or frequent), 2 tasks.
    kind: i32,
    /// The name (CoTaskMem) or `KNOWNDESTCATEGORY` (1 frequent, 2 recent).
    name: usize,
    items: u32,
    separators: u32,
    _room: [usize; 8],
}

/// What an item opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub path: String,
    pub args: String,
}

pub struct Item {
    pub label: String,
    pub icon: Option<Image>,
    pub target: Target,
    /// The shell's own object, what its lists are changed with.
    object: Option<IUnknown>,
    picture: Picture,
}

/// Where the icon comes from, read for the items shown alone.
enum Picture {
    Item(IShellItem),
    /// An icon of a file by its index, else the icon of the program.
    File(String, i32),
}

impl Item {
    /// What a click starts. A task is a shortcut and runs as one: its whole command line, its
    /// folder, its window and its administrator mark.
    pub fn launch(&self) -> Launch {
        let link = match &self.picture {
            Picture::File(..) => self.object.as_ref().and_then(|object| object.cast::<IShellLinkW>().ok()),
            Picture::Item(_) if !self.target.args.is_empty() => self.object.as_ref().and_then(|object| object.cast().ok()),
            Picture::Item(_) => None,
        };
        match link.map(|link| saved(&link)) {
            Some(Ok(bytes)) => return Launch::Link(Shortcut(bytes)),
            Some(Err(e)) => log::line(&format!("jump list: {:?} cannot be copied: {e}", self.target)),
            None => {}
        }
        let Target { path, args } = self.target.clone();
        if args.is_empty() { Launch::Path(path) } else { Launch::Command(path, args) }
    }

    fn load_icon(&mut self, px: i32) {
        let far = remote(&self.target.path) || matches!(&self.picture, Picture::File(source, _) if remote(source));
        self.icon = match &self.picture {
            // A share that no longer answers would hold the bar.
            _ if far => kind_icon(&self.target.path, px),
            Picture::Item(item) => shelldata::icons::icon_for_item(item, px),
            Picture::File(source, index) => extract(source, *index, px).or_else(|| shelldata::icons::icon_for_path(&self.target.path, px)),
        };
    }
}

/// Whether a path leads to another machine, told without asking it.
fn remote(path: &str) -> bool {
    let root = path.get(..3).filter(|root| root.ends_with(r":\"));
    // SAFETY: reads the kind of a drive letter, known to Windows itself.
    path.starts_with(r"\\") || root.is_some_and(|root| unsafe { GetDriveTypeW(&HSTRING::from(root)) } == DRIVE_REMOTE)
}

/// The icon Windows gives a kind of file, from its name alone.
fn kind_icon(path: &str, px: i32) -> Option<Image> {
    let folder = !path.rsplit('\\').next().unwrap_or(path).contains('.');
    let kind = if folder { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
    let mut info = SHFILEINFOW::default();
    let flags = SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES;
    // SAFETY: fills a local structure without reading the file; the icon is destroyed after the copy.
    unsafe {
        let found = SHGetFileInfoW(&HSTRING::from(path), kind, Some(&mut info), size_of::<SHFILEINFOW>() as u32, flags);
        if found == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let image = trayhost::icon_image(info.hIcon.0 as isize, px);
        let _ = DestroyIcon(info.hIcon);
        image
    }
}

/// A shortcut as the bytes of its file, for another thread.
fn saved(link: &IShellLinkW) -> windows_core::Result<Vec<u8>> {
    // SAFETY: writes a live link to a stream in memory and reads it back into a buffer of its size.
    unsafe {
        let stream = SHCreateMemStream(None).ok_or_else(windows_core::Error::from_thread)?;
        link.cast::<IPersistStream>()?.Save(&stream, false)?;
        let mut size = 0;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut bytes = vec![0u8; size as usize];
        let mut read = 0;
        stream.Read(bytes.as_mut_ptr().cast(), bytes.len() as u32, Some(&mut read)).ok()?;
        bytes.truncate(read as usize);
        Ok(bytes)
    }
}

/// A change to one item of an app's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Pin,
    Unpin,
    Remove,
}

/// Pins, unpins or removes an item, as the list's own buttons do in Explorer. Windows writes the
/// list and tells who shows it.
pub fn change(app_id: &str, item: &Item, change: Change) -> bool {
    let Some(object) = &item.object else { return false };
    let id = HSTRING::from(app_id);
    let raw = object.as_raw();
    // SAFETY: the interfaces are asked by their IIDs; the item outlives the calls.
    let done = unsafe {
        let automatic = || -> windows_core::Result<IAutomaticDestinationList> {
            let list: IAutomaticDestinationList = CoCreateInstance(&AUTOMATIC_LIST, None, CLSCTX_INPROC_SERVER)?;
            list.Initialize(PCWSTR(id.as_ptr()), PCWSTR::null(), PCWSTR::null()).ok()?;
            Ok(list)
        };
        match change {
            Change::Pin => automatic().and_then(|list| list.PinItem(raw, PIN_LAST).ok()),
            Change::Unpin => automatic().and_then(|list| list.PinItem(raw, UNPIN).ok()),
            Change::Remove => {
                // In the recent items, in a category the app gave, or in both.
                let own = CoCreateInstance::<_, ICustomLists>(&DestinationList, None, CLSCTX_INPROC_SERVER)
                    .and_then(|list| list.SetApplicationID(PCWSTR(id.as_ptr())).ok().and_then(|()| list.RemoveDestination(raw).ok()));
                automatic().and_then(|list| list.RemoveDestination(raw).ok()).or(own)
            }
        }
    };
    log::line(&format!("jump list {app_id}: {change:?}: {}", done.as_ref().map_or_else(|e| e.to_string(), |()| "done".into())));
    done.is_ok()
}

fn take(p: windows_core::Result<PWSTR>) -> Option<String> {
    let p = p.ok()?;
    // SAFETY: a CoTaskMem string from the shell, freed after the copy.
    unsafe {
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

fn names(item: &IShellItem) -> Option<(String, String)> {
    // SAFETY: name reads on a live shell item.
    unsafe { Some((take(item.GetDisplayName(SIGDN_NORMALDISPLAY))?, take(item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING))?)) }
}

fn from_item(item: &IShellItem) -> Option<Item> {
    let (label, path) = names(item)?;
    let target = Target { path, args: String::new() };
    Some(Item { label, icon: None, target, object: item.cast().ok(), picture: Picture::Item(item.clone()) })
}

/// Text that may name a resource (`@file,-id`).
fn resolved(text: String) -> String {
    if !text.starts_with('@') {
        return text;
    }
    let mut buf = [0u16; 512];
    // SAFETY: fills a local buffer.
    match unsafe { SHLoadIndirectString(&HSTRING::from(&text), &mut buf, None) } {
        Ok(()) => String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)]),
        Err(_) => text,
    }
}

fn wide_str(buf: &[u16]) -> String {
    String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())])
}

/// The place a link leads to, with the name and the icon the shell gives it.
fn destination(link: &IShellLinkW) -> Option<Item> {
    // SAFETY: the ID list is freed after the item is made from it.
    unsafe {
        let pidl = link.GetIDList().ok().filter(|p| !p.is_null())?;
        let item = SHCreateItemFromIDList::<IShellItem>(pidl as *const ITEMIDLIST);
        CoTaskMemFree(Some(pidl as _));
        from_item(&item.ok()?)
    }
}

/// A shortcut an app put in its list. None for a separator, which leads nowhere.
fn from_link(link: &IShellLinkW) -> Option<Item> {
    let mut buf = [0u16; 1024];
    // SAFETY: reads of a live link into local buffers.
    unsafe {
        let text = |r: windows_core::Result<()>, buf: &[u16]| r.ok().map(|()| wide_str(buf)).filter(|s| !s.is_empty());
        let args = text(link.GetArguments(&mut buf), &buf).unwrap_or_default();
        let title = link.cast::<IPropertyStore>().and_then(|store| store.GetValue(&PKEY_Title));
        let title = title.ok().and_then(|value| take(PropVariantToStringAlloc(&value))).filter(|t| !t.is_empty());
        if args.is_empty() && title.is_none() && let Some(item) = destination(link) {
            return Some(Item { object: link.cast().ok(), ..item });
        }
        let Some(path) = text(link.GetPath(&mut buf, std::ptr::null_mut(), 0), &buf) else {
            // A packaged app's task leads to the app, not to a file.
            let app = destination(link)?;
            let label = title.map(resolved).or_else(|| text(link.GetDescription(&mut buf), &buf)).unwrap_or(app.label);
            return Some(Item { label, target: Target { args, ..app.target }, object: link.cast().ok(), ..app });
        };
        let label = title.map(resolved).or_else(|| text(link.GetDescription(&mut buf), &buf)).unwrap_or_else(|| {
            path.rsplit('\\').next().unwrap_or(&path).to_string()
        });
        let mut index = 0;
        let source = text(link.GetIconLocation(&mut buf, &mut index), &buf).unwrap_or_else(|| path.clone());
        Some(Item { label, icon: None, target: Target { path, args }, object: link.cast().ok(), picture: Picture::File(source, index) })
    }
}

/// Icon `index` of a file at `px` pixels.
fn extract(file: &str, index: i32, px: i32) -> Option<Image> {
    let mut name = [0u16; 260];
    let wide: Vec<u16> = file.encode_utf16().collect();
    name.get_mut(..wide.len()).filter(|_| wide.len() < 260)?.copy_from_slice(&wide);
    let mut icon = [HICON::default()];
    // SAFETY: a local name and a local slot; the icon is destroyed after the copy.
    unsafe {
        if PrivateExtractIconsW(&name, index, px, px, Some(&mut icon), None, 0) != 1 || icon[0].is_invalid() {
            return None;
        }
        let image = trayhost::icon_image(icon[0].0 as isize, px);
        let _ = DestroyIcon(icon[0]);
        image
    }
}

fn read(list: &IObjectArray) -> Vec<Item> {
    // SAFETY: COM calls on this STA thread; objects are released when dropped.
    unsafe {
        let count = list.GetCount().unwrap_or(0);
        (0..count)
            .filter_map(|i| match list.GetAt::<IShellItem>(i) {
                Ok(item) => from_item(&item),
                Err(_) => from_link(&list.GetAt::<IShellLinkW>(i).ok()?),
            })
            .collect()
    }
}

/// An app's lists: pinned items, categories (None when the app gave none), recent items.
fn lists(app_id: &str, frequent: bool) -> windows_core::Result<(Vec<Item>, Option<Vec<Section<Item>>>, Section<Item>)> {
    let id = HSTRING::from(app_id);
    // SAFETY: the interfaces are asked by their IIDs, so another build answers E_NOINTERFACE; every
    // buffer outlives its call.
    unsafe {
        let automatic: IAutomaticDestinationList = CoCreateInstance(&AUTOMATIC_LIST, None, CLSCTX_INPROC_SERVER)?;
        automatic.Initialize(PCWSTR(id.as_ptr()), PCWSTR::null(), PCWSTR::null()).ok()?;
        let list = |kind: i32| -> Vec<Item> {
            let mut raw = std::ptr::null_mut();
            if let Err(e) = automatic.GetList(kind, READ, 0, &IObjectArray::IID, &mut raw).ok() {
                log::line(&format!("jump list {app_id}: list {kind}: {e}"));
                return Vec::new();
            }
            if raw.is_null() { Vec::new() } else { read(&IObjectArray::from_raw(raw)) }
        };
        let known = |frequent: bool| Section {
            title: if frequent { Title::Frequent } else { Title::Recent },
            items: list(if frequent { FREQUENT } else { RECENT }),
        };
        let custom: ICustomLists = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        let mut count = 0;
        if custom.SetApplicationID(PCWSTR(id.as_ptr())).is_err() || custom.GetCategoryCount(&mut count).is_err() {
            count = 0;
        }
        let mut categories = Vec::new();
        for index in 0..count {
            let mut category = Category::default();
            if custom.GetCategory(index, 1, &mut category).is_err() {
                continue;
            }
            if category.kind == 1 {
                categories.push(known(category.name as u32 as i32 == 1));
                continue;
            }
            let title = if category.kind == 2 {
                Title::Tasks
            } else {
                Title::Named(resolved(take(Ok(PWSTR(category.name as *mut u16))).unwrap_or_default()))
            };
            let mut raw = std::ptr::null_mut();
            if custom.EnumerateCategoryDestinations(index, &IObjectArray::IID, &mut raw).is_ok() && !raw.is_null() {
                categories.push(Section { title, items: read(&IObjectArray::from_raw(raw)) });
            }
        }
        let recent = if count == 0 { known(frequent) } else { Section { title: Title::Recent, items: Vec::new() } };
        Ok((list(PINNED), (count > 0).then_some(categories), recent))
    }
}

/// The recent items alone, through the documented interface.
fn recent(app_id: &str) -> windows_core::Result<Vec<Item>> {
    // SAFETY: COM calls on this STA thread; objects are released when dropped.
    unsafe {
        let lists: IApplicationDocumentLists = CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER)?;
        lists.SetAppID(&HSTRING::from(app_id))?;
        Ok(read(&lists.GetList::<IObjectArray>(ADLT_RECENT, READ)?))
    }
}

/// The sections of an app's jump list, icons at `px` pixels. `tracked`: Windows may show recent
/// items (Settings > Personalization > Start). `frequent`: File Explorer's list.
pub fn sections(app_id: &str, px: i32, tracked: bool, frequent: bool) -> Vec<Section<Item>> {
    let (pinned, mut categories, mut shown) = lists(app_id, frequent).unwrap_or_else(|e| {
        log::line(&format!("jump list {app_id}: {e}, recent items only"));
        let items = recent(app_id).unwrap_or_else(|e| {
            log::line(&format!("jump list {app_id}: no recent items: {e}"));
            Vec::new()
        });
        (Vec::new(), None, Section { title: Title::Recent, items })
    });
    if !tracked {
        shown.items.clear();
        if let Some(categories) = &mut categories {
            categories.retain(|c| c.title == Title::Tasks);
        }
    }
    let mut sections = jump::sections(pinned, categories, shown, |a, b| {
        a.target.path.eq_ignore_ascii_case(&b.target.path) && a.target.args == b.target.args
    });
    sections.iter_mut().flat_map(|section| &mut section.items).for_each(|item| item.load_icon(px));
    sections
}

/// The id of a program that gives none, from where it is installed.
pub fn implicit_id(exe: &str) -> String {
    let folder = |name: &str, below: &str| std::env::var(name).map(|p| format!("{p}{below}")).unwrap_or_default();
    let folders = [
        (folder("ProgramFiles(x86)", ""), jump::PROGRAM_FILES_X86),
        (folder("ProgramFiles", ""), jump::PROGRAM_FILES),
        (folder("windir", r"\System32"), jump::SYSTEM),
        (folder("windir", ""), jump::WINDOWS),
    ];
    let folders: Vec<(&str, &str)> = folders.iter().filter(|f| !f.0.is_empty()).map(|(p, g)| (p.as_str(), *g)).collect();
    jump::implicit_id(exe, &folders)
}

/// The shell item of an app: its AppsFolder entry by AUMID, else its exe.
fn app_item(id: &str, exe: &str) -> Option<IShellItem> {
    if !id.contains('\\') {
        if let Some(i) = items::apps_folder_item(id) {
            return Some(i);
        }
    }
    // SAFETY: a parsing-name lookup.
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(exe), None).ok() }
}

/// The app's display name, the jump list's launch entry.
pub fn app_name(id: &str, exe: &str) -> String {
    let name = app_item(id, exe).and_then(|i| names(&i)).map(|(n, _)| n);
    let name = name.unwrap_or_else(|| exe.rsplit('\\').next().unwrap_or(exe).to_string());
    name.strip_suffix(".exe").map(str::to_string).unwrap_or(name)
}

/// The app's own icon, beside its name.
pub fn app_icon(id: &str, exe: &str, px: i32) -> Option<Image> {
    shelldata::icons::icon_for_item(&app_item(id, exe)?, px)
}
