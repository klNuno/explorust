//! For `explorust-open.exe`: the window that already shows a folder, found as Explorer finds it,
//! in the shell's window list. Explorer brings that window in front instead of opening a second
//! one, and opens nothing more while the first is on its way.

use super::shell::Pidl;
use super::shellwindows::{CLASS, location};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, S_OK};
use windows::Win32::System::Com::{CLSCTX_ALL, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IShellWindows, IVirtualDesktopManager, SHOpenFolderAndSelectItems, SWFO_INCLUDEPENDING, ShellWindows, VirtualDesktopManager,
};
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindowAsync};
use windows_core::{HRESULT, HSTRING, Interface};

/// How long a folder on its way is waited for. A window that never comes must not keep its folder
/// from opening.
const ON_ITS_WAY: Duration = Duration::from_secs(5);
/// How long File Explorer has to list the window it was just asked for.
const ANNOUNCED: Duration = Duration::from_secs(2);
const E_PENDING: HRESULT = HRESULT(0x8000_000A_u32 as i32);
const STEP: Duration = Duration::from_millis(20);

enum Shown {
    No,
    OnItsWay,
    Window(HWND),
}

/// One folder a program asks for, or the folder of the item it wants selected.
pub struct Folder {
    list: IShellWindows,
    location: VARIANT,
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
            Some(Self { list, location, item, turn })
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
            S_OK if unsafe { IsWindowVisible(hwnd) }.as_bool() => Shown::Window(hwnd),
            // Listed just before it shows, or hidden just before it leaves the list.
            S_OK => Shown::OnItsWay,
            _ => Shown::No,
        }
    }

    /// Brings the window that shows the folder in front, with the item selected. False when there
    /// is none to wait for, or it is on another virtual desktop, where nobody would see it.
    pub fn bring_forward(&self) -> bool {
        let since = Instant::now();
        let window = loop {
            match self.find() {
                Shown::Window(window) if on_this_desktop(window) => break window,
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

    /// Keeps the turn until the window asked for is listed.
    pub fn wait_listed(self) {
        let since = Instant::now();
        while matches!(self.find(), Shown::No) && since.elapsed() < ANNOUNCED {
            std::thread::sleep(STEP);
        }
    }
}

fn on_this_desktop(window: HWND) -> bool {
    // SAFETY: documented COM calls on a thread `Folder::new` initialized; the object is dropped here.
    unsafe {
        CoCreateInstance::<_, IVirtualDesktopManager>(&VirtualDesktopManager, None, CLSCTX_ALL)
            .and_then(|desktops| desktops.IsWindowOnCurrentVirtualDesktop(window))
            .map_or(true, |here| here.as_bool())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // The process ends here: Windows gives the turn to the next one when the owner is gone.
        let _ = unsafe { CloseHandle(self.turn) };
    }
}
