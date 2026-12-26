//! explorust: the frames of Windows' modal app dialogs come from ApplicationFrameHost.exe.
//!
//! SmartScreen's "Windows protected your PC" is an app (`Microsoft.Windows.Apprep.ChxApp`) that
//! twinui shows through `ModalWindowExperienceManager`. Its frame comes from twinui's
//! `FrameFactory`, which creates ApplicationFrame.dll's manager in this process. user32 links an
//! app's CoreWindow to a frame (`SetModernAppWindow`) only when the frame's process is an
//! immersive broker: an `.imrsiv` image at the Windows signing level, as explorer.exe is and no
//! third-party shell can be. The dialog then never showed, and the file never opened.
//!
//! ApplicationFrameHost.exe is such a broker and serves the same manager interface: twinui's
//! `CApplicationFrameService` uses it for every ordinary app. This guard redirects twinui's
//! `CoCreateInstance` import: only the request for the in-process manager gets another answer, an
//! object that passes each call to ApplicationFrameHost's manager. It connects on first use, and
//! again when that process died.
//!
//! twinui's `WindowSizeConverter` creates the in-process manager too, only to measure frames that
//! host nothing, and says so with `EnableLayoutFrames`. That manager stays in this process: the
//! hosted one is shared, and the call would strip every app's frame of its composition (no splash
//! screen, no app identity, and a modal dialog that closes as it opens).
//!
//! That manager tells its listeners about a frame one by one, until one answers with a success.
//! `CApplicationFrameService` listens too, and answers so for every frame, its own or not: twinui's
//! listeners would never learn that a dialog draws its own title bar, and the dialog would sit
//! under an empty one. In explorer.exe the two never share a manager. Here a `Relay` listens before
//! that service and speaks only for the frames made through this module.

#![allow(non_snake_case)] // The interface keeps Windows' method names.

use std::{
    ffi::c_void,
    path::PathBuf,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use libloading::Library;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CLSCTX_NO_CODE_DOWNLOAD, CoCreateInstance,
};
use windows_core::{AgileReference, GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, implement, interface};

const MODULE: &str = "twinui.pcshell.dll";
const IAT: &str = "__imp_CoCreateInstance";
/// ApplicationFrame.dll's manager, created in the calling process.
const IN_PROCESS_MANAGER: GUID = GUID::from_u128(0xddc05a5a_351a_4e06_8eaf_54ec1bc2dcea);
/// The same manager, served by ApplicationFrameHost.exe.
const HOSTED_MANAGER: GUID = GUID::from_u128(0xb9b05098_3e30_483f_87f7_027ca78da287);

const E_POINTER: HRESULT = HRESULT(0x8000_4003_u32 as i32);
const E_UNEXPECTED: HRESULT = HRESULT(0x8000_ffff_u32 as i32);
const S_OK: HRESULT = HRESULT(0);
/// `ERROR_NOT_FOUND`: what a listener answers for a frame it does not know.
const NOT_FOUND: HRESULT = HRESULT(0x8007_0490_u32 as i32);

/// ApplicationFrame.dll's `CApplicationFrameManager` methods, in vtable order.
#[interface("a914f499-4633-4b26-a93e-707eb5bdc0b6")]
unsafe trait IApplicationFrameManager: IUnknown {
    fn CreateFrame(&self, frame: *mut *mut c_void) -> HRESULT;
    fn CreateFrameWithOptions(&self, options: i32, frame: *mut *mut c_void) -> HRESULT;
    fn DestroyFrame(&self, frame: *mut c_void) -> HRESULT;
    fn GetFrameArray(&self, frames: *mut *mut c_void) -> HRESULT;
    fn RegisterForFrameEvents(&self, handler: *mut c_void, cookie: *mut u32) -> HRESULT;
    fn UnregisterForFrameEvents(&self, cookie: u32) -> HRESULT;
    fn EnableLayoutFrames(&self) -> HRESULT;
}

