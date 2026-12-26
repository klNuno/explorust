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
    // Never held across a COM call: a call to another process can bring one back on this thread.
    state: Mutex<State>,
}

impl HostedFrames {
    fn new(connect: Connect, measuring: Connect) -> Self {
        Self { connect, measuring, state: Mutex::default() }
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
        let listeners: Vec<_> = {
            let mut state = self.state();
            state.manager = Some(AgileReference::new(&manager)?);
            state.listeners.iter().map(|l| (l.cookie, l.handler.clone())).collect()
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
        self.call("CreateFrame", |manager| unsafe { manager.CreateFrame(frame) })
    }

    unsafe fn CreateFrameWithOptions(&self, options: i32, frame: *mut *mut c_void) -> HRESULT {
        // SAFETY: as above.
        self.call("CreateFrameWithOptions", |manager| unsafe { manager.CreateFrameWithOptions(options, frame) })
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
        if self.state().manager.is_some() {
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
                self.state().manager = Some(manager);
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
    if outer.is_null()
        && !object.is_null()
        // SAFETY: CoCreateInstance's callers pass valid class and interface ids, or null.
        && unsafe { class.as_ref() } == Some(&IN_PROCESS_MANAGER)
        && unsafe { iid.as_ref() } == Some(&IApplicationFrameManager::IID)
    {
        let frames: IApplicationFrameManager = HostedFrames::new(hosted_manager, in_process_manager).into();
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    const SERVER_DIED: HRESULT = HRESULT(0x8001_0007_u32 as i32);

    /// What one fake manager was asked. One set of counters per test, since `Connect` holds none.
    struct Calls {
        connections: AtomicU32,
        frames: AtomicU32,
        listeners: AtomicU32,
        removed: AtomicU32,
        layout: AtomicU32,
        /// How many `CreateFrame` calls still answer that the process died.
        deaths: AtomicU32,
    }

    impl Calls {
        const fn new(deaths: u32) -> Self {
            Self {
                connections: AtomicU32::new(0),
                frames: AtomicU32::new(0),
                listeners: AtomicU32::new(0),
                removed: AtomicU32::new(0),
                layout: AtomicU32::new(0),
                deaths: AtomicU32::new(deaths),
            }
        }

        fn connect(&'static self) -> windows_core::Result<IApplicationFrameManager> {
            self.connections.fetch_add(1, Ordering::Relaxed);
            Ok(Fake(self).into())
        }

        fn seen(&self) -> [u32; 4] {
            [&self.connections, &self.frames, &self.listeners, &self.layout].map(|n| n.load(Ordering::Relaxed))
        }
    }

    #[implement(IApplicationFrameManager)]
    struct Fake(&'static Calls);

    impl IApplicationFrameManager_Impl for Fake_Impl {
        unsafe fn CreateFrame(&self, _frame: *mut *mut c_void) -> HRESULT {
            if self.0.deaths.load(Ordering::Relaxed) > 0 {
                self.0.deaths.fetch_sub(1, Ordering::Relaxed);
                return SERVER_DIED;
            }
            self.0.frames.fetch_add(1, Ordering::Relaxed);
            S_OK
        }
        unsafe fn CreateFrameWithOptions(&self, _options: i32, _frame: *mut *mut c_void) -> HRESULT {
            S_OK
        }
        unsafe fn DestroyFrame(&self, _frame: *mut c_void) -> HRESULT {
            S_OK
        }
        unsafe fn GetFrameArray(&self, _frames: *mut *mut c_void) -> HRESULT {
            S_OK
        }
        unsafe fn RegisterForFrameEvents(&self, _handler: *mut c_void, cookie: *mut u32) -> HRESULT {
            // Other cookies than the ones HostedFrames gives.
            let cookie_value = 100 + self.0.listeners.fetch_add(1, Ordering::Relaxed);
            // SAFETY: HostedFrames passes a writable cookie.
            unsafe { cookie.write(cookie_value) };
            S_OK
        }
        unsafe fn UnregisterForFrameEvents(&self, cookie: u32) -> HRESULT {
            self.0.removed.store(cookie, Ordering::Relaxed);
            S_OK
        }
        unsafe fn EnableLayoutFrames(&self) -> HRESULT {
            self.0.layout.fetch_add(1, Ordering::Relaxed);
            S_OK
        }
    }

    fn com() {
        // SAFETY: initializes COM for the test's thread; agile references need it.
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
    }

    #[test]
    fn frames_come_from_the_hosted_manager_connected_once() {
        static HOSTED: Calls = Calls::new(0);
        static MEASURING: Calls = Calls::new(0);
        com();
        let frames: IApplicationFrameManager = HostedFrames::new(|| HOSTED.connect(), || MEASURING.connect()).into();
        assert_eq!(HOSTED.seen(), [0, 0, 0, 0], "connects on first use");
        let mut frame = std::ptr::null_mut();
        // SAFETY: a writable output.
        unsafe {
            assert_eq!(frames.CreateFrame(&mut frame), S_OK);
            assert_eq!(frames.CreateFrame(&mut frame), S_OK);
        }
        assert_eq!(HOSTED.seen(), [1, 2, 0, 0]);
        assert_eq!(MEASURING.seen(), [0, 0, 0, 0]);
    }

    /// The hosted manager is shared by every app: this call there strips all their frames.
    #[test]
    fn a_measuring_manager_never_touches_the_hosted_one() {
        static HOSTED: Calls = Calls::new(0);
        static MEASURING: Calls = Calls::new(0);
        com();
        let frames: IApplicationFrameManager = HostedFrames::new(|| HOSTED.connect(), || MEASURING.connect()).into();
        let mut frame = std::ptr::null_mut();
        // SAFETY: a writable output.
        unsafe {
            assert_eq!(frames.EnableLayoutFrames(), S_OK);
            assert_eq!(frames.CreateFrame(&mut frame), S_OK);
        }
        assert_eq!(HOSTED.seen(), [0, 0, 0, 0]);
        assert_eq!(MEASURING.seen(), [1, 1, 0, 1]);
    }

    #[test]
    fn a_manager_that_hosts_refuses_to_measure() {
        static HOSTED: Calls = Calls::new(0);
        static MEASURING: Calls = Calls::new(0);
        com();
        let frames: IApplicationFrameManager = HostedFrames::new(|| HOSTED.connect(), || MEASURING.connect()).into();
        let mut frame = std::ptr::null_mut();
        // SAFETY: a writable output.
        unsafe {
            assert_eq!(frames.CreateFrame(&mut frame), S_OK);
            assert_eq!(frames.EnableLayoutFrames(), E_UNEXPECTED);
        }
        assert_eq!(HOSTED.seen(), [1, 1, 0, 0]);
    }

    #[test]
    fn a_dead_host_is_replaced_and_hears_the_same_listeners() {
        static HOSTED: Calls = Calls::new(0);
        com();
        let frames: IApplicationFrameManager = HostedFrames::new(|| HOSTED.connect(), || HOSTED.connect()).into();
        let handler: IUnknown = frames.cast().unwrap();
        let mut cookie = 0;
        let mut frame = std::ptr::null_mut();
        // SAFETY: live handler, writable outputs.
        unsafe {
            assert_eq!(frames.RegisterForFrameEvents(handler.as_raw(), &mut cookie), S_OK);
            HOSTED.deaths.store(1, Ordering::Relaxed);
            assert_eq!(frames.CreateFrame(&mut frame), S_OK);
            assert_eq!(HOSTED.seen(), [2, 1, 2, 0], "connected again, listener registered again");
            // The caller's cookie still works, translated to the new manager's.
            assert_eq!(frames.UnregisterForFrameEvents(cookie), S_OK);
        }
        assert_eq!(HOSTED.removed.load(Ordering::Relaxed), 101);
    }

    #[test]
    fn a_host_that_keeps_dying_fails_once_retried() {
        static HOSTED: Calls = Calls::new(9);
        com();
        let frames: IApplicationFrameManager = HostedFrames::new(|| HOSTED.connect(), || HOSTED.connect()).into();
        let mut frame = std::ptr::null_mut();
        // SAFETY: a writable output.
        assert_eq!(unsafe { frames.CreateFrame(&mut frame) }, SERVER_DIED);
        assert_eq!(HOSTED.seen(), [2, 0, 0, 0]);
    }
}
