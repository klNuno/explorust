//! Serializes the taskbar's pin changes on a COM worker and refreshes the bar after commit.

use super::{log, pin_links, pin_order::PinStore, pin_worker};
use shelldata::{items, taskband};
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_PreventPinning;
use windows::Win32::UI::Shell::IShellItem2;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows_core::Interface;

pub(super) enum Request {
    App { id: String, exe: Option<String>, pin: bool },
    RemoveButton { key: String, pidl: Vec<u8> },
}

pub(super) fn start(hwnd: HWND) -> Sender<Request> {
    let (sender, receiver) = mpsc::channel();
    let window = hwnd.0 as isize;
    pin_worker::spawn_sta("taskbar-pin-changes", move || {
        while let Ok(request) = receiver.recv() {
            let (action, id) = match &request {
                Request::App { id, pin: true, .. } => ("pinned", id),
                Request::App { id, pin: false, .. } => ("unpinned", id),
                Request::RemoveButton { key, .. } => ("unpinned", key),
            };
            if apply(&request).is_some() {
                log::line(&format!("Taskband {action} {id}"));
                // SAFETY: this message carries no pointers. A closed window drops the message.
                let _ = unsafe {
                    PostMessageW(Some(HWND(window as _)), bus::MSG_TASKBAR_PINS_CHANGED, WPARAM(0), LPARAM(0))
                };
            } else {
                log::line(&format!("Taskband could not apply pin change ({action} {id})"));
            }
        }
    });
    sender
}

fn apply(request: &Request) -> Option<()> {
    let store = PinStore::open()?;
    let pidls = store.pidls()?;
    match request {
        Request::App { id, exe, pin } => {
            let app: Option<IShellItem2> = items::apps_folder_item(id).and_then(|item| item.cast().ok());
            if let Some(app) = &app {
                // SAFETY: reads a shell item property on this COM apartment.
                if unsafe { app.GetBool(&PKEY_AppUserModel_PreventPinning) }.is_ok_and(|value| value.as_bool()) {
                    return None;
                }
            }
            let target = app.as_ref().and_then(items::link_target)
                .or_else(|| exe.clone().filter(|path| Path::new(path).is_absolute()));
            let matches: Vec<&[u8]> = pidls.iter().filter(|pidl| {
                items::resolve_pin(pidl.to_vec())
                    .is_some_and(|item| item.matches_app(id, target.as_deref()))
            }).map(Vec::as_slice).collect();
            if !pin {
                return remove(&store, &matches);
            }
            if !matches.is_empty() {
                return Some(());
            }
            let (pidl, shortcut) = if id.contains('!') {
                app?;
                (items::parse_pidl(&format!(r"shell:AppsFolder\{id}"))?, None)
            } else {
                let (pidl, shortcut) = pin_links::PendingShortcut::create(app.as_ref(), id, target.as_deref())?;
                (pidl, Some(shortcut))
            };
            let link = pin_links::resolve_link(&pidl)?;
            store.edit(taskband::Edit::Append { pidl: &pidl, link: &link })?;
            if let Some(shortcut) = shortcut {
                shortcut.keep();
            }
            Some(())
        }
        Request::RemoveButton { key, pidl } => {
            let matches: Vec<&[u8]> = pidls.iter().filter(|candidate| {
                *candidate == pidl || items::resolve_taskbar_pin(candidate.to_vec()).is_some_and(|(pin, explorer)| {
                    (explorer && key == crate::task_windows::EXPLORER_KEY) || pin.matches_app(key, None)
                })
            }).map(Vec::as_slice).collect();
            remove(&store, &matches)
        }
    }
}

fn remove(store: &PinStore, pidls: &[&[u8]]) -> Option<()> {
    if pidls.is_empty() {
        return Some(());
    }
    store.edit(taskband::Edit::Remove(pidls))?;
    if let Some(folder) = items::LocalPinFolder::taskbar() {
        cleanup_shortcuts(&folder, pidls);
    }
    Some(())
}

fn cleanup_shortcuts(folder: &items::LocalPinFolder, removed: &[&[u8]]) {
    let Some(live) = items::read_taskband_blob().ok().and_then(|blob| taskband::pin_snapshot(&blob)) else {
        return;
    };
    let paths = |pidl: &[u8]| folder.contains(pidl).then(|| items::local_shortcut(pidl)).flatten();
    let used: Vec<_> = live.iter().filter_map(|pidl| paths(pidl)).collect();
    for shortcut in removed.iter().filter_map(|pidl| paths(pidl)) {
        if !used.iter().any(|other| other.path.eq_ignore_ascii_case(&shortcut.path))
            && let Err(error) = std::fs::remove_file(&shortcut.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::line(&format!("Taskband backing shortcut cleanup failed: {error}"));
        }
    }
}
