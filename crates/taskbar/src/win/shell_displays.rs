//! What explorer's taskbar tells Windows' own panels about each display: its bounds, its scale and
//! the part no taskbar covers. The notification center reads it from the
//! `DisplayMonitorInfoCollection` that `WindowsUdk.UI.Shell.DisplayMonitorInfoCollectionServer`
//! serves; without a server it takes the whole display and covers the bar. This module hosts that
//! server, and asks for the notification center on the display whose clock was clicked, through the
//! same shell view coordinator as explorer (`shell_view`).
//! The server is undocumented; its interface ids, its slots and the layout of its structure were
//! read from Microsoft's public symbols for windowsudk.shellcommon.dll and checked live on Windows
//! 11 26300.
//!
//! It lives on a thread of its own, an STA that sleeps on an event and its messages: a thread
//! message would be lost whenever a COM call pumps messages while it waits. Any failure is logged
//! and leaves the panels as they are without it.

use super::{log, tasks};
use super::shell_view::{self, Point, ShellView, Toggled, query, slot};
use crate::appbar::Rect;
use crate::displays;
use std::ffi::c_void;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EDD_GET_DEVICE_INTERFACE_NAME, GetWindowRect, MONITORINFOF_PRIMARY, MSG, MWMO_INPUTAVAILABLE,
    MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
    SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos, TranslateMessage,
};
use windows_core::{BOOL, GUID, HRESULT, HSTRING, IUnknown, PCWSTR};

const SERVER: &str = "WindowsUdk.UI.Shell.DisplayMonitorInfoCollectionServer";
const IID_FACTORY: GUID = GUID::from_u128(0x1F60C91E_A4DF_5C89_947C_7A3A4621933B);
const IID_SERVER: GUID = GUID::from_u128(0xEB03617E_F11C_57C0_AD37_649171215D4C);
const CREATE_INSTANCE: usize = 6;
const ADD_OR_UPDATE_MONITOR: usize = 6;
const REMOVE_MONITOR: usize = 7;

/// The notification center comes to the front, and settles, this soon after it was asked for.
const COMES_IN: Duration = Duration::from_secs(2);

/// `Windows.Foundation.Rect`, in screen pixels here.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl From<Area> for Rect {
    fn from(a: Area) -> Rect {
        Rect { left: a.x as i32, top: a.y as i32, right: (a.x + a.width) as i32, bottom: (a.y + a.height) as i32 }
    }
}

impl From<Rect> for Area {
    fn from(r: Rect) -> Area {
        Area { x: r.left as f32, y: r.top as f32, width: (r.right - r.left) as f32, height: (r.bottom - r.top) as f32 }
    }
}

/// `WindowsUdk.UI.Shell.DisplayMonitorInfoStruct`, 0x70 bytes.
#[repr(C)]
#[derive(Clone, Debug, PartialEq)]
struct Info {
    monitor: u64,
    device: HSTRING,
    pixels_per_view_pixel: f64,
    display: Area,
    work: Area,
    /// What the bar leaves now, what it always leaves, and what it leaves for the bar's own panels:
    /// one value here, an auto-hidden bar being shown whenever a panel is open.
    dynamic_safe: Area,
    static_safe: Area,
    taskbar_safe: Area,
    primary: bool,
}

/// What the bars ask of the thread, and what it must remember.
#[derive(Default)]
struct Asked {
    /// The height of the bar on each display that has one, when it changed.
    bars: Option<Vec<(isize, i32)>>,
    /// The bar whose clock was clicked, and where.
    clicked: Option<(isize, Point)>,
    /// The notification center being opened.
    opening: Option<Opening>,
    /// Its window.
    center: Option<isize>,
    quit: bool,
}

/// When the notification center was asked for, the display it must open on, and its place there.
#[derive(Clone, Copy)]
struct Opening {
    at: Instant,
    display: Rect,
    place: Rect,
}

struct Shared {
    asked: Mutex<Asked>,
    /// Signalled after each change of `asked`.
    wake: HANDLE,
}