/// What the manager tells about its frames, in vtable order.
#[interface("ea5d0de4-770d-4da0-a9f8-d7f9a140ff79")]
unsafe trait IApplicationFrameEventHandler: IUnknown {
    fn OnPositionChanged(&self, frame: *mut c_void) -> HRESULT;
    fn OnCommand(&self, frame: *mut c_void, command: *const GUID, argument: u32) -> HRESULT;
    fn OnChromeOffsetsChanged(&self, frame: *mut c_void) -> HRESULT;
}

/// The window of an `IApplicationFrame`, by its first method (`GetFrameWindow`).
///
/// # Safety
/// `frame` is null or a live `IApplicationFrame`.
unsafe fn frame_window(frame: *mut c_void) -> Option<usize> {
    type GetFrameWindow = unsafe extern "system" fn(*mut c_void, *mut HWND) -> HRESULT;
    if frame.is_null() {
        return None;
    }
    let mut hwnd = HWND::default();
    // SAFETY: the caller's object; the method writes one handle.
    let result = unsafe {
        let method = (*frame.cast::<*const usize>()).add(3).read();
        std::mem::transmute::<usize, GetFrameWindow>(method)(frame, &mut hwnd)
    };
    (result.is_ok() && !hwnd.is_invalid()).then_some(hwnd.0 as usize)
}

/// The process behind the manager is gone: a new one answers the next connection.
fn server_gone(result: HRESULT) -> bool {
    matches!(
        result.0 as u32,
        0x8001_0007 // RPC_E_SERVER_DIED
            | 0x8001_0012 // RPC_E_SERVER_DIED_DNE
            | 0x8001_0108 // RPC_E_DISCONNECTED
            | 0x8004_01fd // CO_E_OBJNOTCONNECTED
            | 0x8007_06ba // RPC_S_SERVER_UNAVAILABLE
            | 0x8007_06be // RPC_S_CALL_FAILED
            | 0x8007_06bf // RPC_S_CALL_FAILED_DNE
    )
}

type Listener = AgileReference<IApplicationFrameEventHandler>;

#[derive(Default)]
struct FramesState {
    listeners: Vec<(u32, Listener)>,
    last_cookie: u32,
    /// Windows of the frames made through `HostedFrames`.
    windows: Vec<usize>,
    /// The manager the relay listens to.
    watched: Option<AgileReference<IApplicationFrameManager>>,
}

/// The frames twinui's factory asked for, and who follows them.
#[derive(Default)]
struct Frames {
    // Never held across a COM call: a call to another process can bring one back on this thread.
    state: Mutex<FramesState>,
}

static FRAMES: LazyLock<Arc<Frames>> = LazyLock::new(Arc::default);

impl Frames {
    fn state(&self) -> std::sync::MutexGuard<'_, FramesState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Makes the relay listen to this manager, unless it already does.
    fn watch(self: &Arc<Self>, manager: &IApplicationFrameManager) {
        let watched = self.state().watched.clone();
        if let Some(watched) = watched.and_then(|watched| watched.resolve().ok()) {
            // No listener has this cookie: the answer only tells whether the process is still there.
            // SAFETY: a plain value on a live interface.
            if !server_gone(unsafe { watched.UnregisterForFrameEvents(u32::MAX) }) {
                return;
            }
        }
        let relay: IApplicationFrameEventHandler = Relay(self.clone()).into();
        let mut cookie = 0;
        // SAFETY: the relay is alive for the call, the cookie is writable.
        let result = unsafe { manager.RegisterForFrameEvents(relay.as_raw(), &mut cookie) };
        hlog!("phase=frame-factory-host relay={result:?}");
        if result.is_ok() {
            self.state().watched = AgileReference::new(manager).ok();
        }
    }

    fn add(&self, window: usize) {
        use windows::Win32::UI::WindowsAndMessaging::IsWindow;
        let mut state = self.state();
        // SAFETY: Windows checks the handles.
        state.windows.retain(|known| {
            *known != window && unsafe { IsWindow(Some(HWND(*known as *mut c_void))) }.as_bool()
        });
        state.windows.push(window);
    }

