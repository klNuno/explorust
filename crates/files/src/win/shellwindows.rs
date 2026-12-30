//! Our windows in the shell's window list (`CLSID_ShellWindows`), where apps look for open folder
//! windows: `SHOpenFolderAndSelectItems` (an app's "show in folder"), `Shell.Application.Windows()`
//! scripts, installers that refresh or close Explorer windows. Each window registers with the class
//! Explorer gives its own (`CLASS`) and an object that answers what callers ask of it: the folder it shows
//! (`OnNavigate` with its ID list, `LocationURL` and `LocationName` through `IDispatch`) and its
//! browser (`SID_STopLevelBrowser` gives an `IShellBrowser` whose active view selects items).

use crate::automation::{self, Member};
use crate::listing::{Update, Updates};
use crate::win::shell::Pidl;
use crate::win::{frame, log};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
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
use windows_core::{AgileReference, BSTR, GUID, IUnknownImpl, Interface, PCWSTR, Ref, Result, implement};

/// The type library of `IWebBrowser2` (Microsoft Internet Controls), registered by Windows.
const LIBID_SHDOCVW: GUID = GUID::from_u128(0xEAB2_2AC0_30C1_11CF_A7EB_0000_C05B_AE0B);
const READYSTATE_COMPLETE: i32 = 4;
/// The class Explorer's folder windows register with, despite its name and `SWC_EXPLORER`'s: the
/// only one `SHOpenFolderAndSelectItems` looks for, 20 seconds long when no window has it.
pub const CLASS: ShellWindowTypeConstants = SWC_BROWSER;

thread_local! {
    /// What `announce` opened on this thread, until `register` or the end of the opening.
    static ANNOUNCED: Cell<Option<Listing>> = const { Cell::new(None) };
    static ASKED: RefCell<Vec<(GUID, GUID)>> = const { RefCell::new(Vec::new()) };
}

/// The last connection to the window list, only kept: a server which only lives for us would end
/// with the last window, and start again for the next.
static KEPT: Mutex<Option<AgileReference<IShellWindows>>> = Mutex::new(None);

/// The window list of the session: Explorer's, or shell32's local server without it.
fn connect() -> Option<IShellWindows> {
    // SAFETY: a plain COM activation.
    let list = match unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_LOCAL_SERVER) } {
        Ok(list) => list,
        Err(e) => {
            log::line(&format!("ShellWindows unavailable: {e}"));
            return None;
        }
    };
    match AgileReference::new(&list) {
        // The one before goes after this one came, so that such a server does not end in between.
        Ok(kept) => drop(KEPT.lock().unwrap().replace(kept)),
        Err(e) => log::line(&format!("ShellWindows cannot be kept: {e}")),
    }
    Some(list)
}

pub fn location(p: &Pidl) -> Option<VARIANT> {
    unsafe { InitVariantFromBuffer(p.0.as_ptr() as *const c_void, p.0.len() as u32).ok() }
}

/// One window in the list, from its announcement to its end. The window only leaves in a mailbox
/// what the list must hear: the list answers from another process, which may first have to start,
/// and a window that waits for it opens late. Each window has its own mailbox and its own thread to
/// empty it, because the list calls the window back: one that hangs holds up no other. The list
/// forgets the window when this is dropped.
pub struct Listing(u32);

impl Drop for Listing {
    fn drop(&mut self) {
        self.tell(Update::Revoke);
    }
}

impl Listing {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    /// The window now shows `place`.
    pub fn navigate(&self, place: &Pidl) {
        self.tell(Update::Navigate(on_its_thread(place)));
    }

    pub fn activated(&self, active: bool) {
        self.tell(Update::Activated(active));
    }

