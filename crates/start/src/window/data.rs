//! Refreshes the resident Start catalog without blocking its first frame.

use super::{redraw, with};
use crate::apps::{self, App};
use crate::layout as L;
use crate::recent::{self, Recent};
use crate::recommendations::{Dismissals, RecentKey};
use crate::scene::RecKind;
use crate::{layout::Hit, log, refresh::{self, Refresh}, sources};
use std::cell::RefCell;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub(super) const WM_LOADED: u32 = WM_APP + 1;
pub(super) const WM_APPLY_DATA: u32 = WM_APP + 4;

pub(super) type Snapshot = refresh::Snapshot<(Vec<App>, i32), Vec<Recent>>;

thread_local! {
    static REFRESH: RefCell<Refresh> = RefCell::default();
    static PENDING: RefCell<Option<Snapshot>> = const { RefCell::new(None) };
    static DISMISSED: RefCell<Dismissals> = RefCell::default();
}

pub(super) fn initialize() {
    DISMISSED.with(|list| list.replace(recent::load_dismissals()));
    request();
}

pub(super) fn request() {
    if REFRESH.with(|r| r.borrow_mut().request()) {
        load();
    }
}

pub(super) fn reset() {
    REFRESH.with(|r| r.replace(Refresh::default()));
    PENDING.with(|p| p.take());
    DISMISSED.with(|list| list.replace(Dismissals::default()));
}

pub(super) fn dismiss(file: RecentKey) {
    let mut next = DISMISSED.with(|list| list.borrow().clone());
    next.dismiss(file);
    if let Err(e) = recent::save_dismissals(&next) {
        log::line(&format!("start: recommendation was not removed: {e}"));
        return;
    }
    with(|s| {
        s.recs.retain(|rec| !matches!(&rec.kind, RecKind::File(key) if next.contains(key)));
        if matches!(s.focus, Hit::Rec(_)) {
            s.focus = Hit::None;
        }
        s.hover = Hit::None;
        s.dirty = true;
    });
    DISMISSED.with(|list| list.replace(next));
    log::line("start: removed one recent file from Recommended");
    redraw();
    request();
}

fn load() {
    let Some((target, icon_px)) = with(|s| (s.hwnd.0 as isize, (L::TILE_ICON * s.scale).round() as i32)) else {
        return;
    };
    let dismissed = DISMISSED.with(|list| list.borrow().clone());
    let worker = std::thread::Builder::new().name("start-apps".into()).spawn(move || {
        // SAFETY: COM belongs to the worker; the window receives the boxed snapshot by message.
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let t = Instant::now();
            let apps = com.then(|| apps::load(icon_px)).flatten();
            let apps_ms = t.elapsed().as_millis();
            // With no Recommended section (`L::RECOMMENDED`), no recent file is read for it.
            let recents = if L::RECOMMENDED { recent::load(icon_px, L::REC_COLS * L::REC_ROWS, &dismissed) } else { Vec::new() };
            if let Some(apps) = &apps {
                log::line(&format!(
                    "apps: {} from shell:AppsFolder in {apps_ms} ms ({} with icons), {} recent files",
                    apps.len(),
                    apps.iter().filter(|a| a.icon.is_some()).count(),
                    recents.len(),
                ));
            }
            let data = Box::into_raw(Box::new(Snapshot { apps: apps.map(|apps| (apps, icon_px)), recents }));
            if PostMessageW(Some(HWND(target as _)), WM_LOADED, WPARAM(0), LPARAM(data as isize)).is_err() {
                drop(Box::from_raw(data));
            }
            if com {
                CoUninitialize();
            }
        }
    });
    if let Err(e) = worker {
        log::line(&format!("apps: could not start loader: {e}"));
        REFRESH.with(|r| r.replace(Refresh::default()));
    }
}

pub(super) fn loaded(snapshot: Snapshot) {
    PENDING.with(|p| {
        let mut pending = p.borrow_mut();
        *pending = Some(snapshot.supersede(pending.take()));
    });
    if REFRESH.with(|r| r.borrow_mut().complete()) {
        load();
    }
    apply();
}

pub(super) fn apply_later(hwnd: HWND) {
    if PENDING.with(|p| p.borrow().is_some()) {
        // SAFETY: lets the selected menu action finish with the rows it was offered for.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_APPLY_DATA, WPARAM(0), LPARAM(0)) };
    }
}

pub(super) fn apply() {
    let shown = with(|s| {
        if s.menu_open || s.search_drag {
            return false;
        }
        let Some(snapshot) = PENDING.with(|p| p.take()) else { return false };
        let first = !s.loaded;
        if first {
            s.usage = sources::load_usage();
        }
        if let Some((apps, icon_px)) = snapshot.apps {
            s.set_apps(apps, icon_px);
            if first {
                let (pins, defaults) = apps::load_pins();
                s.pins = if defaults {
                    let pins: Vec<_> = pins.into_iter().filter(|p| s.apps.iter().any(|a| a.aumid.eq_ignore_ascii_case(p))).collect();
                    apps::save_pins(&pins);
                    pins
                } else {
                    pins
                };
                s.loaded = true;
            }
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let mut recents = snapshot.recents;
        DISMISSED.with(|list| {
            let list = list.borrow();
            recents.retain(|file| !list.contains(&file.key));
        });
        if L::RECOMMENDED {
            s.set_recommended(recents, now);
        }
        // A load that began before recommended files were turned off still carries them.
        s.gate_files(recent::tracked());
        if first {
            s.warm();
        }
        s.shown
    });
    if shown == Some(true) {
        redraw();
    }
}
