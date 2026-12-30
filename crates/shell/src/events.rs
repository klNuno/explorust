//! Named events: the ready signal the guard waits for and the quit request of `--quit`.

use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, OpenEventW, ResetEvent, SetEvent,
    SYNCHRONIZATION_SYNCHRONIZE, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::core::{HSTRING, PCWSTR};

pub const QUIT_EVENT: &str = r"Local\explorust-quit";
pub use crate::launch_timing::RELOAD_EVENT;

static MAIN_WAKE: AtomicIsize = AtomicIsize::new(0);

/// Wakes the shell main loop immediately when internal state changes (problem, device loss, host end).
pub fn wake_main() {
    let raw = MAIN_WAKE.load(Ordering::Acquire);
    if raw != 0 {
        // SAFETY: registered while the owning event lives in shell(); cleared before Drop.
        let _ = unsafe { SetEvent(HANDLE(raw as *mut _)) };
    }
}

/// Keeps `wake` registered for `wake_main()` until dropped.
pub struct MainWakeGuard;

impl MainWakeGuard {
    pub fn register(wake: &Owned) -> Self {
        MAIN_WAKE.store(wake.0.0 as isize, Ordering::Release);
        Self
    }
}

impl Drop for MainWakeGuard {
    fn drop(&mut self) {
        MAIN_WAKE.store(0, Ordering::Release);
    }
}

/// Sets an event another process created (the guard's ready event, or a running shell's quit event).
pub fn set_existing(name: &str) -> Result<(), String> {
    // SAFETY: opens, sets and closes a handle owned here.
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(name)).map_err(|e| format!("{name}: {e}"))?;
        let r = SetEvent(h).map_err(|e| format!("{name}: {e}"));
        let _ = CloseHandle(h);
        r
    }
}

/// Waits until any handle in `handles` is signalled or `ms` elapses (`INFINITE` waits forever).
pub fn wait_any(handles: &[HANDLE], ms: u32) -> Option<usize> {
    // SAFETY: caller passes live waitable Win32 handles.
    let r = unsafe { WaitForMultipleObjects(handles, false, ms) };
    let idx = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
    (idx < handles.len()).then_some(idx)
}

pub struct Owned(HANDLE);

impl Owned {
    /// A manual-reset event this process owns.
    pub fn create(name: &str) -> Result<Owned, String> {
        // SAFETY: plain event creation.
        unsafe { CreateEventW(None, true, false, &HSTRING::from(name)) }
            .map(Owned)
            .map_err(|e| format!("CreateEvent {name}: {e}"))
    }

    /// An unnamed auto-reset event owned by this process.
    pub fn create_auto() -> Result<Owned, String> {
        // SAFETY: unnamed event creation.
        unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map(Owned)
            .map_err(|e| format!("CreateEvent: {e}"))
    }

    /// Opens a named event offered by the supervising guard without creating it.
    pub fn open_for_signal(name: &str) -> Option<Self> {
        // SAFETY: the returned handle is closed by the owner.
        unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(name)) }.ok().map(Self)
    }

    pub fn handle(&self) -> HANDLE {
        self.0
    }

    pub fn wait(&self, ms: u32) -> bool {
        // SAFETY: the handle is valid while self lives.
        unsafe { WaitForSingleObject(self.0, ms) == WAIT_OBJECT_0 }
    }

    pub fn open_for_wait(name: &str) -> Option<Self> {
        // SAFETY: the returned handle is closed by the owner.
        unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, &HSTRING::from(name)) }.ok().map(Self)
    }

    pub fn is_signalled(name: &str) -> bool {
        Self::open_for_wait(name).is_some_and(|event| event.wait(0))
    }

    pub fn signal(&self) -> Result<(), String> {
        // SAFETY: the handle is valid while self lives.
        unsafe { SetEvent(self.0) }.map_err(|e| e.to_string())
    }

    pub fn reset(&self) -> Result<(), String> {
        // SAFETY: the handle is valid while self lives.
        unsafe { ResetEvent(self.0) }.map_err(|e| e.to_string())
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: closes the handle this struct owns.
        let _ = unsafe { CloseHandle(self.0) };
    }
}
