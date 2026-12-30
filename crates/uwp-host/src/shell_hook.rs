//! explorust: shell hook messages for twinui's immersive shell hook service.
//!
//! twinui.dll's `CImmersiveShellHookService` gets its shell hook messages (the registered
//! `SHELLHOOK` message) through `CImmersiveWindowMessageService`, whose message window is a
//! hidden `WorkerW` made by `SHCreateWorkerWindowW` in this process. twinui never calls
//! `RegisterShellHookWindow` on that window itself (it only imports `DeregisterShellHookWindow`):
//! explorer does it. Without it, no `UwpWindowEventDispatcher` sink sees HSHELL 0x24 or 0x26, so a
//! frameless shell-experience CoreWindow (the notification center and calendar, the toasts) waits
//! on its readiness flags forever and never shows.
//!
//! The window comes from the service itself: `QueryService(SID_ImmersiveWindowMessageService)`,
//! then the private `IObjectWithWindow` (b482cd93, slot 4 `GetWindow`), as read from twinui's
//! `CImmersiveWindowMessageService` vtable and QueryInterface on 26300.

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance, IServiceProvider},
        UI::WindowsAndMessaging::{
            CallWindowProcW, GWLP_WNDPROC, GetWindowThreadProcessId, IsWindow,
            RegisterShellHookWindow, RegisterWindowMessageW, SetWindowLongPtrW, WNDPROC,
        },
    },
    core::{GUID, HRESULT, IUnknown, Interface, w},
};

/// twinui's own window procedure, called after the code is logged.
static PREVIOUS: AtomicIsize = AtomicIsize::new(0);
static SHELLHOOK: AtomicU32 = AtomicU32::new(0);
static SEEN: AtomicU32 = AtomicU32::new(0);

/// Logs the shell hook codes the service window gets (the first 60, then only the presentation
/// readiness codes 0x24 and 0x26 that frameless CoreWindows wait on), then hands every message to
/// twinui unchanged.
unsafe extern "system" fn observe(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg != 0 && msg == SHELLHOOK.load(Ordering::Relaxed) {
        let code = wparam.0 & 0x7fff;
        let seen = SEEN.fetch_add(1, Ordering::Relaxed);
        if seen < 60 || code == 0x24 || code == 0x26 {
            hlog!("phase=shell-hook-message code={:#x} lparam={:#x} n={seen}", wparam.0, lparam.0);
        }
    }
    // SAFETY: PREVIOUS holds the window procedure SetWindowLongPtrW returned for this window.
    let previous: WNDPROC = unsafe { std::mem::transmute(PREVIOUS.load(Ordering::Relaxed)) };
    unsafe { CallWindowProcW(previous, hwnd, msg, wparam, lparam) }
}

fn watch(hwnd: HWND) {
    // SAFETY: the window belongs to this process; the previous procedure is stored before any
    // message can reach `observe` on twinui's thread (SetWindowLongPtrW returns it atomically,
    // and a 0 previous is never installed over).
    unsafe {
        SHELLHOOK.store(RegisterWindowMessageW(w!("SHELLHOOK")), Ordering::Relaxed);
        let previous = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
        if previous == 0 {
            return;
        }
        PREVIOUS.store(previous, Ordering::Relaxed);
        let replaced = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, observe as *const () as isize);
        if replaced != 0 && replaced != previous {
            PREVIOUS.store(replaced, Ordering::Relaxed);
        }
        hlog!("phase=shell-hook-watch window={:#x} installed={}", hwnd.0 as usize, replaced != 0);
    }
}

const IMMERSIVE_SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
/// `IID_IImmersiveWindowMessageService`, also its service id.
const WINDOW_MESSAGE_SERVICE: GUID = GUID::from_u128(0xfc62ce95_8396_401a_b74f_88df0d75e112);
/// twinui's private `IObjectWithWindow` (SetWindow at slot 3, GetWindow at slot 4).
const OBJECT_WITH_WINDOW: GUID = GUID::from_u128(0xb482cd93_28d0_4f19_b018_d0bd02102dcc);

/// How long the controller has to publish the service.
const LIMIT: Duration = Duration::from_secs(10);

/// Registers the window message service's window once it exists. `tick` is called on each pass of
/// the host loop until it succeeds or gives up.
pub(crate) struct ShellHookBridge {
    /// When it gives up; `None` once it is done.
    until: Option<Instant>,
    tries: u32,
}

impl ShellHookBridge {
    pub(crate) fn new() -> Self {
        Self { until: Some(Instant::now() + LIMIT), tries: 0 }
    }

    pub(crate) fn active(&self) -> bool {
        self.until.is_some()
    }

    pub(crate) fn tick(&mut self) {
        let Some(until) = self.until else { return };
        let last = Instant::now() >= until;
        self.tries += 1;
        match message_window() {
            Ok(hwnd) => {
                // SAFETY: the window belongs to this process (checked below) and outlives the call.
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(HWND(hwnd as *mut c_void), Some(&mut pid)) };
                let ok = unsafe { RegisterShellHookWindow(HWND(hwnd as *mut c_void)) }.as_bool();
                hlog!(
                    "phase=shell-hook window={hwnd:#x} pid={pid} own={} RegisterShellHookWindow={ok} try={}",
                    pid == std::process::id(),
                    self.tries
                );
                if ok {
                    self.until = None;
                    bus::shell_hook_sink::set(hwnd as isize);
                    watch(HWND(hwnd as *mut c_void));
                }
            }
            Err(error) => {
                if self.tries == 1 || last {
                    hlog!("phase=shell-hook try={} error={error}", self.tries);
                }
            }
        }
        if last {
            self.until = None;
        }
    }
}

fn message_window() -> windows::core::Result<usize> {
    type GetWindow = unsafe extern "system" fn(*mut c_void, *mut HWND) -> HRESULT;
    // SAFETY: runs on the host STA after the controller started; the slots are the ones read from
    // twinui's vtable (see the module comment) and every pointer is checked before use.
    unsafe {
        let shell: IServiceProvider = CoCreateInstance(&IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER)?;
        let mut raw = std::ptr::null_mut();
        (shell.vtable().QueryService)(
            shell.as_raw(),
            &WINDOW_MESSAGE_SERVICE,
            &WINDOW_MESSAGE_SERVICE,
            &mut raw,
        )
        .ok()?;
        if raw.is_null() {
            return Err(HRESULT(0x80004003u32 as i32).into());
        }
        let service = IUnknown::from_raw(raw);
        let mut raw = std::ptr::null_mut();
        service.query(&OBJECT_WITH_WINDOW, &mut raw).ok()?;
        if raw.is_null() {
            return Err(HRESULT(0x80004002u32 as i32).into());
        }
        let object = IUnknown::from_raw(raw);
        let get: GetWindow =
            std::mem::transmute(object.as_raw().cast::<*const usize>().read().add(4).read());
        let mut hwnd = HWND::default();
        get(object.as_raw(), &mut hwnd).ok()?;
        if hwnd.is_invalid() || !IsWindow(Some(hwnd)).as_bool() {
            return Err(HRESULT(0x80070578u32 as i32).into());
        }
        Ok(hwnd.0 as usize)
    }
}
