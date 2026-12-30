//! Our windows in the shell's window list (`CLSID_ShellWindows`), where apps look for open folder
//! windows: `SHOpenFolderAndSelectItems` (an app's "show in folder"), `Shell.Application.Windows()`
//! scripts, installers that refresh or close Explorer windows. Each window registers with the class
//! Explorer gives its own (`CLASS`) and an object that answers what callers ask of it: the folder it shows
//! (`OnNavigate` with its ID list, `LocationURL` and `LocationName` through `IDispatch`) and its
//! browser (`SID_STopLevelBrowser` gives an `IShellBrowser` whose active view selects items).

use crate::automation::{self, Member};
use crate::win::shell::Pidl;
use crate::win::{frame, log};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::{IOleWindow_Impl, LoadRegTypeLib, OLEMENUGROUPWIDTHS};
use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::Variant::{InitVariantFromBuffer, VARIANT};
use windows::Win32::UI::Controls::TBBUTTON;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, HMENU, IsWindowVisible, MSG, PostMessageW, WM_APPCOMMAND, WM_CLOSE};
use windows_core::{BSTR, GUID, IUnknownImpl, Interface, PCWSTR, Ref, Result, implement};

/// The type library of `IWebBrowser2` (Microsoft Internet Controls), registered by Windows.
const LIBID_SHDOCVW: GUID = GUID::from_u128(0xEAB2_2AC0_30C1_11CF_A7EB_0000_C05B_AE0B);
const READYSTATE_COMPLETE: i32 = 4;
/// The class Explorer's folder windows register with, despite its name and `SWC_EXPLORER`'s: the
/// only one `SHOpenFolderAndSelectItems` looks for, 20 seconds long when no window has it.
pub const CLASS: ShellWindowTypeConstants = SWC_BROWSER;

thread_local! {
    static LIST: RefCell<Option<IShellWindows>> = const { RefCell::new(None) };
    /// The cookie of `announce`, until `register` or the end of the opening.
    static ANNOUNCED: Cell<Option<i32>> = const { Cell::new(None) };
    static ASKED: RefCell<Vec<(GUID, GUID)>> = const { RefCell::new(Vec::new()) };
}

pub fn clear_thread() {
    LIST.with(|list| list.borrow_mut().take());
}

/// The window list of the session (Explorer's, or shell32's local server without it).
fn list() -> Option<IShellWindows> {
    LIST.with(|l| {
        let mut l = l.borrow_mut();
        if l.is_none() {
            match unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_LOCAL_SERVER) } {
                Ok(sw) => *l = Some(sw),
                Err(e) => log::line(&format!("ShellWindows unavailable: {e}")),
            }
        }
        l.clone()
    })
}

pub fn location(p: &Pidl) -> Option<VARIANT> {
    unsafe { InitVariantFromBuffer(p.0.as_ptr() as *const c_void, p.0.len() as u32).ok() }
}

/// A folder this thread is opening, until its window registers or the value is dropped.
pub struct Announced;

impl Drop for Announced {
    fn drop(&mut self) {
        if let Some(cookie) = ANNOUNCED.take() {
            revoke(cookie);
        }
    }
}

/// Tells the list a window for `place` is on its way: another request for it then waits for that
/// window instead of opening its own.
pub fn announce(place: &Pidl) -> Announced {
    ANNOUNCED.set(pending(place));
    Announced
}

fn pending(place: &Pidl) -> Option<i32> {
    let (sw, loc) = (list()?, location(place)?);
    unsafe { sw.RegisterPending(GetCurrentThreadId() as i32, &loc, &VARIANT::default(), CLASS).ok() }
}

/// Registers `hwnd` showing `place`; returns its cookie.
pub fn register(hwnd: HWND, place: &Pidl) -> Option<i32> {
    let t = Instant::now();
    let sw = list()?;
    let loc = location(place)?;
    let pending = ANNOUNCED.take().or_else(|| pending(place));
    unsafe {
        let disp: IWebBrowser2 = Browser { hwnd }.into();
        let cookie = match sw.Register(&disp, hwnd.0 as isize as i32, CLASS) {
            Ok(c) => c,
            Err(e) => {
                log::line(&format!("ShellWindows Register failed: {e}"));
                if let Some(p) = pending {
                    let _ = sw.Revoke(p);
                }
                return None;
            }
        };
        if let Some(p) = pending.filter(|p| *p != cookie) {
            let _ = sw.Revoke(p);
        }
        let _ = sw.OnNavigate(cookie, &loc);
        let _ = sw.OnActivated(cookie, VARIANT_TRUE);
        log::line(&format!(
            "ShellWindows: window {:#x} registered, cookie {cookie} (pending {pending:?}), {:.1} ms",
            hwnd.0 as usize,
            t.elapsed().as_secs_f64() * 1000.0
        ));
        Some(cookie)
    }
}

