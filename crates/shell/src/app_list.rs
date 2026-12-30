//! Keeps Windows' own app list (`shell:AppsFolder`) up to date, as Explorer's shell does.
//!
//! Every program reads that list from a cache in the user's profile, but only one process per
//! session rebuilds it from the Start menu folders: Explorer, when it is the shell. Without it an
//! app installed since never appears, in our Start or in another launcher. appresolver.dll grants
//! the role to other shells by program name, through a value under `HKLM\...\Winlogon\ShellPrograms`
//! (Windows ships one for `ShellAppRuntime.exe`); the guard writes ours when it installs
//! (`reg::APP_LIST_HOST`). appresolver.dll reads it once per process.

use crate::log;
use std::ffi::c_void;
use std::time::Duration;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG};
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, interface};

const CLSID_START_MENU_CACHE: GUID = GUID::from_u128(0x660b90c8_73a9_4b58_8cae_355b7f55341b);

/// What Explorer passes at logon: the first refresh of the session, over every folder.
const LOGON_REFRESH: u32 = 0x4 | 0x8;

/// Making the object takes milliseconds; a stuck COM call must not hold the desktop back.
const OWNER_WAIT: Duration = Duration::from_secs(2);

// Order and arguments read from Microsoft's public symbols (appresolver.dll 10.0.26100.10248,
// `CAppResolver`'s `IStartMenuItemsCache`). Only the two methods Explorer needs are called.
#[interface("ba5a92ae-bfd7-4916-854f-6b3a402b84a8")]
unsafe trait IStartMenuItemsCache: IUnknown {
    fn on_change_notify(&self, id: u32, event: i32, item: *const c_void, other: *const c_void) -> HRESULT;
    fn register_for_notifications(&self) -> HRESULT;
    fn unregister_for_notifications(&self) -> HRESULT;
    fn pause_notifications(&self) -> HRESULT;
    fn resume_notifications(&self) -> HRESULT;
    fn register_ar_notify(&self, sink: *mut c_void) -> HRESULT;
    fn refresh_cache(&self, flags: u32) -> HRESULT;
}

/// Handle returned by `start()`; wait on it before spawning parts that read `shell:AppsFolder`.
pub struct Init(Option<std::sync::mpsc::Receiver<()>>);

impl Init {
    pub fn wait(self) {
        if let Some(rx) = self.0
            && rx.recv_timeout(OWNER_WAIT).is_err()
        {
            log::line("app list: slow to start, new apps may not be listed");
        }
    }
}

/// Starts the thread that owns the list so its COM creation overlaps earlier startup work. Wait
/// on the returned handle before anything else in the process reads the list: the first reader's
/// thread receives the folders' change messages and must keep a message loop for the process.
pub fn start() -> Init {
    let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
    let spawned = std::thread::Builder::new().name("app-list".into()).spawn(move || {
        // SAFETY: COM for this thread, which lives as long as the process.
        let created = unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            CoCreateInstance::<_, IUnknown>(&CLSID_START_MENU_CACHE, None, CLSCTX_INPROC_SERVER)
        }
        .and_then(|cache| cache.cast::<IStartMenuItemsCache>());
        let _ = tx.send(());
        let cache = match created {
            Ok(cache) => cache,
            Err(e) => return log::line(&format!("app list: not available, new apps will not be listed: {e}")),
        };
        // SAFETY: the two calls Explorer makes at logon, on the thread that made the object.
        let (registered, refreshed) =
            unsafe { (cache.register_for_notifications(), cache.refresh_cache(LOGON_REFRESH)) };
        log::line(&format!("app list: register {registered:?}, refresh {refreshed:?}"));
        if registered.is_err() {
            log::line("app list: explorust may not keep it up to date, new apps will not be listed: install explorust again as administrator");
        }
        let mut msg = MSG::default();
        // SAFETY: a plain message loop; Windows' cache has its window on this thread.
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            unsafe { DispatchMessageW(&msg) };
        }
    });
    match spawned {
        Ok(_) => Init(Some(rx)),
        Err(e) => {
            log::line(&format!("app list: thread not started: {e}"));
            Init(None)
        }
    }
}
