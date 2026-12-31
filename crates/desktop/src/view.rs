//! Windows' own desktop view: the desktop IShellFolder's IShellView in Progman, with the desktop
//! folder settings. Icons, the context menu, rename, drag and drop, change notifications and the
//! saved icon layout all come from it.

use crate::browser::Browser;
use crate::layout::{self, Rect, Work};
use crate::{log, reg, screen};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Controls::LVM_SETWORKAREAS;
use windows::Win32::UI::Shell::{
    FOLDERSETTINGS, FOLDERVIEWMODE, FVM_ICON, IFolderView2, IObjectProvider, IShellBrowser, IShellView,
    SHGetDesktopFolder,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, MONITORINFOF_PRIMARY, SendMessageW};
use windows_core::{ComObject, GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, interface, w};

const SVUIA_DEACTIVATE: u32 = 0;
const SVUIA_ACTIVATE_NOFOCUS: u32 = 1;
const BAG: &str = r"Software\Microsoft\Windows\Shell\Bags\1\Desktop";

pub struct Desk {
    pub view: IShellView,
    pub browser: ComObject<Browser>,
    /// SHELLDLL_DefView.
    pub hwnd: HWND,
}

pub fn create(progman: HWND, client: Rect) -> windows_core::Result<Desk> {
    let hide = reg::dword(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "HideIcons") == Some(1);
    let flags = layout::view_flags(reg::dword(BAG, "FFlags"), hide);
    let fs = FOLDERSETTINGS { ViewMode: FVM_ICON.0 as u32, fFlags: flags };
    let rc = edges(&client);
    // SAFETY: shell calls on this STA thread; the browser outlives the view window.
    unsafe {
        let folder = SHGetDesktopFolder()?;
        let view: IShellView = folder.CreateViewObject(progman)?;
        let browser = ComObject::new(Browser::new(progman));
        *browser.view.borrow_mut() = Some(view.clone());
        let sb: IShellBrowser = browser.to_interface();
        let hwnd = view.CreateViewWindow(None, &fs, &sb, &rc)?;
        let _ = view.UIActivate(SVUIA_ACTIVATE_NOFOCUS);
        // Right-click, the menu key and Shift+F10 show the Windows 11 menu (crates/menu).
        menu::hook(&view);
        log::line(&format!("view {:?} flags {flags:#x}", hwnd.0));
        if let Ok(fv) = view.cast::<IFolderView2>() {
            let mut mode = FOLDERVIEWMODE(0);
            let mut size = 0;
            let _ = fv.GetViewModeAndIconSize(&mut mode, &mut size);
            let want = reg::dword(BAG, "IconSize").map(|s| s as i32).unwrap_or(48);
            log::line(&format!("view mode {} icon size {size}, saved {want}", mode.0));
            if mode != FVM_ICON || size != want {
                let _ = fv.SetViewModeAndIconSize(FVM_ICON, want);
            }
        }
        Ok(Desk { view, browser, hwnd })
    }
}

impl Desk {
    pub fn destroy(self) {
        // SAFETY: tears down the view window this thread created, then breaks the cycle.
        unsafe {
            let _ = self.view.UIActivate(SVUIA_DEACTIVATE);
            let _ = self.view.DestroyViewWindow();
        }
        self.browser.view.borrow_mut().take();
    }
}

/// The desktop's icon list inside Windows' view, as Explorer talks to it. Not documented: the
/// identifier changes with the interface, so a Windows that no longer has it refuses the query.
#[interface("4e91d91e-d2a0-47df-9345-428e9843b1ee")]
unsafe trait IListViewHost: IUnknown {
    unsafe fn set_work_areas_with_dpi(&self, areas: *const WorkAreaWithDpi, count: i32) -> HRESULT;
}

const OID_LIST_CONTROL: GUID = GUID::from_u128(0x5bd7a097_c5df_452c_a259_3f351f4d5e51);

#[repr(C)]
struct WorkAreaWithDpi {
    area: RECT,
    dpi: u32,
    /// MONITORINFO's flags.
    flags: u32,
}

/// Keeps icons inside each monitor's work area (what the taskbar and AppBars leave free). Told each
/// monitor's scale too, the view spaces and draws the icons for it as under Explorer; without it a
/// scaled display gets the grid of a 100 % one and cuts the names.
pub fn apply_work_areas(view: &IShellView, defview: HWND, origin: (i32, i32)) {
    let works = layout::work_areas(
        screen::monitors().into_iter().map(|m| Work { area: m.work, dpi: m.dpi, primary: m.primary }).collect(),
        origin,
    );
    match work_areas_with_dpi(view, &works) {
        Ok(()) => log::line(&format!("work areas {works:?}")),
        Err(e) => {
            log::line(&format!("work areas {works:?}, without their scale: {e}"));
            plain_work_areas(defview, &works);
        }
    }
}

fn work_areas_with_dpi(view: &IShellView, works: &[Work]) -> windows_core::Result<()> {
    let areas: Vec<WorkAreaWithDpi> = works
        .iter()
        .map(|w| WorkAreaWithDpi {
            area: edges(&w.area),
            dpi: w.dpi,
            flags: if w.primary { MONITORINFOF_PRIMARY } else { 0 },
        })
        .collect();
    // SAFETY: the view lives on this thread; it copies the areas during the call.
    unsafe {
        let list: IListViewHost = view.cast::<IObjectProvider>()?.QueryObject(&OID_LIST_CONTROL)?;
        list.set_work_areas_with_dpi(areas.as_ptr(), areas.len() as i32).ok()
    }
}

fn plain_work_areas(defview: HWND, works: &[Work]) {
    let rects: Vec<RECT> = works.iter().map(|w| edges(&w.area)).collect();
    // SAFETY: a window lookup and a list-view message whose buffer outlives the call.
    unsafe {
        let Ok(list) = FindWindowExW(Some(defview), None, w!("SysListView32"), None) else {
            log::line("work areas: no list view");
            return;
        };
        SendMessageW(list, LVM_SETWORKAREAS, Some(WPARAM(rects.len())), Some(LPARAM(rects.as_ptr() as isize)));
    }
}

fn edges(r: &Rect) -> RECT {
    RECT { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }
}
