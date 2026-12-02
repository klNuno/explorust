//! Transport keys for the current media session, the one Windows' media flyout controls
//! (GlobalSystemMediaTransportControlsSessionManager). The WinRT calls are asynchronous and may
//! wait on another process, so they run on a thread of their own, never on the bar's. A stalled
//! session cannot hold that thread: each call is dropped after `CALL_LIMIT`, and the keys waiting
//! meanwhile are bounded and expire (`crate::media_queue`).

use super::log;
use crate::appcommand::Media;
use crate::media_queue::{CALL_LIMIT, Pending, Queue};
use std::sync::mpsc::sync_channel;
use std::sync::{Condvar, Mutex};
use std::time::Instant;
use windows::Media::Control::{GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows_future::IAsyncOperation;

struct Worker {
    queue: Queue<Media>,
    started: bool,
}

static WORKER: Mutex<Worker> = Mutex::new(Worker { queue: Queue::new(), started: false });
static WAKE: Condvar = Condvar::new();

/// Hands the key to the media thread, started on the first key. Called on the bar's thread: it
/// only pushes under the lock, the media thread logs what the queue dropped.
pub fn send(key: Media) {
    let failed = {
        let mut w = WORKER.lock().unwrap_or_else(|e| e.into_inner());
        w.queue.push(Instant::now(), key);
        let mut failed = None;
        if !w.started {
            match std::thread::Builder::new().name("media-keys".into()).spawn(run) {
                Ok(_) => w.started = true,
                Err(e) => failed = Some(e),
            }
        }
        failed
    };
    WAKE.notify_one();
    if let Some(e) = failed {
        log::line(&format!("media keys thread: {e}"));
    }
}

/// The next fresh key, waiting for one; drops are logged once the lock is released.
fn next() -> Pending<Media> {
    loop {
        let popped = {
            let mut w = WORKER.lock().unwrap_or_else(|e| e.into_inner());
            while w.queue.is_empty() {
                w = WAKE.wait(w).unwrap_or_else(|e| e.into_inner());
            }
            w.queue.pop(Instant::now())
        };
        if popped.expired > 0 || popped.overflowed > 0 {
            log::line(&format!("media keys: dropped {} expired and {} over the queue limit", popped.expired, popped.overflowed));
        }
        if let Some(key) = popped.key {
            return key;
        }
    }
}

fn run() {
    // SAFETY: the WinRT calls below run in this thread's MTA.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut manager = None;
    loop {
        let pending = next();
        let key = pending.item;
        if manager.is_none() {
            manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .and_then(|op| bounded(op))
                .inspect_err(|e| log::line(&format!("media key {key:?}: no session manager: {e}")))
                .ok();
        }
        let Some(manager) = &manager else { continue };
        let Ok(session) = manager.GetCurrentSession() else {
            log::line(&format!("media key {key:?}: no current session"));
            continue;
        };
        // The manager request or the session lookup can take up to the call limit: a key that
        // aged past its limit meanwhile would act on whatever plays now.
        if !pending.fresh(Instant::now()) {
            log::line(&format!("media key {key:?}: expired before the call, dropped"));
            continue;
        }
        press(&session, key);
    }
}

/// Waits for `op` at most `CALL_LIMIT`, then cancels it and gives up.
fn bounded<T: windows_core::RuntimeType + Send + 'static>(op: IAsyncOperation<T>) -> windows_core::Result<T> {
    let (tx, rx) = sync_channel(1);
    op.when(move |r| {
        let _ = tx.send(r);
    })?;
    match rx.recv_timeout(CALL_LIMIT) {
        Ok(r) => r,
        Err(_) => {
            let _ = op.Cancel();
            Err(windows_core::Error::new(windows_core::HRESULT(0x8007_05B4u32 as i32), "no answer within 2 s, dropped"))
        }
    }
}

fn press(session: &GlobalSystemMediaTransportControlsSession, key: Media) {
    let app = session.SourceAppUserModelId().map(|s| s.to_string()).unwrap_or_default();
    match call(session, key) {
        Ok(done) => log::line(&format!("media key {key:?} to {app}: {done}")),
        Err(e) => log::line(&format!("media key {key:?} to {app}: {e}")),
    }
}

fn call(session: &GlobalSystemMediaTransportControlsSession, key: Media) -> windows_core::Result<bool> {
    bounded(match key {
        Media::PlayPause => session.TryTogglePlayPauseAsync()?,
        Media::Play => session.TryPlayAsync()?,
        Media::Pause => session.TryPauseAsync()?,
        Media::Next => session.TrySkipNextAsync()?,
        Media::Previous => session.TrySkipPreviousAsync()?,
        Media::Stop => session.TryStopAsync()?,
    })
}