    /// # Safety
    /// `frame` is null or a live `IApplicationFrame`.
    unsafe fn owns(&self, frame: *mut c_void) -> bool {
        if self.state().windows.is_empty() {
            return false;
        }
        // SAFETY: the caller's.
        unsafe { frame_window(frame) }.is_some_and(|window| self.state().windows.contains(&window))
    }

    /// Passes an event on as the manager does: until a listener answers with a success.
    ///
    /// # Safety
    /// `frame` is null or a live `IApplicationFrame`.
    unsafe fn tell(&self, frame: *mut c_void, event: impl Fn(&IApplicationFrameEventHandler) -> HRESULT) -> HRESULT {
        // SAFETY: the caller's.
        if !unsafe { self.owns(frame) } {
            return NOT_FOUND;
        }
        let listeners: Vec<_> = self.state().listeners.iter().map(|(_, listener)| listener.clone()).collect();
        let mut result = NOT_FOUND;
        for listener in listeners {
            result = listener.resolve().map_or_else(|error| error.code(), |listener| event(&listener));
            if result.is_ok() {
                break;
            }
        }
        result
    }
}

/// The one listener of the hosted manager for the frames of `HostedFrames`.
#[implement(IApplicationFrameEventHandler)]
struct Relay(Arc<Frames>);

impl IApplicationFrameEventHandler_Impl for Relay_Impl {
    unsafe fn OnPositionChanged(&self, frame: *mut c_void) -> HRESULT {
        // SAFETY: the manager's frame, alive for the call; so below.
        unsafe { self.0.tell(frame, |listener| listener.OnPositionChanged(frame)) }
    }

    unsafe fn OnCommand(&self, frame: *mut c_void, command: *const GUID, argument: u32) -> HRESULT {
        // SAFETY: as above, the id goes through unchanged.
        unsafe { self.0.tell(frame, |listener| listener.OnCommand(frame, command, argument)) }
    }

    unsafe fn OnChromeOffsetsChanged(&self, frame: *mut c_void) -> HRESULT {
        // SAFETY: as above.
        unsafe { self.0.tell(frame, |listener| listener.OnChromeOffsetsChanged(frame)) }
    }
}

type Connect = fn() -> windows_core::Result<IApplicationFrameManager>;

fn hosted_manager() -> windows_core::Result<IApplicationFrameManager> {
    // SAFETY: the class and interface are the pair CApplicationFrameService asks for.
    unsafe { CoCreateInstance(&HOSTED_MANAGER, None, CLSCTX_LOCAL_SERVER | CLSCTX_NO_CODE_DOWNLOAD) }
}

fn in_process_manager() -> windows_core::Result<IApplicationFrameManager> {
    // SAFETY: the pair twinui asks for. This module's import is not the redirected one.
    unsafe { CoCreateInstance(&IN_PROCESS_MANAGER, None, CLSCTX_INPROC_SERVER) }
}

/// Stands for the in-process manager in twinui's FrameFactory and WindowSizeConverter.
#[implement(IApplicationFrameManager)]
struct HostedFrames {
    connect: Connect,
    /// The manager that only measures.
    measuring: Connect,
    frames: Arc<Frames>,
    // Never held across a COM call, as `Frames`' state.
    manager: Mutex<Option<AgileReference<IApplicationFrameManager>>>,
}

impl HostedFrames {
    fn new(connect: Connect, measuring: Connect, frames: Arc<Frames>) -> Self {
        Self { connect, measuring, frames, manager: Mutex::default() }
    }

    fn known(&self) -> std::sync::MutexGuard<'_, Option<AgileReference<IApplicationFrameManager>>> {
        self.manager.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn manager(&self) -> windows_core::Result<IApplicationFrameManager> {
        let known = self.known().clone();
        if let Some(known) = known {
            return known.resolve();
        }
        let manager = (self.connect)().inspect_err(|error| hlog!("phase=frame-factory-host connect error={error}"))?;
        *self.known() = Some(AgileReference::new(&manager)?);
        hlog!("phase=frame-factory-host result=connected");
        self.frames.watch(&manager);
        Ok(manager)
    }