/// The window of `cookie` now shows `place`.
pub fn navigate(cookie: i32, place: &Pidl) {
    enqueue(Update::Navigate(cookie, place.clone()));
}

pub fn activated(cookie: i32, on: bool) {
    enqueue(Update::Activated(cookie, on));
}

pub fn revoke(cookie: i32) {
    enqueue(Update::Revoke(cookie));
}

enum Update {
    Navigate(i32, Pidl),
    Activated(i32, bool),
    Revoke(i32),
}

struct Pending {
    order: std::collections::VecDeque<i32>,
    entries: std::collections::HashMap<i32, CookieUpdates>,
}

#[derive(Default)]
struct CookieUpdates {
    navigate: Option<Pidl>,
    activated: Option<bool>,
    revoke: bool,
}

static NOTIFIER: std::sync::OnceLock<std::sync::Arc<(std::sync::Mutex<Pending>, std::sync::Condvar)>> = std::sync::OnceLock::new();

fn enqueue(update: Update) {
    let queue = NOTIFIER.get_or_init(|| {
        let state = std::sync::Arc::new((
            std::sync::Mutex::new(Pending {
                order: std::collections::VecDeque::new(),
                entries: std::collections::HashMap::new(),
            }),
            std::sync::Condvar::new(),
        ));
        let worker = std::sync::Arc::clone(&state);
        if let Err(error) = std::thread::Builder::new().name("files-shellwindows".into()).spawn(move || {
            run_notifier(&worker);
        }) {
            log::line(&format!("ShellWindows notifier thread failed: {error}"));
        }
        state
    });
    let (lock, changed) = &**queue;
    let mut pending = lock.lock().unwrap();
    let cookie = match &update {
        Update::Navigate(c, _) | Update::Activated(c, _) | Update::Revoke(c) => *c,
    };
    let queued = pending.entries.contains_key(&cookie);
    let entry = pending.entries.entry(cookie).or_default();
    match update {
        Update::Navigate(_, place) => entry.navigate = Some(place),
        Update::Activated(_, on) => entry.activated = Some(on),
        Update::Revoke(_) => {
            entry.navigate = None;
            entry.activated = None;
            entry.revoke = true;
        }
    }
    if !queued {
        pending.order.push_back(cookie);
    }
    changed.notify_one();
}

fn run_notifier(queue: &(std::sync::Mutex<Pending>, std::sync::Condvar)) {
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok();
    if let Err(error) = &com {
        log::line(&format!("ShellWindows notifier COM init failed: {error}"));
        return;
    }
    let (lock, changed) = queue;
    loop {
        let (cookie, updates) = {
            let mut pending = lock.lock().unwrap();
            loop {
                if let Some(cookie) = pending.order.pop_front()
                    && let Some(updates) = pending.entries.remove(&cookie)
                {
                    break (cookie, updates);
                }
                pending = changed.wait(pending).unwrap();
            }
        };
        let Some(sw) = list() else { continue };
        if updates.revoke {
            let _ = unsafe { sw.Revoke(cookie) };
            log::line(&format!("ShellWindows: cookie {cookie} revoked"));
            continue;
        }
        if let Some(place) = updates.navigate
            && let Some(loc) = location(&place)
            && let Err(e) = unsafe { sw.OnNavigate(cookie, &loc) }
        {
            log::line(&format!("ShellWindows OnNavigate failed: {e}"));
        }
        if let Some(on) = updates.activated {
            let _ = unsafe { sw.OnActivated(cookie, if on { VARIANT_TRUE } else { VARIANT_FALSE }) };
        }
    }
}

/// Logs a service a caller asked for, once.
fn note(what: &str, service: GUID, riid: GUID) {
    let new = ASKED.with(|a| {
        let mut a = a.borrow_mut();
        let fresh = !a.contains(&(service, riid));
        if fresh {
            a.push((service, riid));
        }
        fresh
    });
    if new {
        log::line(&format!("ShellWindows caller asks {what} {service:?} for {riid:?}"));
    }
}

