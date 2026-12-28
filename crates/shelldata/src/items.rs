//! Shell items and app identities for a live taskbar: the pins as shell items, the
//! AppUserModelID of a window (its property store, then its process), process paths, and the
//! AppsFolder item of an AUMID. COM must be initialised on the calling thread.

use crate::{pin_identity::{PinIdentity, Shortcut}, wide};
use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HWND};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_AppUserModel_PreventPinning, PKEY_Link_Arguments, PKEY_Link_TargetParsingPath};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantToStringAlloc};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegGetValueW};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    FOLDERID_AppsFolder, FOLDERID_UserPinned, GPFIDL_DEFAULT, ILGetSize, ILIsParent, IShellFolder, IShellItem, IShellItem2, IShellLinkW,
    KF_FLAG_DEFAULT, KF_FLAG_DONT_VERIFY, SHCreateItemFromIDList, SHCreateItemInKnownFolder,
    SHBindToObject, SHGetKnownFolderPath, SHGetNameFromIDList, SHGetPathFromIDListEx, SHParseDisplayName, SIGDN_DESKTOPABSOLUTEPARSING,
    SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY, SLGP_RAWPATH, ShellLink,
};
use windows_core::{Interface, PCWSTR, PWSTR};
use std::{collections::HashSet, path::Path};

/// A taskbar pin: its identity, display name, PIDL (to launch it) and shell item (for its icon).
pub struct PinItem {
    /// Lowercase AUMID when the item has one, else the shortcut target, else its parsing name.
    pub key: String,
    /// Lowercase target path of a shortcut pin, which windows without an AUMID group on.
    pub target: Option<String>,
    pub name: String,
    pub pidl: Vec<u8>,
    pub item: IShellItem,
}

impl PinItem {
    /// Reads the shortcut's persisted launch arguments on the caller's COM worker.
    pub fn pin_identity(&self) -> PinIdentity {
        let shortcut = self.target.clone().zip(self.item.cast::<IShellItem2>().ok())
            .map(|(target, item)| shortcut(&item, target));
        PinIdentity { key: self.key.clone(), shortcut }
    }
}

pub struct LocalShortcut {
    pub path: String,
    pub name: String,
    pub explorer: bool,
}

/// The standard local TaskBar shortcut directory.
pub struct LocalPinFolder {
    physical: Vec<u8>,
    namespace: Option<Vec<u8>>,
}

impl LocalPinFolder {
    pub fn taskbar() -> Option<Self> {
        let path = local_pin_directory()?;
        Some(Self {
            physical: parse_pidl(path.to_str()?)?,
            namespace: parse_pidl(r"shell:::{1F3427C8-5C10-4210-AA03-2EE45287D668}\TaskBar"),
        })
    }

    pub fn contains(&self, pidl: &[u8]) -> bool {
        if !crate::taskband::valid_pidl(pidl) {
            return false;
        }
        // SAFETY: both PIDLs have been validated and live through the call.
        std::iter::once(&self.physical).chain(&self.namespace).any(|parent| {
            unsafe { ILIsParent(parent.as_ptr().cast(), pidl.as_ptr().cast(), true).as_bool() }
        })
    }

    /// Ask the UserPinned TaskBar folder to parse an immediate child by file name.
    pub fn parse_shortcut(&self, name: &std::ffi::OsStr) -> Option<(Vec<u8>, Vec<u8>)> {
        let parent = self.namespace.as_ref()?;
        let name = windows_core::HSTRING::from(name);
        let mut child = std::ptr::null_mut();
        // SAFETY: parent is an absolute PIDL from the shell; the folder returns an owned leaf.
        let child = unsafe {
            let folder: IShellFolder = SHBindToObject(None, parent.as_ptr().cast(), None).ok()?;
            folder.ParseDisplayName(HWND::default(), None, &name, None, &mut child, std::ptr::null_mut()).ok()?;
            take_pidl(child)?
        };
        Some((parent.clone(), child))
    }
}

pub fn local_pin_directory() -> Option<std::path::PathBuf> {
    // SAFETY: the shell returns the current user's known folder in an owned string.
    let path = take(unsafe { SHGetKnownFolderPath(&FOLDERID_UserPinned, KF_FLAG_DONT_VERIFY, None) })?;
    let path = Path::new(&path).join("TaskBar");
    fixed_drive(&path).then_some(path)
}