    /// Notes the frame a call has just made.
    ///
    /// # Safety
    /// `frame` holds a live `IApplicationFrame` when `result` is a success.
    unsafe fn made(&self, result: HRESULT, frame: *mut *mut c_void) -> HRESULT {
        // SAFETY: the caller's.
        if result.is_ok() && !frame.is_null()
            && let Some(window) = unsafe { frame_window(*frame) }
        {
            self.frames.add(window);
        }
        result
    }

    /// Runs a call on the hosted manager, once more on a new one when its process is gone.
    fn call(&self, name: &str, call: impl Fn(&IApplicationFrameManager) -> HRESULT) -> HRESULT {
        let attempt = || self.manager().map_or_else(|error| error.code(), |manager| call(&manager));
        let mut result = attempt();
        if server_gone(result) {
            hlog!("phase=frame-factory-host call={name} result={result:?}, connecting again");
            *self.known() = None;
            result = attempt();
        }
        hlog!("phase=frame-factory-host call={name} result={result:?}");
        result
    }
}

impl IApplicationFrameManager_Impl for HostedFrames_Impl {
    unsafe fn CreateFrame(&self, frame: *mut *mut c_void) -> HRESULT {
        // SAFETY: the caller's output pointer goes through unchanged.
        unsafe { self.made(self.call("CreateFrame", |manager| manager.CreateFrame(frame)), frame) }
    }

    unsafe fn CreateFrameWithOptions(&self, options: i32, frame: *mut *mut c_void) -> HRESULT {
        // SAFETY: as above.
        unsafe {
            let result = self.call("CreateFrameWithOptions", |manager| manager.CreateFrameWithOptions(options, frame));
            self.made(result, frame)
        }
    }

    unsafe fn DestroyFrame(&self, frame: *mut c_void) -> HRESULT {
        // SAFETY: the caller owns the frame for the call.
        let window = unsafe { frame_window(frame) };
        // SAFETY: as above.
        let result = self.call("DestroyFrame", |manager| unsafe { manager.DestroyFrame(frame) });
        if result.is_ok() {
            self.frames.state().windows.retain(|known| Some(*known) != window);
        }
        result
    }

    unsafe fn GetFrameArray(&self, frames: *mut *mut c_void) -> HRESULT {
        // SAFETY: the caller's output pointer goes through unchanged.
        self.call("GetFrameArray", |manager| unsafe { manager.GetFrameArray(frames) })
    }

    unsafe fn RegisterForFrameEvents(&self, handler: *mut c_void, cookie: *mut u32) -> HRESULT {
        // SAFETY: a COM pointer of this type, borrowed for the call.
        let Some(handler) = (unsafe { IApplicationFrameEventHandler::from_raw_borrowed(&handler) }) else {
            return E_POINTER;
        };
        if cookie.is_null() {
            return E_POINTER;
        }
        let handler = match AgileReference::new(handler) {
            Ok(handler) => handler,
            Err(error) => return error.code(),
        };
        // The relay has to be there by the time a frame is made.
        if let Err(error) = self.manager() {
            return error.code();
        }
        let mut state = self.frames.state();
        state.last_cookie += 1;
        let own = state.last_cookie;
        state.listeners.push((own, handler));
        hlog!("phase=frame-factory-host listener={own}");
        // SAFETY: checked above.
        unsafe { cookie.write(own) };
        S_OK
    }

    unsafe fn UnregisterForFrameEvents(&self, cookie: u32) -> HRESULT {
        let listener = {
            let mut state = self.frames.state();
            state.listeners.iter().position(|(own, _)| *own == cookie).map(|at| state.listeners.remove(at))
        };
        if listener.is_some() { S_OK } else { E_POINTER }
    }