/// What a registered window gives callers. Not agile: COM brings calls to the UI thread, where
/// the frames live.
#[implement(IWebBrowser2, IServiceProvider, IShellBrowser, Agile = false)]
pub(super) struct Browser {
    hwnd: HWND,
}

impl IDispatch_Impl for Browser_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(1)
    }

    /// Windows' own description of the window object: PowerShell lists and calls the members it
    /// finds there, and sees an empty object without it.
    fn GetTypeInfo(&self, index: u32, lcid: u32) -> Result<ITypeInfo> {
        if index != 0 {
            return Err(DISP_E_BADINDEX.into());
        }
        unsafe { LoadRegTypeLib(&LIBID_SHDOCVW, 1, 1, lcid)?.GetTypeInfoOfGuid(&IWebBrowser2::IID) }
    }

    fn GetIDsOfNames(&self, _: *const GUID, names: *const PCWSTR, count: u32, _: u32, ids: *mut i32) -> Result<()> {
        if names.is_null() || ids.is_null() || count == 0 {
            return Err(E_INVALIDARG.into());
        }
        let name = unsafe { (*names).to_string().unwrap_or_default() };
        // The first name is the member, the others its arguments, known by position only.
        unsafe { std::slice::from_raw_parts_mut(ids, count as usize).fill(-1) };
        let Some(id) = automation::dispid(&name) else {
            log::line(&format!("ShellWindows caller asks for the name {name:?}"));
            return Err(DISP_E_UNKNOWNNAME.into());
        };
        unsafe { *ids = id };
        if count == 1 { Ok(()) } else { Err(DISP_E_UNKNOWNNAME.into()) }
    }

    fn Invoke(
        &self,
        id: i32,
        _: *const GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        params: *const DISPPARAMS,
        result: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> Result<()> {
        let Some(member) = automation::member(id) else {
            log::line(&format!("ShellWindows caller invokes dispid {id}"));
            return Err(DISP_E_MEMBERNOTFOUND.into());
        };
        let v = self.answer(member, params)?;
        if !result.is_null() {
            unsafe { result.write(v) };
        }
        Ok(())
    }
}

impl Browser_Impl {
    pub(super) fn answer(&self, member: Member, params: *const DISPPARAMS) -> Result<VARIANT> {
        let place = || frame::location(self.hwnd).ok_or(windows_core::Error::from(E_FAIL));
        let rect = || {
            let mut r = RECT::default();
            unsafe { GetWindowRect(self.hwnd, &mut r) }.map(|()| r)
        };
        // `APPCOMMAND_BROWSER_*` in the high word of WM_APPCOMMAND's lParam.
        let app_command = |command: isize| unsafe {
            PostMessageW(Some(self.hwnd), WM_APPCOMMAND, WPARAM(self.hwnd.0 as usize), LPARAM(command << 16))
        }.map(|()| VARIANT::default());
        Ok(match member {
            Member::Name => BSTR::from(place()?.1).into(),
            // Scripts keep the folder windows by this path: Explorer's, not ours.
            Member::FullName => BSTR::from(format!("{}explorer.exe", windows_folder())).into(),
            Member::Path => BSTR::from(windows_folder()).into(),
            Member::LocationName => BSTR::from(place()?.1).into(),
            Member::LocationUrl => BSTR::from(place()?.0.map(|p| crate::uri::file_url(&p)).unwrap_or_default()).into(),
            Member::Hwnd => VARIANT::from(self.hwnd.0 as isize as i32),
            Member::Document => {
                let view = frame::active_view(self.hwnd).ok_or(windows_core::Error::from(E_FAIL))?;
                unsafe { view.GetItemObject::<IDispatch>(SVGIO_BACKGROUND)? }.into()
            }
            Member::Myself => IDispatch::from(self.to_interface::<IWebBrowser2>()).into(),
            Member::Visible => VARIANT::from(unsafe { IsWindowVisible(self.hwnd) }.as_bool()),
            Member::Busy => VARIANT::from(false),
            Member::ReadyState => VARIANT::from(READYSTATE_COMPLETE),
            Member::Left => VARIANT::from(rect()?.left),
            Member::Top => VARIANT::from(rect()?.top),
            Member::Width => rect().map(|r| VARIANT::from(r.right - r.left))?,
            Member::Height => rect().map(|r| VARIANT::from(r.bottom - r.top))?,
            Member::GoBack => app_command(1)?,
            Member::GoForward => app_command(2)?,
            Member::Refresh => {
                let view = frame::active_view(self.hwnd).ok_or(windows_core::Error::from(E_FAIL))?;
                unsafe { view.Refresh()? };
                VARIANT::default()
            }
            Member::Quit => unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.map(|()| VARIANT::default())?,
            Member::Navigate => {
                frame::browse_later(self.hwnd, target(params).ok_or(windows_core::Error::from(E_INVALIDARG))?);
                VARIANT::default()
            }
        })
    }
}