/// Load only the local shortcut file. Its target can be offline and is never resolved here.
pub fn local_shortcut(pidl: &[u8]) -> Option<LocalShortcut> {
    if !crate::taskband::valid_pidl(pidl) {
        return None;
    }
    let mut path = vec![0u16; 32_768];
    // SAFETY: valid PIDL and writable output buffer.
    if !unsafe { SHGetPathFromIDListEx(pidl.as_ptr().cast(), &mut path, GPFIDL_DEFAULT) }.as_bool() {
        return None;
    }
    let path = String::from_utf16(path.split(|&u| u == 0).next()?).ok()?;
    let path = Path::new(&path);
    if !fixed_drive(path) {
        return None;
    }
    let original = crate::taskband::shortcut_name(path.file_name()?.to_str()?)?;
    let shortcut = path.with_file_name(original);
    let shortcut = shortcut.to_str()?;
    let wide = wide(shortcut);
    // SAFETY: load the saved link without calling Resolve, and read its stored target and AppID.
    let explorer = unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;

        let mut target = [0u16; 260];
        let exe_is_explorer = link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32).is_ok()
            && is_explorer_exe(&String::from_utf16_lossy(target.split(|&u| u == 0).next().unwrap_or_default()));
        let id = link.cast::<IPropertyStore>().ok().and_then(|store| {
            let value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
            take(PropVariantToStringAlloc(&value))
        });
        exe_is_explorer || id.is_some_and(|id| id.eq_ignore_ascii_case("Microsoft.Windows.Explorer"))
    };
    Some(LocalShortcut { path: shortcut.to_string(), name: Path::new(original).file_stem()?.to_str()?.to_string(), explorer })
}

fn is_explorer_exe(path: &str) -> bool {
    path.rsplit(['\\', '/']).next().is_some_and(|exe| exe.eq_ignore_ascii_case("explorer.exe"))
}

fn fixed_drive(path: &Path) -> bool {
    let Some(prefix) = path.to_str().and_then(|path| path.as_bytes().get(..3)) else { return false };
    if !prefix[0].is_ascii_alphabetic() || &prefix[1..] != b":\\" {
        return false;
    }
    const DRIVE_FIXED: u32 = 3;
    let root = [u16::from(prefix[0]), b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a null-terminated drive prefix.
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_FIXED }
}

/// Bind a validated absolute PIDL on the current COM apartment.
pub fn item_from_pidl(pidl: &[u8]) -> Option<IShellItem> {
    if !crate::taskband::valid_pidl(pidl) {
        return None;
    }
    // SAFETY: the PIDL buffer is valid and lives for the call.
    unsafe { SHCreateItemFromIDList(pidl.as_ptr().cast()) }.ok()
}

/// Resolves the pin's namespace identity without opening the shortcut or its target.
pub fn pin_identity(pidl: &[u8]) -> Option<String> {
    if !crate::taskband::valid_pidl(pidl) {
        return None;
    }
    // SAFETY: the validated absolute PIDL lives through the call. take frees the name.
    let name = take(unsafe { SHGetNameFromIDList(pidl.as_ptr().cast(), SIGDN_DESKTOPABSOLUTEPARSING) })?;
    (!name.is_empty()).then(|| name.to_lowercase())
}

/// The pins of the taskbar in their order, from the Taskband blob.
pub fn taskbar_pins() -> Vec<PinItem> {
    let blob = taskband_blob();
    crate::taskband::pin_pidls(&blob)
        .into_iter()
        .filter_map(|pidl| {
            // SAFETY: `pidl` is a validated, zero-terminated ITEMIDLIST that lives for the call.
            let item2: IShellItem2 = unsafe { SHCreateItemFromIDList(pidl.as_ptr() as *const ITEMIDLIST) }.ok()?;
            let key = item_key(&item2)?;
            let target = link_target(&item2);
            let name = take(unsafe { item2.GetDisplayName(SIGDN_NORMALDISPLAY) }).unwrap_or_default();
            let item: IShellItem = windows_core::Interface::cast(&item2).ok()?;
            Some(PinItem { key, target, name, pidl, item })
        })
        .collect()
}

/// Resolves taskband pins in registry order. The shortcut directory supplies the backing
/// files for filesystem PIDLs. Its contents alone cannot distinguish pins from leftovers.
pub fn resolved_taskbar_pins() -> Vec<PinItem> {
    resolved_taskbar_pins_from_blob(&taskband_blob())
}

pub fn resolved_taskbar_pins_from_blob(blob: &[u8]) -> Vec<PinItem> {
    let mut seen = HashSet::new();
    crate::taskband::pin_pidls(blob).into_iter()
        .filter_map(resolve_pin)
        .filter(|pin| seen.insert(pin.key.clone()))
        .collect()
}

