//! Refreshes the resident Start catalog without blocking its first frame.

use super::{position, redraw, with};
use crate::apps::{self, App};
use crate::{avatar, layout as L, log, refresh::{self, Refresh}, sources};
use shelldata::Image;
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, KillTimer, PostMessageW, SetTimer, WM_APP};

/// The first picture is drawn this long after the logon, before Start is opened.
pub(super) const AHEAD_TIMER: usize = 2;
const AHEAD_MS: u32 = 15_000;

pub(super) const WM_LOADED: u32 = WM_APP + 1;
pub(super) const WM_APPLY_DATA: u32 = WM_APP + 4;

/// Minimum time between automatic catalog reloads triggered by opening Start.
const REFRESH_COOLDOWN: Duration = Duration::from_secs(30);

pub(super) type Snapshot = refresh::Snapshot<(Vec<App>, i32), Image>;

pub(super) struct InitialFiles {
    usage: Vec<(String, u32)>,
    pins: (Vec<String>, bool),
}

pub(super) struct Loaded {
    snapshot: Snapshot,
    initial: Option<InitialFiles>,
}

thread_local! {
    static REFRESH: RefCell<Refresh> = RefCell::default();
    static PENDING: RefCell<Option<Snapshot>> = const { RefCell::new(None) };
    static PENDING_INITIAL: RefCell<Option<InitialFiles>> = const { RefCell::new(None) };
    static LAST_LOAD: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub(super) fn request() {
    if REFRESH.with(|r| r.borrow_mut().request()) {
        load();
    }
}

/// Refreshes the catalog after opening Start only when the last load that found the apps is older than `REFRESH_COOLDOWN`,
/// so rapid re-opens never contend with typing via full shell:AppsFolder enumeration.
pub(super) fn request_if_stale() {
    let stale = LAST_LOAD.get().is_none_or(|t| t.elapsed() >= REFRESH_COOLDOWN);
    if stale {
        request();
    }
}

pub(super) fn reset() {
    REFRESH.with(|r| r.replace(Refresh::default()));
    PENDING.with(|p| p.take());
    PENDING_INITIAL.with(|p| p.take());
    LAST_LOAD.set(None);
}

fn load() {
    let Some((target, scale, need_initial)) = with(|s| (s.hwnd.0 as isize, s.scale, !s.loaded)) else { return };
    let icon_px = (L::TILE_ICON * scale).round() as i32;
    let worker = std::thread::Builder::new().name("start-apps".into()).spawn(move || {
        // SAFETY: COM belongs to the worker; the window receives the boxed payload by message.
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let t = Instant::now();
            let initial = need_initial.then(|| InitialFiles { usage: sources::load_usage(), pins: apps::load_pins() });
            let apps = com.then(|| apps::load(icon_px)).flatten();
            let apps_ms = t.elapsed().as_millis();
            let picture = com.then(|| avatar::load((L::AVATAR * scale).round() as u32)).flatten();
            if let Some(apps) = &apps {
                log::line(&format!(
                    "apps: {} from shell:AppsFolder in {apps_ms} ms ({} with icons), account picture {}",
                    apps.len(),
                    apps.iter().filter(|a| a.icon.is_some()).count(),
                    if picture.is_some() { "found" } else { "none" },
                ));
            }
            let payload = Loaded { snapshot: Snapshot { apps: apps.map(|apps| (apps, icon_px)), picture }, initial };
            let data = Box::into_raw(Box::new(payload));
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

pub(super) fn loaded(loaded: Loaded) {
    if loaded.snapshot.apps.is_some() {
        LAST_LOAD.set(Some(Instant::now()));
    }
    if let Some(initial) = loaded.initial {
        PENDING_INITIAL.with(|p| {
            let mut slot = p.borrow_mut();
            if slot.is_none() {
                *slot = Some(initial);
            }
        });
    }
    PENDING.with(|p| {
        let mut pending = p.borrow_mut();
        *pending = Some(loaded.snapshot.supersede(pending.take()));
    });
    if REFRESH.with(|r| r.borrow_mut().complete()) {
        load();
    }
    apply();
}

/// Sizes and draws the hidden Start, so that its first opening only shows it. Not when the bar in our
/// taskbar's place answers the Windows key: its picture would stay in memory for nothing.
pub(super) fn draw_ahead() {
    with(|s| {
        let mut r = RECT::default();
        // SAFETY: our own timer and window.
        let sized = unsafe {
            let _ = KillTimer(Some(s.hwnd), AHEAD_TIMER);
            GetClientRect(s.hwnd, &mut r).is_ok() && r.right > 1 && r.bottom > 1
        };
        if !sized || s.shown || s.surface_size != (1, 1) || bus::yielded::wants(bus::yielded::WIN_TAP) {
            return;
        }
        if let Err(e) = s.resize_surface(r.right as u32, r.bottom as u32).and_then(|()| s.draw()) {
            log::line(&format!("start drawn ahead: {e}"));
        }
    });
}

pub(super) fn apply_later(hwnd: HWND) {
    if PENDING.with(|p| p.borrow().is_some()) {
        // SAFETY: lets the picked choice finish with the rows it was offered for.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_APPLY_DATA, WPARAM(0), LPARAM(0)) };
    }
}

pub(super) fn apply() {
    let mut save_default_pins: Option<Vec<String>> = None;
    let shown = with(|s| {
        if s.flyout_open() || s.search_drag {
            return false;
        }
        let Some(snapshot) = PENDING.with(|p| p.take()) else { return false };
        let first = !s.loaded;
        let initial = first.then(|| PENDING_INITIAL.with(|p| p.take())).flatten();
        if let Some(init) = &initial {
            s.usage = init.usage.clone();
        }
        if let Some((apps, icon_px)) = snapshot.apps {
            s.set_apps(apps, icon_px);
            if first {
                let (pins, defaults) = initial.map_or_else(apps::load_pins, |i| i.pins);
                s.pins = if defaults {
                    let pins: Vec<_> = pins.into_iter().filter(|p| s.apps.iter().any(|a| a.aumid.eq_ignore_ascii_case(p))).collect();
                    save_default_pins = Some(pins.clone());
                    pins
                } else {
                    pins
                };
                s.loaded = true;
            }
        }
        s.set_picture(snapshot.picture.as_ref());
        if first {
            s.warm();
            // SAFETY: a timer of our own window, on its thread.
            unsafe { SetTimer(Some(s.hwnd), AHEAD_TIMER, AHEAD_MS, None) };
            if s.shown && s.geometry.rows != L::rows_for(s.pinned().len()) {
                position::queue_rescale(s.hwnd);
            }
        }
        if !s.shown && s.surface_size.0 > 1 && s.surface_size.1 > 1 {
            let _ = s.draw();
        }
        s.shown
    });
    if let Some(pins) = save_default_pins {
        apps::save_pins(pins);
    }
    if shown == Some(true) {
        redraw();
    }
}