/// Where Explorer's executable is, with its final backslash.
fn windows_folder() -> String {
    let mut buf = [0u16; 260];
    let n = unsafe { GetWindowsDirectoryW(Some(&mut buf)) } as usize;
    format!("{}\\", String::from_utf16_lossy(&buf[..n]))
}

/// The folder `Navigate` is given: its first argument, which comes last.
fn target(params: *const DISPPARAMS) -> Option<Pidl> {
    let params = unsafe { params.as_ref()? };
    if params.cArgs == 0 || params.rgvarg.is_null() {
        return None;
    }
    let first = unsafe { &*params.rgvarg.add(params.cArgs as usize - 1) };
    let text = BSTR::try_from(first).ok()?.to_string();
    Pidl::parse(&text)
}

impl IServiceProvider_Impl for Browser_Impl {
    fn QueryService(&self, service: *const GUID, riid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        if out.is_null() || service.is_null() || riid.is_null() {
            return Err(E_INVALIDARG.into());
        }
        unsafe {
            *out = std::ptr::null_mut();
            let (s, r) = (*service, *riid);
            note("service", s, r);
            if s == SID_STopLevelBrowser || s == SID_SInPlaceBrowser || s == IShellBrowser::IID {
                return self.QueryInterface(riid, out).ok();
            }
            // Anything else is the active tab's browser's to answer.
            if let Some(sp) = frame::browser_services(self.hwnd) {
                return (Interface::vtable(&sp).QueryService)(Interface::as_raw(&sp), service, riid, out).ok();
            }
        }
        Err(E_NOINTERFACE.into())
    }
}

impl IOleWindow_Impl for Browser_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        Ok(self.hwnd)
    }

    fn ContextSensitiveHelp(&self, _: windows_core::BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

impl IShellBrowser_Impl for Browser_Impl {
    fn InsertMenusSB(&self, _: HMENU, _: *mut OLEMENUGROUPWIDTHS) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetMenuSB(&self, _: HMENU, _: isize, _: HWND) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn RemoveMenusSB(&self, _: HMENU) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetStatusTextSB(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn EnableModelessSB(&self, _: windows_core::BOOL) -> Result<()> {
        Ok(())
    }
    fn TranslateAcceleratorSB(&self, _: *const MSG, _: u16) -> Result<()> {
        Err(S_FALSE.into())
    }

    fn BrowseObject(&self, pidl: *const ITEMIDLIST, flags: u32) -> Result<()> {
        log::line(&format!("ShellWindows caller browses (flags {flags:#x})"));
        let p = Pidl::copy(pidl).ok_or(windows_core::Error::from(E_INVALIDARG))?;
        frame::browse_later(self.hwnd, p);
        Ok(())
    }

    fn GetViewStateStream(&self, _: u32) -> Result<IStream> {
        Err(E_NOTIMPL.into())
    }
    fn GetControlWindow(&self, _: u32) -> Result<HWND> {
        Err(E_NOTIMPL.into())
    }
    fn SendControlMsg(&self, _: u32, _: u32, _: WPARAM, _: LPARAM, _: *mut LRESULT) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn QueryActiveShellView(&self) -> Result<IShellView> {
        note("the active view", GUID::zeroed(), IShellView::IID);
        frame::active_view(self.hwnd).ok_or_else(|| E_FAIL.into())
    }

    fn OnViewWindowActive(&self, _: Ref<IShellView>) -> Result<()> {
        Ok(())
    }
    fn SetToolbarItems(&self, _: *const TBBUTTON, _: u32, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
