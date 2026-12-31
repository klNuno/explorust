//! For `explorust-open.exe`: the window that already shows a folder, found as Explorer finds it,
//! in the shell's window list. Explorer brings that window in front instead of opening a second
//! one, and opens nothing more while the first is on its way.
//!
//! The list answers with one window for a folder, also when that one is on another virtual desktop
//! and a second one is here. Each window therefore carries its folder as a property (`show_folder`).

use super::shell::Pidl;
use super::shellwindows::{CLASS, location};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, S_OK};
use windows::Win32::Graphics::Dwm::{DWM_CLOAKED_SHELL, DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{IShellWindows, SHOpenFolderAndSelectItems, SWFO_INCLUDEPENDING, ShellWindows};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetPropW, IsIconic, IsWindowVisible, RemovePropW, SW_RESTORE, SetForegroundWindow, SetPropW, ShowWindowAsync,
};
use windows_core::{BOOL, HRESULT, HSTRING, Interface, PCWSTR, w};

/// How long a folder on its way is waited for. A window that never comes must not keep its folder
/// from opening.
const ON_ITS_WAY: Duration = Duration::from_secs(5);
/// How long File Explorer has to list the window it was just asked for.
const ANNOUNCED: Duration = Duration::from_secs(2);
const E_PENDING: HRESULT = HRESULT(0x8000_000A_u32 as i32);
const STEP: Duration = Duration::from_millis(20);
const FOLDER_PROP: PCWSTR = w!("explorust.folder");

enum Shown {
    No,
    OnItsWay,
    /// The window the list answers with.
    Window(HWND),
    /// The list answers with a window on another virtual desktop, and this one is here.
    Here(HWND),
    /// Only on another virtual desktop.
    Elsewhere,
}

/// Says on the window which folder it shows, by its parsing name.
pub fn show_folder(window: HWND, folder: Option<&str>) {
    // SAFETY: a property of a window of this process; its value is a number, not a pointer.
    unsafe {
        let _ = match folder {
            Some(folder) => SetPropW(window, FOLDER_PROP, Some(HANDLE(mark(folder) as _))),
            None => RemovePropW(window, FOLDER_PROP).map(drop),
        };
    }
}

/// The same number for a folder in every process of one build, never 0.
fn mark(folder: &str) -> usize {
    let mut hash = DefaultHasher::new();
    folder.to_lowercase().hash(&mut hash);
    hash.finish() as usize | 1
}

/// One folder a program asks for, or the folder of the item it wants selected.
pub struct Folder {
    list: IShellWindows,
    location: VARIANT,
    mark: usize,
    item: Option<Pidl>,
    turn: HANDLE,
}

impl Folder {
    /// Waits for the other requests for the same folder: two programs that ask while a drive wakes
    /// up would each find no window. `None` when the list cannot tell anything about `path`.
    pub fn new(path: &str, select: bool) -> Option<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
            let item = Pidl::parse(path)?;
            let (folder, item) = if select { (item.parent()?, Some(item)) } else { (item, None) };
            if !folder.is_folder() {
                return None;
            }
            let list = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER).ok()?;
            let location = location(&folder)?;
            let mut hash = DefaultHasher::new();
            folder.hash(&mut hash);
            let turn = CreateMutexW(None, false, &HSTRING::from(format!("Local\\explorust.open.{:016x}", hash.finish()))).ok()?;
            WaitForSingleObject(turn, ON_ITS_WAY.as_millis() as u32);
            Some(Self { list, location, mark: mark(&folder.display()), item, turn })
        }
    }

    fn find(&self) -> Shown {
        let (mut hwnd, mut object) = (0, std::ptr::null_mut());
        // The method itself: `windows` takes the success that carries no object for an error.
        let found = unsafe {
            (Interface::vtable(&self.list).FindWindowSW)(
                Interface::as_raw(&self.list), &self.location, &VARIANT::default(), CLASS, &mut hwnd, SWFO_INCLUDEPENDING, &mut object,
            )
        };
        let hwnd = HWND(hwnd as isize as _);
        match found {
            E_PENDING => Shown::OnItsWay,
            S_OK if unsafe { IsWindowVisible(hwnd) }.as_bool() => {
                if on_this_desktop(hwnd) {
                    Shown::Window(hwnd)
                } else {
                    marked_here(self.mark).map_or(Shown::Elsewhere, Shown::Here)
                }
            }
            // Listed just before it shows, or hidden just before it leaves the list.
            S_OK => Shown::OnItsWay,
            _ => Shown::No,
        }
    }

    /// Brings the window that shows the folder in front, with the item selected. False when a window
    /// must open: there is none, it is on another virtual desktop where nobody would see it, or
    /// Windows would select the item over there.
    pub fn bring_forward(&self) -> bool {
        let since = Instant::now();
        let window = loop {
            match self.find() {
                Shown::Window(window) => break window,
                Shown::Here(window) if self.item.is_none() => break window,
                Shown::OnItsWay if since.elapsed() < ON_ITS_WAY => std::thread::sleep(STEP),
                _ => return false,
            }
        };
        unsafe {
            if let Some(item) = &self.item {
                // Finds the same window, and selects there. If it closed meanwhile, Windows starts
                // this program again, which must not wait for this one.
                let _ = ReleaseMutex(self.turn);
                let _ = SHOpenFolderAndSelectItems(item.as_ptr(), None, 0);
            }
            if IsIconic(window).as_bool() {
                let _ = ShowWindowAsync(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
        true
    }

    /// Keeps the turn until the window asked for is found: the next request must see it.
    pub fn wait_listed(self) {
        let since = Instant::now();
        while matches!(self.find(), Shown::No | Shown::Elsewhere) && since.elapsed() < ANNOUNCED {
            std::thread::sleep(STEP);
        }
    }
}

/// The windows of another virtual desktop are cloaked by the shell. Asked of DWM: the virtual desktop
/// manager answers from the shell's own process, which could hold this one up.
fn on_this_desktop(window: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: reads a 4-byte attribute into a local.
    let _ = unsafe { DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4) };
    cloaked & DWM_CLOAKED_SHELL == 0
}

/// The front window of this desktop that shows the folder with this mark.
fn marked_here(mark: usize) -> Option<HWND> {
    struct Search {
        mark: usize,
        found: Option<HWND>,
    }
    unsafe extern "system" fn look(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search` is the local below, for the time of the enumeration.
        let search = unsafe { &mut *(search.0 as *mut Search) };
        // SAFETY: plain queries on a window the system just gave.
        let marked = unsafe { GetPropW(window, FOLDER_PROP).0 as usize == search.mark && IsWindowVisible(window).as_bool() };
        if marked && on_this_desktop(window) {
            search.found = Some(window);
        }
        BOOL::from(search.found.is_none())
    }
    let mut search = Search { mark, found: None };
    // SAFETY: the callback only runs during this call. It fails when the callback stops it: not an error.
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut search as isize)) };
    search.found
}

impl Drop for Folder {
    fn drop(&mut self) {
        // The process ends here: Windows gives the turn to the next one when the owner is gone.
        let _ = unsafe { CloseHandle(self.turn) };
    }
}

#[cfg(test)]
mod tests {
    use super::mark;

    #[test]
    fn a_folder_has_one_mark_whatever_its_case() {
        assert_eq!(mark(r"C:\Users\agent"), mark(r"c:\users\Agent"));
        assert_ne!(mark(r"C:\Users\agent"), mark(r"C:\Users"));
        assert_ne!(mark(""), 0);
    }
}
