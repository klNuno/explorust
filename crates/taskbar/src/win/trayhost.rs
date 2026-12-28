//! The tray host on `Shell_TrayWnd`: `Shell_NotifyIcon` calls from WM_COPYDATA (dwData 1), which
//! icons are promoted beside the clock (the user's `NotifyIconSettings`), icon handles turned into
//! images, and user input forwarded to each icon's window with its callback message.

use super::log;
use super::tray_settings::Settings;
use crate::tray_commit::Outcome;
use crate::tray_drop::{self, Drop};
use crate::tray::{self, Change, Event, Icon, Notify, Tray};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, DI_NORMAL, DrawIconEx, FindWindowW, GetWindowThreadProcessId, HICON, IsWindow, IsWindowVisible, PostMessageW,
    RegisterWindowMessageW, SendNotifyMessageW, HWND_BROADCAST,
};
use windows_core::w;

pub struct TrayHost {
    pub tray: Tray,
    settings: Settings,
    logged_raw: bool,
    modify_log: tray::ModifyLog,
    started: std::time::Instant,
}

impl TrayHost {
    pub fn new() -> TrayHost {
        TrayHost {
            tray: Tray::default(),
            settings: Settings::new(),
            logged_raw: false,
            modify_log: tray::ModifyLog::default(),
            started: std::time::Instant::now(),
        }
    }

    pub fn add(&mut self, n: &Notify) -> Change {
        let promoted = self.settings.register(n, exe_of(HWND(n.hwnd as _)).as_deref());
        self.tray.apply(n, promoted)
    }

    /// The promoted icons, left to right.
    pub fn visible(&self) -> Vec<usize> {
        self.sorted(self.tray.visible(), true)
    }

    /// The icons behind the chevron, in the flyout's cell order.
    pub fn overflow(&self) -> Vec<usize> {
        self.sorted(self.tray.overflow(), false)
    }

    fn sorted(&self, mut icons: Vec<usize>, promoted: bool) -> Vec<usize> {
        icons.sort_by_cached_key(|i| self.settings.order(&self.tray.icons[*i], promoted));
        icons
    }

    /// Drops icon `from` at `to`: reorders the bar or the flyout, and promotes or demotes it when
    /// it changes area, in the user's `NotifyIconSettings` like Explorer. The orders and the
    /// promotion are stored together (`tray_commit`): a drop that could not be stored is undone
    /// and the error returned; the icon's promotion here always follows the registry.
    pub fn relocate(&mut self, from: usize, to: Drop) -> Result<(), String> {
        let (visible, overflow) = (self.visible(), self.overflow());
        let (visible, overflow, promoted) = tray_drop::apply(&visible, &overflow, from, to);
        let icon = self.tray.icons[from].clone();
        match self.settings.save_drop(&self.tray.icons, &visible, &overflow, &icon, promoted) {
            Outcome::Saved => {
                if let Some(value) = promoted {
                    self.tray.icons[from].promoted = value;
                }
                log::line(&format!("tray icon {:#x}/{} moved to {:?} slot {} (promoted {promoted:?})", icon.hwnd, icon.uid, to.area, to.slot));
                Ok(())
            }
            Outcome::Undone(e) | Outcome::Pending(e) => Err(e),
        }
    }

    /// One `Shell_NotifyIcon` payload: (the call's result for the sender, redraw).
    pub fn on_copydata(&mut self, data: &[u8]) -> (bool, bool) {
        if !self.logged_raw {
            self.logged_raw = true;
            let hex = |r: std::ops::Range<usize>| data.get(r).map(|b| b.iter().map(|x| format!("{x:02x}")).collect::<String>()).unwrap_or_default();
            log::line(&format!("tray payload {} bytes: head {} at 808 {} at 940 {}", data.len(), hex(0..36), hex(808..816), hex(940..968)));
        }
        let Some(n) = tray::parse(data) else {
            log::line(&format!("tray: unreadable payload of {} bytes", data.len()));
            return (false, false);
        };
        let change = if n.msg == tray::NIM_ADD && self.tray.find(&n).is_none() {
            self.add(&n)
        } else {
            self.tray.apply(&n, false)
        };
        let promoted = match change {
            Change::Added(i) | Change::Modified(i) | Change::Done(i) => self.tray.icons[i].promoted,
            _ => false,
        };
        if change == Change::Removed {
            self.settings.retain(&self.tray.icons);
        }
        if let Some(skipped) = self.modify_log.admit(&n, change, self.started.elapsed().as_millis() as u64) {
            log_call(&n, change, promoted, data.len(), skipped);
        }
        if n.flags & tray::NIF_INFO != 0 && !(n.info.is_empty() && n.info_title.is_empty()) {
            log::line(&format!(
                "balloon {:#x}/{} {}: [{}] {}",
                n.hwnd, n.uid, tray::balloon_kind(n.info_flags), n.info_title, n.info
            ));
        }
        (change != Change::Failed, matches!(change, Change::Added(_) | Change::Modified(_) | Change::Removed))
    }

    /// Forgets every icon.
    pub fn clear(&mut self) {
        self.tray.icons.clear();
        self.settings.retain(&[]);
    }

    /// Drops icons whose window died without NIM_DELETE; true when one went.
    pub fn prune(&mut self) -> bool {
        // SAFETY: IsWindow only checks a handle.
        let alive = |h: isize| unsafe { IsWindow(Some(HWND(h as _))) }.as_bool();
        self.modify_log.retain(alive);
        let removed = self.tray.retain(alive);
        if removed {
            self.settings.retain(&self.tray.icons);
        }
        removed
    }
}