/// Resolves one validated Taskband PIDL without extracting its icon.
pub fn resolve_pin(pidl: Vec<u8>) -> Option<PinItem> {
    resolve_pin_inner(pidl, false).map(|(pin, _)| pin)
}

/// Resolves a pin and whether to route its launch to the Files replacement.
pub fn resolve_taskbar_pin(pidl: Vec<u8>) -> Option<(PinItem, bool)> {
    resolve_pin_inner(pidl, true)
}

fn resolve_pin_inner(mut pidl: Vec<u8>, classify_explorer: bool) -> Option<(PinItem, bool)> {
    if !crate::taskband::valid_pidl(&pidl) {
        return None;
    }
    // SAFETY: `pidl` has been validated as a zero-terminated ITEMIDLIST.
    let mut item: IShellItem2 = unsafe { SHCreateItemFromIDList(pidl.as_ptr().cast()) }.ok()?;
    // An AppsFolder PIDL has no filesystem path and stays in its original namespace.
    // The parsing-name fallback catches a stale filesystem PIDL even if SIGDN_FILESYSPATH fails.
    let path = take(unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) })
        .or_else(|| take(unsafe { item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) }))
        .filter(|path| Path::new(path).is_absolute());
    if let Some(path) = path.as_deref() {
        let path = Path::new(path);
        let name = path.file_name()?.to_str()?;
        let original = crate::taskband::shortcut_name(name)?;
        let shortcut = path.with_file_name(original);
        if !shortcut.is_file() {
            return None;
        }
        if original != name {
            // Reparse the actual link so identity, image and launch all use the same item.
            pidl = parse_pidl(shortcut.to_str()?)?;
            item = unsafe { SHCreateItemFromIDList(pidl.as_ptr().cast()) }.ok()?;
        }
    }
    // The shortcut is the pin. A target may be advertised, on a disconnected mapped drive,
    // or reachable only after the user signs in to a network provider.
    let key = item_key(&item)?;
    // An explicit AppUserModelID can mask an Explorer shortcut's target in the grouping key.
    let explorer = classify_explorer && (key == "microsoft.windows.explorer" || is_explorer_exe(&key)
        || (path.is_some() && !Path::new(&key).is_absolute()
            && take(unsafe { item.GetString(&PKEY_Link_TargetParsingPath) })
                .is_some_and(|target| is_explorer_exe(&target))));
    let target = link_target(&item);
    let name = take(unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) })?;
    let item = windows_core::Interface::cast(&item).ok()?;
    Some((PinItem { key, target, name, pidl, item }, explorer))
}

pub fn parse_pidl(path: &str) -> Option<Vec<u8>> {
    let path = wide(path);
    let mut pidl = std::ptr::null_mut();
    // SAFETY: the shell returns a CoTaskMemAlloc PIDL. Copy it before releasing it.
    unsafe {
        SHParseDisplayName(PCWSTR(path.as_ptr()), None, &mut pidl, 0, None).ok()?;
        take_pidl(pidl)
    }
}

/// Copy a shell-allocated PIDL and release the original.
unsafe fn take_pidl(pidl: *mut ITEMIDLIST) -> Option<Vec<u8>> {
    if pidl.is_null() {
        return None;
    }
    // SAFETY: the caller passes an owned PIDL returned by the shell.
    unsafe {
        let bytes = std::slice::from_raw_parts(pidl.cast::<u8>(), ILGetSize(Some(pidl)) as usize).to_vec();
        CoTaskMemFree(Some(pidl.cast()));
        Some(bytes)
    }
}

/// The identity a pin is matched on (lowercase).
pub fn item_key(item: &IShellItem2) -> Option<String> {
    // SAFETY: property reads on a live shell item.
    unsafe {
        let s = take(item.GetString(&PKEY_AppUserModel_ID))
            .or_else(|| take(item.GetString(&PKEY_Link_TargetParsingPath)))
            .or_else(|| take(item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)))?;
        Some(s.to_lowercase())
    }
}

/// The program a shortcut item starts (lowercase absolute path), None for other items.
pub fn link_target(item: &IShellItem2) -> Option<String> {
    // SAFETY: a property read on a live shell item.
    take(unsafe { item.GetString(&PKEY_Link_TargetParsingPath) })
        .filter(|path| Path::new(path).is_absolute())
        .map(|path| path.to_lowercase())
}

pub fn pin_shortcut(item: &IShellItem2) -> Option<Shortcut> {
    Some(shortcut(item, link_target(item)?))
}