    fn tell(&self, update: Update<Place, Window>) {
        let mailbox = {
            let mut listings = held(&LISTINGS);
            match update {
                Update::Revoke => listings.remove(&self.0),
                Update::Announce(_) | Update::Register(_) => Some(Arc::clone(listings.entry(self.0).or_insert_with(follow))),
                Update::Navigate(_) | Update::Activated(_) => listings.get(&self.0).cloned(),
            }
        };
        if let Some(mailbox) = mailbox {
            held(&mailbox.waiting).get_or_insert_default().merge(update);
            mailbox.changed.notify_one();
        }
    }
}

/// Also after a panic elsewhere: a window tells its end while its thread unwinds.
fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A folder this thread is opening, until its window registers or the value is dropped.
pub struct Announced;

impl Drop for Announced {
    fn drop(&mut self) {
        drop(ANNOUNCED.take());
    }
}

/// Tells the list a window for `place` is on its way: another request for it then waits for that
/// window instead of opening its own.
pub fn announce(place: &Pidl) -> Announced {
    let listing = Listing::new();
    listing.tell(Update::Announce(on_its_thread(place)));
    drop(ANNOUNCED.replace(Some(listing)));
    Announced
}

/// Lists `hwnd`, a window of this thread that shows `place`.
pub fn register(hwnd: HWND, place: &Pidl) -> Option<Listing> {
    let listing = ANNOUNCED.take().unwrap_or_else(Listing::new);
    let browser = IDispatch::from(IWebBrowser2::from(Browser { hwnd }));
    match AgileReference::new(&browser) {
        Ok(browser) => {
            listing.tell(Update::Register(Window { hwnd: hwnd.0 as isize, browser, place: on_its_thread(place), asked: Instant::now() }));
            Some(listing)
        }
        Err(e) => {
            log::line(&format!("ShellWindows: window {:#x} cannot be listed: {e}", hwnd.0 as usize));
            None
        }
    }
}

/// A folder and the thread that shows it: the list knows an announced window by its thread.
struct Place {
    thread: u32,
    folder: Pidl,
}

fn on_its_thread(folder: &Pidl) -> Place {
    // SAFETY: a plain query.
    Place { thread: unsafe { GetCurrentThreadId() }, folder: folder.clone() }
}

struct Window {
    hwnd: isize,
    /// The list calls it on the window's own thread.
    browser: AgileReference<IDispatch>,
    place: Place,
    asked: Instant,
}

#[derive(Default)]
struct Mailbox {
    waiting: Mutex<Option<Updates<Place, Window>>>,
    changed: Condvar,
}

/// The windows whose end was not told yet.
static LISTINGS: Mutex<BTreeMap<u32, Arc<Mailbox>>> = Mutex::new(BTreeMap::new());

/// Starts the thread that tells the list about one window, until its end.
fn follow() -> Arc<Mailbox> {
    let mailbox = Arc::<Mailbox>::default();
    let mail = Arc::clone(&mailbox);
    if let Err(error) = std::thread::Builder::new().name("files-shellwindows".into()).spawn(move || deliver(&mail)) {
        log::line(&format!("ShellWindows notifier thread failed: {error}"));
    }
    mailbox
}

/// Puts the threads that have no COM apartment of their own in a shared one, for good: the
/// connection to the list belongs to all of them.
fn share_com() {
    static SHARED: OnceLock<()> = OnceLock::new();
    SHARED.get_or_init(|| {
        // SAFETY: no pointer; the count stays up for the life of the process.
        if let Err(error) = unsafe { CoIncrementMTAUsage() } {
            log::line(&format!("ShellWindows notifier COM init failed: {error}"));
        }
    });
}

fn deliver(mailbox: &Mailbox) {
    share_com();
    let mut told = Told::default();
    loop {
        let updates = {
            let mut waiting = held(&mailbox.waiting);
            loop {
                match waiting.take() {
                    Some(updates) => break updates,
                    None => waiting = mailbox.changed.wait(waiting).unwrap_or_else(PoisonError::into_inner),
                }
            }
        };
        let over = updates.revoke;
        told.hear(updates);
        if over {
            return;
        }
    }
}

