//! Waits for the persistent pin change caused by a native AppsFolder action.

use shelldata::{items, taskband};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HANDLE, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_THREAD_AGNOSTIC,
    RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW,
};
use windows_core::{PCWSTR, w};

struct Key(isize);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: we own this handle and have no pending wait on it.
        let _ = unsafe { RegCloseKey(HKEY(self.0 as _)) };
    }
}

struct Notify {
    key: Key,
    event: OwnedHandle,
}

impl Notify {
    fn open() -> Option<Self> {
        // SAFETY: opens a read-only notification handle and creates an owned, unnamed event.
        unsafe {
            let mut key = HKEY::default();
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband"),
                None,
                KEY_NOTIFY,
                &mut key,
            )
            .ok()
            .ok()?;
            let key = Key(key.0 as isize);
            let event = OwnedHandle::from_raw_handle(
                CreateEventW(None, false, false, PCWSTR::null()).ok()?.0,
            );
            let notify = Self { key, event };
            notify.arm().then_some(notify)
        }
    }

    fn arm(&self) -> bool {
        // SAFETY: both handles remain owned until registration is canceled or signaled.
        unsafe {
            RegNotifyChangeKeyValue(
                HKEY(self.key.0 as _),
                false,
                REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC,
                Some(HANDLE(self.event.as_raw_handle())),
                true,
            )
            .is_ok()
        }
    }

    fn wait(&self, remaining: Duration) -> bool {
        // SAFETY: the event is owned by this watcher for the duration of the wait.
        unsafe {
            WaitForSingleObject(
                HANDLE(self.event.as_raw_handle()),
                remaining.as_millis() as u32,
            ) == WAIT_OBJECT_0
        }
    }
}

pub(super) struct Watch {
    notify: Option<Notify>,
    before: Option<Vec<Vec<u8>>>,
}

impl Watch {
    pub(super) fn arm(pinning: bool) -> Self {
        if pinning && let Some(hwnd) = bus::target(bus::Owner::Taskbar) {
            // SAFETY: the synchronous message carries no pointers. The taskbar reads only Favorites.
            let _ = unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    bus::MSG_TASKBAR_BEFORE_PIN,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    200,
                    None,
                )
            };
        }
        Self {
            notify: Notify::open(),
            before: snapshot(),
        }
    }

    pub(super) fn notify(self) {
        let _ = std::thread::Builder::new()
            .name("start-taskband-change".into())
            .spawn(move || {
                let until = Instant::now() + Duration::from_secs(6);
                loop {
                    if let Some(pins) = snapshot()
                        && Some(&pins) != self.before.as_ref()
                    {
                        if let Some(hwnd) = bus::target(bus::Owner::Taskbar) {
                            // SAFETY: asks our taskbar to reread the native pin list.
                            let _ = unsafe {
                                PostMessageW(
                                    Some(hwnd),
                                    bus::MSG_TASKBAR_PINS_CHANGED,
                                    WPARAM(0),
                                    LPARAM(0),
                                )
                            };
                        }
                        break;
                    }
                    let Some(notify) = &self.notify else { break };
                    let Some(remaining) = until.checked_duration_since(Instant::now()) else {
                        break;
                    };
                    if !notify.wait(remaining) || !notify.arm() {
                        break;
                    }
                }
            });
    }
}

fn snapshot() -> Option<Vec<Vec<u8>>> {
    taskband::pin_snapshot(&items::read_taskband_blob().ok()?)
}