fn shortcut(item: &IShellItem2, target: String) -> Shortcut {
    // SAFETY: reads the arguments stored on the current shell item, without launching it.
    let arguments = take(unsafe { item.GetString(&PKEY_Link_Arguments) }).unwrap_or_default();
    Shortcut { target, arguments }
}

/// The raw Taskband `Favorites` value (empty when absent).
pub fn taskband_blob() -> Vec<u8> {
    read_taskband_blob().unwrap_or_default()
}

/// Distinguish an absent Favorites value from a failed read during a refresh.
pub fn read_taskband_blob() -> windows_core::Result<Vec<u8>> {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband");
    let val = wide("Favorites");
    // SAFETY: registry reads into a buffer of the size the first call returns.
    unsafe {
        let mut len = 0u32;
        let k = PCWSTR(key.as_ptr());
        let v = PCWSTR(val.as_ptr());
        let status = RegGetValueW(HKEY_CURRENT_USER, k, v, RRF_RT_REG_BINARY, None, None, Some(&mut len));
        if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return Ok(Vec::new());
        }
        status.ok()?;
        let mut buf = vec![0u8; len as usize];
        RegGetValueW(HKEY_CURRENT_USER, k, v, RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)).ok()?;
        buf.truncate(len as usize);
        Ok(buf)
    }
}

/// The AppUserModelID a window sets in its property store (UWP frames, Edge, apps with
/// explicit IDs).
pub fn window_app_id(hwnd: HWND) -> Option<String> {
    // SAFETY: property store of a window, read and freed here.
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let pv = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let p = PropVariantToStringAlloc(&pv).ok()?;
        take_pwstr(p).filter(|s| !s.is_empty())
    }
}

/// Gives a window of ours an AppUserModelID, so that other programs' taskbars put it with that app.
/// None takes it away, which Windows asks for before the window is destroyed.
pub fn set_window_app_id(hwnd: HWND, id: Option<&str>) -> windows_core::Result<()> {
    // SAFETY: property store of the caller's own window.
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd)?;
        store.SetValue(&PKEY_AppUserModel_ID, &id.map(PROPVARIANT::from).unwrap_or_default())
    }
}

/// The AUMID of a packaged process, None for a plain desktop process.
pub fn process_app_id(pid: u32) -> Option<String> {
    // SAFETY: a limited-information handle, closed before returning.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let r = GetApplicationUserModelId(h, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(h);
        if r.0 != 0 || len == 0 {
            return None;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..n])).filter(|s| !s.is_empty())
    }
}

/// Full image path of a process.
pub fn process_path(pid: u32) -> Option<String> {
    // SAFETY: a limited-information handle, closed before returning.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// The `shell:AppsFolder` item of an AUMID (packaged apps and Start menu apps).
pub fn apps_folder_item(aumid: &str) -> Option<IShellItem> {
    let w = wide(aumid);
    // SAFETY: a known-folder child lookup by name.
    unsafe { SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, PCWSTR(w.as_ptr())).ok() }
}

/// Whether Windows allows pinning the AppsFolder item.
pub fn app_can_pin(app: &IShellItem2) -> bool {
    // SAFETY: reads a shell item property on the calling COM apartment.
    !unsafe { app.GetBool(&PKEY_AppUserModel_PreventPinning) }.is_ok_and(|value| value.as_bool())
}

/// Whether DWM hides the window (another virtual desktop, a suspended UWP frame).
pub fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: reads a 4-byte attribute into a local.
    let _ = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4) };
    cloaked != 0
}

fn take(r: windows_core::Result<PWSTR>) -> Option<String> {
    r.ok().and_then(|p| unsafe { take_pwstr(p) })
}

/// Copies and frees a CoTaskMem string.
unsafe fn take_pwstr(p: PWSTR) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: `p` is a NUL-terminated string the callee allocated with CoTaskMemAlloc.
    unsafe {
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.filter(|s| !s.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW};
    use windows_core::w;

    #[test]
    fn a_window_takes_and_gives_back_an_app_id() {
        // SAFETY: a hidden window of this test, destroyed at its end.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WS_OVERLAPPEDWINDOW, 0, 0, 10, 10, None, None, None, None).unwrap();
            assert_eq!(window_app_id(hwnd), None);
            set_window_app_id(hwnd, Some("Microsoft.Windows.Explorer")).unwrap();
            assert_eq!(window_app_id(hwnd).as_deref(), Some("Microsoft.Windows.Explorer"));
            set_window_app_id(hwnd, None).unwrap();
            assert_eq!(window_app_id(hwnd), None);
            DestroyWindow(hwnd).unwrap();
        }
    }
}