fn log_call(n: &Notify, change: Change, promoted: bool, len: usize, skipped: u32) {
    let name = match n.msg {
        tray::NIM_ADD => "ADD",
        tray::NIM_MODIFY => "MODIFY",
        tray::NIM_DELETE => "DELETE",
        tray::NIM_SETFOCUS => "SETFOCUS",
        tray::NIM_SETVERSION => "SETVERSION",
        _ => "?",
    };
    let exe = exe_of(HWND(n.hwnd as _)).map(|e| file_name(&e)).unwrap_or_default();
    log::line(&format!(
        "tray {name} {exe} hwnd {:#x} uid {} flags {:#x} cb {:#x} icon {:#x} v{} layout {}/{len} tip [{}] promoted {promoted}: {change:?}{}",
        n.hwnd, n.uid, n.flags, n.callback, n.hicon, n.version, n.layout, n.tip,
        if skipped > 0 { format!(" ({skipped} modify calls not logged)") } else { String::new() }
    ));
}

fn exe_of(h: HWND) -> Option<String> {
    let mut pid = 0u32;
    // SAFETY: reads the owner process id of a window.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    (pid != 0).then(|| shelldata::items::process_path(pid)).flatten()
}

fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase()
}

/// Posts the callback messages of `ev` to the icon's window; a click first lets its process take
/// the foreground, as explorer does, so its menu or window can come up.
pub fn forward(icon: &Icon, ev: Event, x: i32, y: i32) {
    if icon.callback == 0 {
        return;
    }
    let h = HWND(icon.hwnd as _);
    if matches!(ev, Event::LeftUp | Event::RightUp | Event::LeftDouble | Event::Key | Event::Menu | Event::MiddleUp) {
        let mut pid = 0u32;
        // SAFETY: plain calls on a window handle; a stale one only fails.
        unsafe {
            GetWindowThreadProcessId(h, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
        }
    }
    let msgs = tray::messages(icon, ev, x, y);
    for (wp, lp) in &msgs {
        // SAFETY: posting to the icon's window.
        let _ = unsafe { PostMessageW(Some(h), icon.callback, WPARAM(*wp), LPARAM(*lp)) };
    }
    if !matches!(ev, Event::Move) {
        let names: Vec<String> = msgs.iter().map(|(_, lp)| format!("{:#x}", if icon.version >= 4 { lp & 0xffff } else { *lp })).collect();
        log::line(&format!("tray input {ev:?} -> {:#x}/{} v{} cb {:#x}: {}", icon.hwnd, icon.uid, icon.version, icon.callback, names.join(" ")));
    }
}

/// How long the desktop part gets to show its window before apps are told of the taskbar.
const DESKTOP_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Tells running apps the tray exists, so they add their icons again. Wallpaper apps look for
/// `Progman` on that same message, once: it goes out when the desktop part has made it.
pub fn broadcast_created() {
    let send = || {
        let start = std::time::Instant::now();
        // SAFETY: window lookups, then a registered message broadcast without waiting.
        unsafe {
            let shown = || FindWindowW(w!("Progman"), None).is_ok_and(|desktop| IsWindowVisible(desktop).as_bool());
            while !shown() && start.elapsed() < DESKTOP_WAIT {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let m = RegisterWindowMessageW(w!("TaskbarCreated"));
            let ok = SendNotifyMessageW(HWND_BROADCAST, m, WPARAM(0), LPARAM(0)).is_ok();
            log::line(&format!("TaskbarCreated {m:#x} broadcast: {ok} ({} ms for the desktop)", start.elapsed().as_millis()));
        }
    };
    if let Err(e) = std::thread::Builder::new().name("taskbar-created".into()).spawn(send) {
        log::line(&format!("TaskbarCreated not broadcast: {e}"));
    }
}

/// An icon handle (from any process of the session) drawn at `px` into straight-alpha BGRA.
pub fn icon_image(hicon: isize, px: i32) -> Option<shelldata::Image> {
    if hicon == 0 {
        return None;
    }
    let draw = |flags| -> Option<Vec<u8>> {
        // SAFETY: a DIB section we create, draw into and free on every path.
        unsafe {
            let mut info = BITMAPINFO::default();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: px,
                biHeight: -px,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bmp.into());
            let ok = DrawIconEx(dc, 0, 0, HICON(hicon as _), px, px, 0, None, flags).is_ok();
            let out = ok.then(|| std::slice::from_raw_parts(bits as *const u8, (px * px * 4) as usize).to_vec());
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            out
        }
    };
    let mut bgra = draw(DI_NORMAL)?;
    if bgra.chunks_exact(4).all(|p| p[3] == 0) {
        // An icon without alpha: opaque wherever it drew something (its mask is applied by GDI).
        let mask = draw(windows::Win32::UI::WindowsAndMessaging::DI_MASK)?;
        for (p, m) in bgra.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
            p[3] = if m[0] == 0 { 255 } else { 0 };
        }
    } else {
        for p in bgra.chunks_exact_mut(4) {
            let a = p[3] as u32;
            if a > 0 && a < 255 {
                for c in &mut p[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
    }
    Some(shelldata::Image { width: px as u32, height: px as u32, bgra })
}
