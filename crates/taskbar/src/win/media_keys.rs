//! Transport keys for the current media session, the one Windows' media flyout controls
//! (GlobalSystemMediaTransportControlsSessionManager). The WinRT calls are asynchronous and may
//! wait on another process, so they run on a thread of their own, never on the bar's.

use super::log;
use crate::appcommand::Media;
use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};
use windows::Media::Control::{GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

static WORKER: Mutex<Option<Sender<Media>>> = Mutex::new(None);

/// Hands the key to the media thread, started on the first key.
pub fn send(key: Media) {
    let mut worker = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(tx) = worker.as_ref()
        && tx.send(key).is_ok()
    {
        return;
    }
    let (tx, rx) = channel::<Media>();
    let spawned = std::thread::Builder::new().name("media-keys".into()).spawn(move || {
        // SAFETY: the WinRT calls below run in this thread's MTA.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut manager = None;
        for key in rx {
            if manager.is_none() {
                manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                    .and_then(|op| op.join())
                    .inspect_err(|e| log::line(&format!("media key {key:?}: no session manager: {e}")))
                    .ok();
            }
            if let Some(manager) = &manager {
                press(manager, key);
            }
        }
    });
    match spawned {
        Ok(_) => {
            let _ = tx.send(key);
            *worker = Some(tx);
        }
        Err(e) => log::line(&format!("media keys thread: {e}")),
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
    match key {
        Media::PlayPause => session.TryTogglePlayPauseAsync()?.join(),
        Media::Play => session.TryPlayAsync()?.join(),
        Media::Pause => session.TryPauseAsync()?.join(),
        Media::Next => session.TrySkipNextAsync()?.join(),
        Media::Previous => session.TrySkipPreviousAsync()?.join(),
        Media::Stop => session.TryStopAsync()?.join(),
    }
}
