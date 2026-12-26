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
//! One answer differs between the two. ApplicationFrameHost builds its frames without a splash
//! screen, so `SetSystemVisual(none)`, the removal of the splash, always fails there with
//! ERROR_INVALID_STATE. The modal manager takes it as fatal and closes the dialog as it opens, so
//! that single answer becomes a success (`no_splash_to_remove`).

#![allow(non_snake_case)] // The interface keeps Windows' method names.

use std::{
    cell::Cell,
    ffi::c_void,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use libloading::Library;
use windows::Win32::{
    Foundation::HMODULE,
    System::{
        Com::{CLSCTX_LOCAL_SERVER, CLSCTX_NO_CODE_DOWNLOAD, CoCreateInstance},
        LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW},
    },
};
use windows_core::{AgileReference, GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, implement, interface};

const MODULE: &str = "twinui.pcshell.dll";
const IAT: &str = "__imp_CoCreateInstance";
/// ApplicationFrame.dll's manager, created in the calling process.
const IN_PROCESS_MANAGER: GUID = GUID::from_u128(0xddc05a5a_351a_4e06_8eaf_54ec1bc2dcea);
/// The same manager, served by ApplicationFrameHost.exe.
const HOSTED_MANAGER: GUID = GUID::from_u128(0xb9b05098_3e30_483f_87f7_027ca78da287);

const E_POINTER: HRESULT = HRESULT(0x8000_4003_u32 as i32);
const S_OK: HRESULT = HRESULT(0);
/// HRESULT_FROM_WIN32(ERROR_INVALID_STATE)
const INVALID_STATE: HRESULT = HRESULT(0x8007_139f_u32 as i32);

/// `IApplicationFrame::SetSystemVisual`'s place in its vtable.
const SET_SYSTEM_VISUAL: usize = 7;
/// FRAME_SYSTEM_VISUAL: no splash screen.
const VISUAL_NONE: i32 = 0;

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

struct Listener {
    cookie: u32,
    handler: AgileReference<IUnknown>,
    /// The cookie the connected manager gave.
    hosted: u32,
}

#[derive(Default)]
struct State {
    manager: Option<AgileReference<IApplicationFrameManager>>,
    listeners: Vec<Listener>,
    last_cookie: u32,
    layout_frames: bool,
}

type Connect = fn() -> windows_core::Result<IApplicationFrameManager>;

fn connect_to_frame_host() -> windows_core::Result<IApplicationFrameManager> {
    // SAFETY: the class and interface are the pair CApplicationFrameService asks for.
    unsafe { CoCreateInstance(&HOSTED_MANAGER, None, CLSCTX_LOCAL_SERVER | CLSCTX_NO_CODE_DOWNLOAD) }
}

/// Stands for the in-process manager in twinui's FrameFactory.
#[implement(IApplicationFrameManager)]
struct HostedFrames {
    connect: Connect,
    // Never held across a COM call: a call to another process can bring one back on this thread.
    state: Mutex<State>,
}