// SAFETY: an event handle is valid on every thread; it closes with the last owner.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

impl Shared {
    fn asked(&self) -> MutexGuard<'_, Asked> {
        self.asked.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records a request, then wakes the thread.
    fn ask(&self, change: impl FnOnce(&mut Asked)) {
        change(&mut self.asked());
        // SAFETY: the event lives as long as self.
        if let Err(e) = unsafe { SetEvent(self.wake) } {
            log::line(&format!("shell displays: not woken: {e}"));
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: the last owner closes the event.
        let _ = unsafe { CloseHandle(self.wake) };
    }
}

/// The server's thread. None when it could not start.
pub struct ShellDisplays(Option<Arc<Shared>>);

impl ShellDisplays {
    /// Starts the server's thread, with the height of the bar on each display that has one.
    pub fn start(bars: Vec<(isize, i32)>) -> ShellDisplays {
        let started = || -> Result<Arc<Shared>, String> {
            // SAFETY: an unnamed event that resets itself.
            let wake = unsafe { CreateEventW(None, false, false, None) }.map_err(|e| e.to_string())?;
            let shared = Arc::new(Shared { asked: Mutex::new(Asked { bars: Some(bars), ..Asked::default() }), wake });
            let theirs = shared.clone();
            let thread = std::thread::Builder::new().name("shell-displays".into());
            thread.spawn(move || host(&theirs)).map_err(|e| e.to_string())?;
            Ok(shared)
        };
        ShellDisplays(started().inspect_err(|e| log::line(&format!("shell displays: not started: {e}"))).ok())
    }

    /// Serves the displays again when a bar came, went or changed height.
    pub fn bars(&self, bars: Vec<(isize, i32)>) {
        if let Some(shared) = &self.0 {
            shared.ask(|a| a.bars = Some(bars));
        }
    }

    /// Opens the notification center on the display of `bar`, or closes it. False when the thread
    /// is gone.
    pub fn notifications(&self, bar: HWND, at: RECT) -> bool {
        let point = Point { x: (at.right - 1) as f32, y: at.top as f32 };
        // The thread owns the other reference for as long as it runs.
        let Some(shared) = self.0.as_ref().filter(|s| Arc::strong_count(s) > 1) else { return false };
        shared.ask(|a| a.clicked = Some((bar.0 as isize, point)));
        true
    }

    /// A shell panel came to the front: the notification center that was just asked for, or
    /// another one opened instead.
    pub fn panel_in_front(&self, panel: HWND) {
        let Some(shared) = &self.0 else { return };
        if !shared.asked().opening.is_some_and(|o| o.at.elapsed() < COMES_IN) {
            return;
        }
        if !tasks::is_center(panel) {
            shared.asked().opening = None;
            return;
        }
        shared.asked().center = Some(panel.0 as isize);
        self.panel_moved(panel);
    }

