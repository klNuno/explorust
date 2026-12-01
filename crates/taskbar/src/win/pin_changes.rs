//! Serializes the taskbar's pin changes on a COM worker and refreshes the bar after commit.

use super::{log, pin_links, pin_order::PinStore, pin_worker};
use shelldata::{items, pin_identity::{Shortcut, matching_pin}, taskband};
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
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
            if app.as_ref().is_some_and(|app| !items::app_can_pin(app)) {
                return None;
            }
            let shortcut = app.as_ref().and_then(items::pin_shortcut).or_else(|| {
                let target = exe.as_ref().filter(|path| Path::new(path).is_absolute())?.clone();
                Some(Shortcut { target, arguments: String::new() })
            });
            let identities = pidls.iter().filter_map(|pidl| {
                let item = items::resolve_pin(pidl.clone())?;
                Some((pidl.as_slice(), item.pin_identity()))
            });
            let matched = matching_pin(identities, id, shortcut.as_ref());
            if !pin {
                return matched.map_or(Some(()), |pidl| remove(&store, &[pidl]));
            }
            if matched.is_some() {
                return Some(());
            }
            let (pidl, shortcut) = if id.contains('!') {
                app?;
                (items::parse_pidl(&format!(r"shell:AppsFolder\{id}"))?, None)
            } else {
                let target = shortcut.as_ref().map(|link| link.target.as_str());
                let (pidl, shortcut) = pin_links::PendingShortcut::create(app.as_ref(), id, target)?;
                (pidl, Some(shortcut))
            };
            let link = pin_links::resolve_link(&pidl)?;
            store.edit(taskband::Edit::Append { pidl: &pidl, link: &link })?;
            if let Some(shortcut) = shortcut {
                shortcut.keep();
            }
            Some(())
        }
        Request::RemoveButton { pidl, .. } => {
            if pidls.contains(pidl) {
                remove(&store, &[pidl])
            } else {
                Some(())
            }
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