    unsafe fn EnableLayoutFrames(&self) -> HRESULT {
        if self.known().is_some() {
            // It serves frames already: the hosted manager must not change for every app.
            hlog!("phase=frame-factory-host layout-frames refused");
            return E_UNEXPECTED;
        }
        let measuring = (self.measuring)().and_then(|manager| {
            // SAFETY: a call without arguments on a live interface.
            unsafe { manager.EnableLayoutFrames() }.ok()?;
            AgileReference::new(&manager)
        });
        match measuring {
            Ok(manager) => {
                hlog!("phase=frame-factory-host layout-frames=in-process");
                *self.known() = Some(manager);
                S_OK
            }
            Err(error) => {
                hlog!("phase=frame-factory-host layout-frames error={error}");
                error.code()
            }
        }
    }
}

type CoCreateInstanceFn =
    unsafe extern "system" fn(*const GUID, *mut c_void, u32, *const GUID, *mut *mut c_void) -> HRESULT;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn co_create_instance(
    class: *const GUID,
    outer: *mut c_void,
    context: u32,
    iid: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: CoCreateInstance's callers pass valid class and interface ids, or null.
    let class_id = unsafe { class.as_ref() };
    // SAFETY: as above.
    let manager_wanted = outer.is_null() && !object.is_null() && unsafe { iid.as_ref() } == Some(&IApplicationFrameManager::IID);
    if manager_wanted && class_id == Some(&IN_PROCESS_MANAGER) {
        let frames: IApplicationFrameManager =
            HostedFrames::new(hosted_manager, in_process_manager, FRAMES.clone()).into();
        hlog!("phase=frame-factory-host result=redirected");
        // SAFETY: the caller takes the reference.
        unsafe { object.write(frames.into_raw()) };
        return S_OK;
    }
    // SAFETY: install() stores the export before it replaces the slot; arguments go through.
    let result = unsafe {
        let original: CoCreateInstanceFn = std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
        original(class, outer, context, iid, object)
    };
    if manager_wanted && class_id == Some(&HOSTED_MANAGER) && result.is_ok() {
        // CApplicationFrameService's own connection: the relay has to listen before it does.
        // SAFETY: a success wrote an object of the wanted interface.
        if let Some(manager) = unsafe { IApplicationFrameManager::from_raw_borrowed(&*object) } {
            FRAMES.watch(manager);
        }
    }
    result
}

pub struct FrameFactoryRedirect {
    _module: Library,
    _combase: Library,
    slot: *mut usize,
    original: usize,
}

impl FrameFactoryRedirect {
    pub fn install() -> Result<Self, String> {
        let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let system32 = PathBuf::from(system_root).join("System32");
        // SAFETY: absolute paths of installed Windows DLLs, kept loaded by the guard.
        let module = unsafe { Library::new(system32.join(MODULE)) }.map_err(|error| format!("load-{MODULE}: {error}"))?;
        let combase =
            unsafe { Library::new(system32.join("combase.dll")) }.map_err(|error| format!("load-combase: {error}"))?;
        // SAFETY: combase stays loaded in this guard.
        let original = unsafe {
            *combase
                .get::<CoCreateInstanceFn>(b"CoCreateInstance\0")
                .map_err(|error| format!("resolve-CoCreateInstance: {error}"))? as usize
        };
        let slot = crate::symbols::address(MODULE, IAT)? as *mut usize;
        // SAFETY: the slot is in the loaded module's import table.
        let current = unsafe { slot.read_volatile() };
        if current != original {
            return Err(format!("IAT target differs from combase export: current={current:#x} export={original:#x}"));
        }
        ORIGINAL.store(original, Ordering::Release);
        // SAFETY: validated slot of a module this guard keeps loaded.
        unsafe { crate::appframe_band::write_slot(slot, co_create_instance as *const () as usize) }?;
        Ok(Self { _module: module, _combase: combase, slot, original })
    }
}