impl HostedFrames {
    fn new(connect: Connect) -> Self {
        Self { connect, state: Mutex::default() }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn manager(&self) -> windows_core::Result<IApplicationFrameManager> {
        let known = self.state().manager.clone();
        if let Some(known) = known {
            return known.resolve();
        }
        let manager = (self.connect)().inspect_err(|error| hlog!("phase=frame-factory-host connect error={error}"))?;
        let (listeners, layout_frames) = {
            let mut state = self.state();
            state.manager = Some(AgileReference::new(&manager)?);
            let listeners: Vec<_> = state.listeners.iter().map(|l| (l.cookie, l.handler.clone())).collect();
            (listeners, state.layout_frames)
        };
        hlog!("phase=frame-factory-host result=connected listeners={}", listeners.len());
        for (cookie, handler) in listeners {
            let mut hosted = 0;
            // SAFETY: both references are resolved for this thread, the cookie is writable.
            let result = handler
                .resolve()
                .map_or_else(|error| error.code(), |handler| unsafe {
                    manager.RegisterForFrameEvents(handler.as_raw(), &mut hosted)
                });
            hlog!("phase=frame-factory-host listener={cookie} result={result:?}");
            if let Some(listener) = self.state().listeners.iter_mut().find(|l| l.cookie == cookie) {
                listener.hosted = hosted;
            }
        }
        if layout_frames {
            // SAFETY: a call without arguments on a live interface.
            let _ = unsafe { manager.EnableLayoutFrames() };
        }
        Ok(manager)
    }

    /// Runs a call on the hosted manager, once more on a new one when its process is gone.
    fn call(&self, name: &str, call: impl Fn(&IApplicationFrameManager) -> HRESULT) -> HRESULT {
        let attempt = || self.manager().map_or_else(|error| error.code(), |manager| call(&manager));
        let mut result = attempt();
        if server_gone(result) {
            hlog!("phase=frame-factory-host call={name} result={result:?}, connecting again");
            self.state().manager = None;
            result = attempt();
        }
        hlog!("phase=frame-factory-host call={name} result={result:?}");
        result
    }
}

impl IApplicationFrameManager_Impl for HostedFrames_Impl {
    unsafe fn CreateFrame(&self, frame: *mut *mut c_void) -> HRESULT {
        // SAFETY: the caller's output pointer goes through unchanged.
        let result = self.call("CreateFrame", |manager| unsafe { manager.CreateFrame(frame) });
        frame_created(result, frame);
        result
    }

    unsafe fn CreateFrameWithOptions(&self, options: i32, frame: *mut *mut c_void) -> HRESULT {
        // SAFETY: as above.
        let result = self.call("CreateFrameWithOptions", |manager| unsafe {
            manager.CreateFrameWithOptions(options, frame)
        });
        frame_created(result, frame);
        result
    }

    unsafe fn DestroyFrame(&self, frame: *mut c_void) -> HRESULT {
        // SAFETY: the caller owns the frame for the call.
        self.call("DestroyFrame", |manager| unsafe { manager.DestroyFrame(frame) })
    }

    unsafe fn GetFrameArray(&self, frames: *mut *mut c_void) -> HRESULT {
        // SAFETY: the caller's output pointer goes through unchanged.
        self.call("GetFrameArray", |manager| unsafe { manager.GetFrameArray(frames) })
    }

    unsafe fn RegisterForFrameEvents(&self, handler: *mut c_void, cookie: *mut u32) -> HRESULT {
        // SAFETY: a COM pointer borrowed for the call.
        let Some(handler_ref) = (unsafe { IUnknown::from_raw_borrowed(&handler) }) else {
            return E_POINTER;
        };
        if cookie.is_null() {
            return E_POINTER;
        }
        let agile = match AgileReference::new(handler_ref) {
            Ok(agile) => agile,
            Err(error) => return error.code(),
        };
        let hosted = Cell::new(0);
        // SAFETY: the handler is alive for the call, the cookie is writable.
        let result = self.call("RegisterForFrameEvents", |manager| unsafe {
            manager.RegisterForFrameEvents(handler, hosted.as_ptr())
        });
        if result.is_err() {
            return result;
        }
        let mut state = self.state();
        state.last_cookie += 1;
        let own = state.last_cookie;
        state.listeners.push(Listener { cookie: own, handler: agile, hosted: hosted.get() });
        // SAFETY: checked above.
        unsafe { cookie.write(own) };
        S_OK
    }

    unsafe fn UnregisterForFrameEvents(&self, cookie: u32) -> HRESULT {
        let listener = {
            let mut state = self.state();
            state.listeners.iter().position(|l| l.cookie == cookie).map(|at| state.listeners.remove(at))
        };
        let Some(listener) = listener else { return E_POINTER };
        // SAFETY: a plain value goes through.
        self.call("UnregisterForFrameEvents", |manager| unsafe { manager.UnregisterForFrameEvents(listener.hosted) })
    }