    /// A window moved. The first time it opens after a display change, the notification center
    /// jumps to the primary display right after it showed on the right one: it goes back.
    pub fn panel_moved(&self, panel: HWND) {
        let Some(shared) = &self.0 else { return };
        let opening = {
            let mut asked = shared.asked();
            asked.opening = asked.opening.filter(|o| o.at.elapsed() < COMES_IN);
            asked.opening.filter(|_| asked.center == Some(panel.0 as isize))
        };
        if let Some(opening) = opening {
            put_back(panel, opening);
        }
    }
}

impl Drop for ShellDisplays {
    fn drop(&mut self) {
        // The thread releases the server and ends.
        if let Some(shared) = &self.0 {
            shared.ask(|a| a.quit = true);
        }
    }
}

fn host(shared: &Shared) {
    // SAFETY: COM is released last, after everything that uses it.
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            log::line("shell displays: COM not initialized");
            return;
        }
    }
    let mut served = read(&shared.asked().bars.take().unwrap_or_default());
    let server = Server::new(&served)
        .inspect(|_| log::line(&format!("shell displays: served {}", describe(&served))))
        .inspect_err(|e| log::line(&format!("shell displays: no server: {e}")))
        .ok();
    let center = ShellView::new(shell_view::NOTIFICATION_CENTER)
        .inspect_err(|e| log::line(&format!("shell displays: no notification center view: {e}")))
        .ok();
    loop {
        // One lock at a time: the bars must never wait for a COM call.
        let (bars, clicked) = {
            let mut asked = shared.asked();
            if asked.quit {
                break;
            }
            (asked.bars.take(), asked.clicked.take())
        };
        if let Some(bars) = bars {
            let now = read(&bars);
            if now != served && let Some(server) = &server {
                server.serve(&served, &now);
                log::line(&format!("shell displays: now {}", describe(&now)));
            }
            served = now;
        }
        if let Some((bar, point)) = clicked {
            let bar = HWND(bar as _);
            let opening = opening(bar, &served);
            let closed = shared.asked().center.map(|h| HWND(h as _)).filter(|h| shelldata::items::is_cloaked(*h));
            if let (Some(closed), Some(opening)) = (closed, opening) {
                put_back(closed, opening);
            }
            shared.asked().opening = opening;
            let done = center.as_ref().map(|c| c.toggle(bar, point));
            if matches!(done, Some(Ok(Toggled::Dismissed))) {
                shared.asked().opening = None;
                super::focus_back::dismissed();
            }
            log::line(&format!("shell displays: notification center at {point:?}: {done:?}"));
            if !matches!(done, Some(Ok(_))) {
                bus::post(bus::Command::NotificationCenter, 0);
            }
        }
        wait(shared.wake);
    }
    drop(center);
    drop(server);
    // SAFETY: pairs the CoInitializeEx above.
    unsafe { CoUninitialize() };
}