impl Drop for FrameFactoryRedirect {
    fn drop(&mut self) {
        // SAFETY: the guard still owns both DLLs and the validated slot.
        if let Err(error) = unsafe { crate::appframe_band::write_slot(self.slot, self.original) } {
            hlog!("phase=restore-frame-factory-import error={error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32};
    use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

    const SERVER_DIED: HRESULT = HRESULT(0x8001_0007_u32 as i32);

    /// What the fake managers of one test were asked. A static, since `Connect` holds nothing.
    struct Calls {
        connections: AtomicU32,
        frames: AtomicU32,
        listeners: AtomicU32,
        layout: AtomicU32,
        /// How many managers still die when asked for a frame.
        deaths: AtomicU32,
        /// The last listener, for the test to play the manager's events.
        listener: Mutex<Option<IApplicationFrameEventHandler>>,
    }

    // SAFETY: the fakes are agile, and each test uses its own from one thread.
    unsafe impl Sync for Calls {}

    impl Calls {
        const fn new(deaths: u32) -> Self {
            Self {
                connections: AtomicU32::new(0),
                frames: AtomicU32::new(0),
                listeners: AtomicU32::new(0),
                layout: AtomicU32::new(0),
                deaths: AtomicU32::new(deaths),
                listener: Mutex::new(None),
            }
        }

        fn connect(&'static self) -> windows_core::Result<IApplicationFrameManager> {
            self.connections.fetch_add(1, Ordering::Relaxed);
            Ok(Fake { calls: self, dead: AtomicBool::new(false) }.into())
        }

        fn seen(&self) -> [u32; 4] {
            [&self.connections, &self.frames, &self.listeners, &self.layout].map(|n| n.load(Ordering::Relaxed))
        }

        fn chrome_offsets_changed(&self, frame: &IFakeFrame) -> HRESULT {
            let listener = self.listener.lock().unwrap().clone().expect("a listener");
            // SAFETY: a live frame.
            unsafe { listener.OnChromeOffsetsChanged(frame.as_raw()) }
        }
    }

    #[interface("6b0e3a55-51c4-4d5b-9a0f-0d1c2f3a4b5c")]
    unsafe trait IFakeFrame: IUnknown {
        fn GetFrameWindow(&self, window: *mut HWND) -> HRESULT;
    }

    #[implement(IFakeFrame)]
    struct FakeFrame(usize);

    impl IFakeFrame_Impl for FakeFrame_Impl {
        unsafe fn GetFrameWindow(&self, window: *mut HWND) -> HRESULT {
            // SAFETY: a writable output.
            unsafe { window.write(HWND(self.0 as *mut c_void)) };
            S_OK
        }
    }

    /// A real window, as `Frames` forgets the ones that are gone.
    fn window() -> usize {
        // SAFETY: no argument.
        unsafe { GetDesktopWindow() }.0 as usize
    }

    #[implement(IApplicationFrameManager)]
    struct Fake {
        calls: &'static Calls,
        dead: AtomicBool,
    }

    impl Fake {
        fn answer(&self) -> HRESULT {
            if self.dead.load(Ordering::Relaxed) { SERVER_DIED } else { S_OK }
        }
    }

    impl IApplicationFrameManager_Impl for Fake_Impl {
        unsafe fn CreateFrame(&self, frame: *mut *mut c_void) -> HRESULT {
            if self.calls.deaths.load(Ordering::Relaxed) > 0 {
                self.calls.deaths.fetch_sub(1, Ordering::Relaxed);
                self.dead.store(true, Ordering::Relaxed);
                return SERVER_DIED;
            }
            self.calls.frames.fetch_add(1, Ordering::Relaxed);
            let made: IFakeFrame = FakeFrame(window()).into();
            // SAFETY: a writable output.
            unsafe { frame.write(made.into_raw()) };
            S_OK
        }
        unsafe fn CreateFrameWithOptions(&self, _options: i32, frame: *mut *mut c_void) -> HRESULT {
            // SAFETY: as above.
            unsafe { self.CreateFrame(frame) }
        }
        unsafe fn DestroyFrame(&self, _frame: *mut c_void) -> HRESULT {
            self.answer()
        }
        unsafe fn GetFrameArray(&self, _frames: *mut *mut c_void) -> HRESULT {
            self.answer()
        }
        unsafe fn RegisterForFrameEvents(&self, handler: *mut c_void, cookie: *mut u32) -> HRESULT {
            // SAFETY: a live handler of this type, a writable cookie.
            unsafe {
                *self.calls.listener.lock().unwrap() =
                    IApplicationFrameEventHandler::from_raw_borrowed(&handler).cloned();
                cookie.write(1 + self.calls.listeners.fetch_add(1, Ordering::Relaxed));
            }
            self.answer()
        }
        unsafe fn UnregisterForFrameEvents(&self, _cookie: u32) -> HRESULT {
            self.answer()
        }
        unsafe fn EnableLayoutFrames(&self) -> HRESULT {
            self.calls.layout.fetch_add(1, Ordering::Relaxed);
            self.answer()
        }
    }

    /// One of twinui's listeners, with the answer it gives to every event.
    #[implement(IApplicationFrameEventHandler)]
    struct Ear(&'static AtomicU32, HRESULT);

    impl IApplicationFrameEventHandler_Impl for Ear_Impl {
        unsafe fn OnPositionChanged(&self, _frame: *mut c_void) -> HRESULT {
            self.1
        }
        unsafe fn OnCommand(&self, _frame: *mut c_void, _command: *const GUID, _argument: u32) -> HRESULT {
            self.1
        }
        unsafe fn OnChromeOffsetsChanged(&self, _frame: *mut c_void) -> HRESULT {
            self.0.fetch_add(1, Ordering::Relaxed);
            self.1
        }
    }

    fn com() {
        // SAFETY: initializes COM for the test's thread; agile references need it.
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
    }

    fn frames(connect: Connect, measuring: Connect) -> IApplicationFrameManager {
        com();
        HostedFrames::new(connect, measuring, Arc::default()).into()
    }

    fn make(frames: &IApplicationFrameManager) -> Result<IFakeFrame, HRESULT> {
        let mut frame = std::ptr::null_mut();
        // SAFETY: a writable output; a success wrote a frame of this type.
        unsafe {
            let result = frames.CreateFrame(&mut frame);
            if result.is_ok() { Ok(IFakeFrame::from_raw(frame)) } else { Err(result) }
        }
    }

    fn listen(frames: &IApplicationFrameManager, ear: Ear) -> u32 {
        let ear: IApplicationFrameEventHandler = ear.into();
        let mut cookie = 0;
        // SAFETY: a live listener, a writable cookie.
        assert_eq!(unsafe { frames.RegisterForFrameEvents(ear.as_raw(), &mut cookie) }, S_OK);
        cookie
    }

    #[test]
    fn frames_come_from_the_hosted_manager_connected_once() {
        static HOSTED: Calls = Calls::new(0);
        static MEASURING: Calls = Calls::new(0);
        let frames = frames(|| HOSTED.connect(), || MEASURING.connect());
        assert_eq!(HOSTED.seen(), [0, 0, 0, 0], "connects on first use");
        make(&frames).unwrap();
        make(&frames).unwrap();
        assert_eq!(HOSTED.seen(), [1, 2, 1, 0]);
        assert_eq!(MEASURING.seen(), [0, 0, 0, 0]);
    }

    /// The hosted manager is shared by every app: this call there strips all their frames.
    #[test]
    fn a_measuring_manager_never_touches_the_hosted_one() {
        static HOSTED: Calls = Calls::new(0);
        static MEASURING: Calls = Calls::new(0);
        let frames = frames(|| HOSTED.connect(), || MEASURING.connect());
        // SAFETY: a call without arguments.
        assert_eq!(unsafe { frames.EnableLayoutFrames() }, S_OK);
        make(&frames).unwrap();
        assert_eq!(HOSTED.seen(), [0, 0, 0, 0]);
        assert_eq!(MEASURING.seen(), [1, 1, 0, 1]);
    }

    #[test]
    fn a_manager_that_hosts_refuses_to_measure() {
        static HOSTED: Calls = Calls::new(0);
        static MEASURING: Calls = Calls::new(0);
        let frames = frames(|| HOSTED.connect(), || MEASURING.connect());
        make(&frames).unwrap();
        // SAFETY: a call without arguments.
        assert_eq!(unsafe { frames.EnableLayoutFrames() }, E_UNEXPECTED);
        assert_eq!(HOSTED.seen(), [1, 1, 1, 0]);
    }

    /// A dialog learns that the app draws its title bar, whatever the first listener answers.
    #[test]
    fn listeners_hear_about_their_frames_until_one_knows_them() {
        static HOSTED: Calls = Calls::new(0);
        static HEARD: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
        let frames = frames(|| HOSTED.connect(), || HOSTED.connect());
        listen(&frames, Ear(&HEARD[0], NOT_FOUND));
        let known = listen(&frames, Ear(&HEARD[1], S_OK));
        listen(&frames, Ear(&HEARD[2], S_OK));
        let heard = || HEARD.each_ref().map(|n| n.load(Ordering::Relaxed));
        let frame = make(&frames).unwrap();
        assert_eq!(HOSTED.chrome_offsets_changed(&frame), S_OK);
        assert_eq!(heard(), [1, 1, 0]);
        // SAFETY: plain values.
        unsafe {
            assert_eq!(frames.UnregisterForFrameEvents(known), S_OK);
            assert_eq!(frames.UnregisterForFrameEvents(known), E_POINTER);
        }
        assert_eq!(HOSTED.chrome_offsets_changed(&frame), S_OK);
        assert_eq!(heard(), [2, 1, 1]);
    }

    /// Every app's frame passes here: only the service that made it may answer.
    #[test]
    fn frames_of_ordinary_apps_go_to_the_next_listener() {
        static HOSTED: Calls = Calls::new(0);
        static HEARD: AtomicU32 = AtomicU32::new(0);
        let frames = frames(|| HOSTED.connect(), || HOSTED.connect());
        listen(&frames, Ear(&HEARD, S_OK));
        let app: IFakeFrame = FakeFrame(0x1234).into();
        assert_eq!(HOSTED.chrome_offsets_changed(&app), NOT_FOUND);
        let own = make(&frames).unwrap();
        assert_eq!(HOSTED.chrome_offsets_changed(&app), NOT_FOUND);
        // SAFETY: a live frame.
        assert_eq!(unsafe { frames.DestroyFrame(own.as_raw()) }, S_OK);
        assert_eq!(HOSTED.chrome_offsets_changed(&own), NOT_FOUND, "no longer ours");
        assert_eq!(HEARD.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_dead_host_is_replaced_and_heard_again() {
        static HOSTED: Calls = Calls::new(0);
        static HEARD: AtomicU32 = AtomicU32::new(0);
        let frames = frames(|| HOSTED.connect(), || HOSTED.connect());
        listen(&frames, Ear(&HEARD, S_OK));
        assert_eq!(HOSTED.seen(), [1, 0, 1, 0]);
        HOSTED.deaths.store(1, Ordering::Relaxed);
        let frame = make(&frames).unwrap();
        assert_eq!(HOSTED.seen(), [2, 1, 2, 0], "connected again, listening again");
        assert_eq!(HOSTED.chrome_offsets_changed(&frame), S_OK);
        assert_eq!(HEARD.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_host_that_keeps_dying_fails_once_retried() {
        static HOSTED: Calls = Calls::new(9);
        let frames = frames(|| HOSTED.connect(), || HOSTED.connect());
        assert_eq!(make(&frames).err(), Some(SERVER_DIED));
        assert_eq!(HOSTED.seen(), [2, 0, 2, 0]);
    }
}