/// What the list knows about a window. The cookies only mean something to the list that gave them:
/// when its server is gone (Explorer closed), the window goes to the next one.
#[derive(Default)]
struct Told {
    list: Option<IShellWindows>,
    pending: Option<i32>,
    listed: Option<i32>,
    window: Option<Window>,
}

impl Told {
    fn hear(&mut self, updates: Updates<Place, Window>) {
        if let Some(place) = updates.announce {
            self.list = connect();
            self.pending = self.announce(&place);
        }
        if let Some(window) = updates.register {
            self.window = Some(window);
            self.register();
        }
        if let Some(place) = updates.navigate {
            self.navigate(place);
        }
        if let (Some(list), Some(cookie), Some(on)) = (&self.list, self.listed, updates.activated) {
            // SAFETY: a call to the list.
            let _ = unsafe { list.OnActivated(cookie, VARIANT_BOOL::from(on)) };
        }
        if updates.revoke && let Some(list) = &self.list {
            for cookie in [self.pending.take(), self.listed.take()].into_iter().flatten() {
                // SAFETY: a call to the list.
                let _ = unsafe { list.Revoke(cookie) };
                log::line(&format!("ShellWindows: cookie {cookie} revoked"));
            }
        }
    }

    fn announce(&self, place: &Place) -> Option<i32> {
        let location = location(&place.folder)?;
        // SAFETY: a call to the list.
        unsafe { self.list.as_ref()?.RegisterPending(place.thread as i32, &location, &VARIANT::default(), CLASS).ok() }
    }

    /// Puts the window in the list, or in the next one when the server of this one is gone.
    fn register(&mut self) {
        let Err(first) = self.try_register() else { return };
        self.list = connect();
        self.pending = None;
        if self.list.is_some() && let Err(e) = self.try_register() {
            log::line(&format!("ShellWindows Register failed: {e} (first {first})"));
        }
    }

    fn try_register(&mut self) -> Result<()> {
        let (Some(list), Some(window)) = (&self.list, &self.window) else { return Err(CO_E_OBJNOTCONNECTED.into()) };
        // A window nobody announced is announced now: the list matches the two.
        let pending = self.pending.take().or_else(|| self.announce(&window.place));
        // SAFETY: calls to the list; the browser is a proxy to the window's own thread.
        unsafe {
            let listed = window.browser.resolve().and_then(|browser| list.Register(&browser, window.hwnd as i32, CLASS));
            if let Some(pending) = pending.filter(|pending| listed.as_ref().ok() != Some(pending)) {
                let _ = list.Revoke(pending);
            }
            let cookie = listed?;
            if let Some(location) = location(&window.place.folder) {
                let _ = list.OnNavigate(cookie, &location);
            }
            let _ = list.OnActivated(cookie, VARIANT_TRUE);
            log::line(&format!(
                "ShellWindows: window {:#x} registered, cookie {cookie} (pending {pending:?}), {:.1} ms after it was asked",
                window.hwnd, window.asked.elapsed().as_secs_f64() * 1000.0
            ));
            self.listed = Some(cookie);
        }
        Ok(())
    }

    fn navigate(&mut self, place: Place) {
        let Some(window) = &mut self.window else { return };
        window.place = place;
        let (Some(list), Some(cookie)) = (&self.list, self.listed) else { return self.register() };
        let Some(location) = location(&window.place.folder) else { return };
        // SAFETY: a call to the list.
        if let Err(e) = unsafe { list.OnNavigate(cookie, &location) } {
            log::line(&format!("ShellWindows OnNavigate failed: {e}"));
            if gone(&e) {
                self.listed = None;
                self.register();
            }
        }
    }
}

/// Whether the server of the list ended.
fn gone(error: &windows_core::Error) -> bool {
    // RPC_S_SERVER_UNAVAILABLE
    let unavailable = WIN32_ERROR(1722).to_hresult();
    [CO_E_OBJNOTCONNECTED, RPC_E_DISCONNECTED, RPC_E_SERVER_DIED, RPC_E_SERVER_DIED_DNE, unavailable].contains(&error.code())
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