/// Sleeps until `wake`, handing this apartment its messages meanwhile.
fn wait(wake: HANDLE) {
    // SAFETY: an event that outlives the call, then this thread's own messages.
    unsafe {
        while MsgWaitForMultipleObjectsEx(Some(&[wake]), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE).0 == 1 {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

/// The notification center opening from `bar`. None for a display that is not served.
fn opening(bar: HWND, served: &[Info]) -> Option<Opening> {
    // SAFETY: a plain query.
    let monitor = unsafe { MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST) };
    let info = served.iter().find(|i| i.monitor == monitor.0 as u64)?;
    let display = info.display.into();
    let place = displays::center(display, info.dynamic_safe.height as i32, info.pixels_per_view_pixel);
    Some(Opening { at: Instant::now(), display, place })
}

/// Puts the notification center on the display it opens on when it is elsewhere
/// (`displays::put_back`).
fn put_back(center: HWND, opening: Opening) {
    let mut now = RECT::default();
    // SAFETY: a plain query; a stale handle fails.
    if unsafe { GetWindowRect(center, &mut now) }.is_err() {
        return;
    }
    let Some(to) = displays::put_back(super::appbars::to_rect(now), opening.display, opening.place) else { return };
    let flags = SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    // SAFETY: moves another process's window without waiting for it.
    let moved = unsafe { SetWindowPos(center, None, to.left, to.top, to.right - to.left, to.bottom - to.top, flags) };
    let after = opening.at.elapsed().as_millis();
    log::line(&format!("shell displays: notification center put back from {now:?} to {to:?} after {after} ms: {moved:?}"));
}

fn describe(all: &[Info]) -> String {
    let one = |i: &Info| {
        let (d, s) = (i.display, i.dynamic_safe);
        format!("{:#x} {}x{} at {},{} safe height {} scale {}", i.monitor, d.width, d.height, d.x, d.y, s.height, i.pixels_per_view_pixel)
    };
    all.iter().map(one).collect::<Vec<_>>().join("; ")
}

struct Server(IUnknown);

impl Server {
    fn new(all: &[Info]) -> windows_core::Result<Server> {
        // SAFETY: a WinRT activation, then the factory's CreateInstance(count, structs, out).
        unsafe {
            let factory: IUnknown = RoGetActivationFactory(&HSTRING::from(SERVER))?;
            let factory = query(&factory, &IID_FACTORY)?;
            let create: unsafe extern "system" fn(*mut c_void, u32, *const Info, *mut *mut c_void) -> HRESULT =
                std::mem::transmute(slot(&factory, CREATE_INSTANCE));
            let mut out = std::ptr::null_mut();
            create(windows_core::Interface::as_raw(&factory), all.len() as u32, all.as_ptr(), &mut out).ok()?;
            let made: IUnknown = windows_core::Interface::from_raw(out);
            Ok(Server(query(&made, &IID_SERVER)?))
        }
    }

    /// Tells the readers what changed from `before` to `now`.
    fn serve(&self, before: &[Info], now: &[Info]) {
        let raw = windows_core::Interface::as_raw(&self.0);
        // SAFETY: the server's AddOrUpdateMonitor(struct, by reference in this ABI) and
        // RemoveMonitor(id).
        unsafe {
            let update: unsafe extern "system" fn(*mut c_void, *const Info) -> HRESULT =
                std::mem::transmute(slot(&self.0, ADD_OR_UPDATE_MONITOR));
            let remove: unsafe extern "system" fn(*mut c_void, u64) -> HRESULT =
                std::mem::transmute(slot(&self.0, REMOVE_MONITOR));
            for gone in before.iter().filter(|b| !now.iter().any(|n| n.monitor == b.monitor)) {
                failed("remove", remove(raw, gone.monitor));
            }
            for new in now.iter().filter(|n| !before.contains(n)) {
                failed("update", update(raw, new));
            }
        }
    }
}

fn failed(what: &str, hr: HRESULT) {
    if hr.is_err() {
        log::line(&format!("shell displays: {what} failed: {hr:?}"));
    }
}

/// Every display, with what its bar leaves of it.
fn read(bars: &[(isize, i32)]) -> Vec<Info> {
    let mut found: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback only runs during this call, with the Vec passed here.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut found as isize)) };
    found.into_iter().filter_map(|m| info(m, bars)).collect()
}

unsafe extern "system" fn collect(m: HMONITOR, _: HDC, _: *mut RECT, found: LPARAM) -> BOOL {
    // SAFETY: the Vec from `displays`, alive during the enumeration.
    unsafe { (*(found.0 as *mut Vec<HMONITOR>)).push(m) };
    true.into()
}

fn info(m: HMONITOR, bars: &[(isize, i32)]) -> Option<Info> {
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: the size says it is the extended structure.
    unsafe { GetMonitorInfoW(m, &raw mut mi as *mut MONITORINFO) }.ok().ok()?;
    let mut device = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
    let (mut dpi, mut dpi_y) = (96, 96);
    // SAFETY: reads the monitor behind the adapter's name, and the display's DPI, into locals.
    unsafe {
        let _ = EnumDisplayDevicesW(PCWSTR(mi.szDevice.as_ptr()), 0, &mut device, EDD_GET_DEVICE_INTERFACE_NAME);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
    }
    let id = device.DeviceID;
    let len = id.iter().position(|&c| c == 0).unwrap_or(id.len());
    let display = super::appbars::to_rect(mi.monitorInfo.rcMonitor);
    let bar = bars.iter().find(|(id, _)| *id == m.0 as isize).map_or(0, |(_, h)| *h);
    let safe = displays::work_area(display, Rect { top: display.bottom - bar, ..display }).into();
    Some(Info {
        monitor: m.0 as u64,
        device: HSTRING::from_wide(&id[..len]),
        pixels_per_view_pixel: f64::from(dpi) / 96.0,
        display: display.into(),
        work: super::appbars::to_rect(mi.monitorInfo.rcWork).into(),
        dynamic_safe: safe,
        static_safe: safe,
        taskbar_safe: safe,
        primary: mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}
