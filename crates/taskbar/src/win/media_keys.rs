//! Transport keys for the current media session, the one Windows' media flyout controls
//! (GlobalSystemMediaTransportControlsSessionManager). The WinRT calls are asynchronous and may
//! wait on another process, so they run on a thread of their own, never on the bar's. A stalled
//! session cannot hold that thread: each call is dropped after `CALL_LIMIT`, and the keys waiting
//! meanwhile are bounded and expire (`crate::media_queue`).

use super::log;
use crate::appcommand::Media;
use crate::media_queue::{CALL_LIMIT, Queue};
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

/// Hands the key to the media thread, started on the first key.
pub fn send(key: Media) {
    let mut w = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(dropped) = w.queue.push(Instant::now(), key) {
        log::line(&format!("media key {dropped:?}: dropped, the media thread is busy"));
    }
    if !w.started {
        match std::thread::Builder::new().name("media-keys".into()).spawn(run) {
            Ok(_) => w.started = true,
            Err(e) => log::line(&format!("media keys thread: {e}")),
        }
    }
    WAKE.notify_one();
}

fn next() -> Media {
    let mut w = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let (key, expired) = w.queue.pop(Instant::now());
        if expired > 0 {
            log::line(&format!("media keys: {expired} expired key(s) dropped"));
        }
        if let Some(key) = key {
            return key;
        }
        w = WAKE.wait(w).unwrap_or_else(|e| e.into_inner());
    }
}

fn run() {
    // SAFETY: the WinRT calls below run in this thread's MTA.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut manager = None;
    loop {
        let key = next();
        if manager.is_none() {
            manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .and_then(|op| bounded(op))
                .inspect_err(|e| log::line(&format!("media key {key:?}: no session manager: {e}")))
                .ok();
        }
        if let Some(manager) = &manager {
            press(manager, key);
        }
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

fn press(manager: &GlobalSystemMediaTransportControlsSessionManager, key: Media) {
    let Ok(session) = manager.GetCurrentSession() else {
        log::line(&format!("media key {key:?}: no current session"));
        return;
    };
    let app = session.SourceAppUserModelId().map(|s| s.to_string()).unwrap_or_default();
    match call(&session, key) {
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
