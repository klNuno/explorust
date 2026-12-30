//! The rehearsal of the way out with the guard, which owns both events: it confirms one press of
//! Ctrl+Alt+Shift+F12 instead of leaving, while the first event is set, this window is in front and
//! less than a minute has passed. A guard without these events has no rehearsal.

use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, OpenEventW, ResetEvent, SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForMultipleObjects,
};

/// Shorter than the guard's minute: the page never invites to press what would leave.
pub(super) const ROOM: Duration = Duration::from_secs(50);
/// The guard looks at its event twice a second: taken back and set again within this, it still counts
/// its minute from the first time.
pub(super) const UNSEEN: Duration = Duration::from_secs(1);

struct Events {
    asked: HANDLE,
    heard: HANDLE,
    stop: HANDLE,
}

// SAFETY: event handles, which any thread may use; closed once, by the last owner.
unsafe impl Send for Events {}
// SAFETY: as above.
unsafe impl Sync for Events {}

impl Drop for Events {
    fn drop(&mut self) {
        for handle in [self.asked, self.heard, self.stop] {
            // SAFETY: a handle this struct owns, or an empty one, which fails.
            let _ = unsafe { CloseHandle(handle) };
        }
    }
}

/// The guard listens as long as this lives, for the `room` it was given at most.
pub(super) struct Practice {
    events: Arc<Events>,
    heard: Arc<AtomicBool>,
}

impl Practice {
    /// None when this guard has no rehearsal. [`WM_PRACTICE`] tells `hwnd` that it is over.
    pub(super) fn open(hwnd: HWND, room: Duration) -> Option<Self> {
        let open = |name: PCWSTR| {
            // SAFETY: a plain open by name; the event belongs to the guard.
            unsafe { OpenEventW(EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE, false, name) }.ok()
        };
        let mut events = Events { asked: open(w!(r"Local\explorust-practice"))?, heard: HANDLE::default(), stop: HANDLE::default() };
        events.heard = open(w!(r"Local\explorust-practice-heard"))?;
        // SAFETY: a nameless event of our own.
        events.stop = unsafe { CreateEventW(None, true, false, None) }.ok()?;
        let events = Arc::new(events);
        let heard = Arc::new(AtomicBool::new(false));
        let (theirs, answer, to) = (events.clone(), heard.clone(), hwnd.0 as isize);
        // SAFETY: handles held by `events`. The old answer goes before the new question.
        unsafe {
            ResetEvent(events.heard).ok()?;
            std::thread::Builder::new()
                .name("settings-practice".into())
                .spawn(move || {
                    let end = WaitForMultipleObjects(&[theirs.heard, theirs.stop], false, room.as_millis() as u32);
                    if end.0 == WAIT_OBJECT_0.0 + 1 {
                        return;
                    }
                    if end == WAIT_OBJECT_0 {
                        answer.store(true, Ordering::Release);
                    } else {
                        let _ = ResetEvent(theirs.asked);
                    }
                    let _ = PostMessageW(Some(HWND(to as _)), WM_PRACTICE, WPARAM(0), LPARAM(0));
                })
                .ok()?;
            SetEvent(events.asked).ok()?;
        }
        Some(Self { events, heard })
    }

    pub(super) fn heard(&self) -> bool {
        self.heard.load(Ordering::Acquire)
    }
}

impl Drop for Practice {
    fn drop(&mut self) {
        // SAFETY: handles held by `events`. Before anything else can be in front, the keys are real.
        unsafe {
            let _ = ResetEvent(self.events.asked);
            let _ = SetEvent(self.events.stop);
        }
    }
}