    unsafe fn EnableLayoutFrames(&self) -> HRESULT {
        self.state().layout_frames = true;
        // SAFETY: a call without arguments.
        self.call("EnableLayoutFrames", |manager| unsafe { manager.EnableLayoutFrames() })
    }
}

type SetSystemVisualFn = unsafe extern "system" fn(*mut c_void, i32) -> HRESULT;

/// The patched entry of the frame proxy's vtable, and what it held. 0 before the first frame.
static VISUAL_SLOT: AtomicUsize = AtomicUsize::new(0);
static VISUAL_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

/// The splash screen's removal on a frame that never had one is done, not failed.
fn no_splash_to_remove(visual: i32, result: HRESULT) -> bool {
    visual == VISUAL_NONE && result == INVALID_STATE
}

unsafe extern "system" fn set_system_visual(frame: *mut c_void, visual: i32) -> HRESULT {
    // SAFETY: the original is stored before the slot leads here; arguments go through.
    let result = unsafe {
        let original: SetSystemVisualFn = std::mem::transmute(VISUAL_ORIGINAL.load(Ordering::Acquire));
        original(frame, visual)
    };
    if no_splash_to_remove(visual, result) { S_OK } else { result }
}

/// Redirects `SetSystemVisual` for ApplicationFrameHost's frames. Their proxies share one vtable,
/// so the first frame settles it.
fn frame_created(result: HRESULT, frame: *mut *mut c_void) {
    if result.is_err() || VISUAL_SLOT.load(Ordering::Acquire) != 0 {
        return;
    }
    // SAFETY: a successful call wrote a live frame, whose first field is its vtable.
    match unsafe { redirect_visual(*frame) } {
        Ok(()) => hlog!("phase=frame-factory-host splash=redirected"),
        Err(error) => hlog!("phase=frame-factory-host splash-error={error}"),
    }
}

/// # Safety
/// `frame` is null or a live `IApplicationFrame`.
unsafe fn redirect_visual(frame: *mut c_void) -> Result<(), String> {
    if frame.is_null() {
        return Err("no frame".into());
    }
    // SAFETY: an IApplicationFrame has more entries than SET_SYSTEM_VISUAL.
    let slot = unsafe { (*frame.cast::<*mut usize>()).add(SET_SYSTEM_VISUAL) };
    let mut module = HMODULE::default();
    // The proxy's DLL stays loaded, so that the entry can always be put back.
    // SAFETY: an address and a writable handle.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            PCWSTR(slot.cast()),
            &mut module,
        )
    }
    .map_err(|error| format!("the proxy is outside any module: {error}"))?;
    // SAFETY: the slot is a method of a live vtable.
    VISUAL_ORIGINAL.store(unsafe { slot.read_volatile() }, Ordering::Release);
    // SAFETY: as above, in a module that stays loaded.
    unsafe { crate::appframe_band::write_slot(slot, set_system_visual as *const () as usize) }?;
    VISUAL_SLOT.store(slot as usize, Ordering::Release);
    Ok(())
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
    if outer.is_null()
        && !object.is_null()
        // SAFETY: CoCreateInstance's callers pass valid class and interface ids, or null.
        && unsafe { class.as_ref() } == Some(&IN_PROCESS_MANAGER)
        && unsafe { iid.as_ref() } == Some(&IApplicationFrameManager::IID)
    {
        let frames: IApplicationFrameManager = HostedFrames::new(connect_to_frame_host).into();
        hlog!("phase=frame-factory-host result=redirected");
        // SAFETY: the caller takes the reference.
        unsafe { object.write(frames.into_raw()) };
        return S_OK;
    }
    // SAFETY: install() stores the export before it replaces the slot; arguments go through.
    unsafe {
        let original: CoCreateInstanceFn = std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
        original(class, outer, context, iid, object)
    }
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
        let visual = VISUAL_SLOT.swap(0, Ordering::AcqRel) as *mut usize;
        if !visual.is_null() {
            // SAFETY: redirect_visual pinned the module that holds the entry.
            let restored = unsafe { crate::appframe_band::write_slot(visual, VISUAL_ORIGINAL.load(Ordering::Acquire)) };
            if let Err(error) = restored {
                hlog!("phase=restore-frame-visual error={error}");
            }
        }
    }
}
