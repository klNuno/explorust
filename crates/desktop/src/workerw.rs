//! The raised desktop of Windows 11 24H2 and later, for Wallpaper Engine and Lively.
//!
//! Microsoft's description (quoted in Lively's `WinDesktopCore.cs`): "the top-level Progman window
//! is now created with WS_EX_NOREDIRECTIONBITMAP (so there is no GDI content for that window at
//! all) and the shell DefView child window is a WS_EX_LAYERED child window. When the desktop is
//! raised, we create a child WorkerW window that is z-ordered under the DefView that will render
//! the wallpaper. The DefView window will draw mostly transparent with just the icons and text."
//! An app raises it by sending 0x052C to Progman, then finds the WorkerW with
//! `FindWindowEx(progman, 0, "WorkerW")` and puts its window between the DefView and the WorkerW
//! (Lively's default) or inside the WorkerW.
//!
//! Tree, before and after 0x052C:
//! `Progman "Program Manager"` (WS_EX_NOREDIRECTIONBITMAP) > `SHELLDLL_DefView` (WS_EX_LAYERED) >
//! `SysListView32 "FolderView"`; then `Progman` > [`SHELLDLL_DefView`, `WorkerW`], the WorkerW
//! last (bottom) child.
//!
//! Here the DefView is opaque (alpha 255, the list view paints the wallpaper as its background)
//! until the desktop is raised; then the WorkerW paints the wallpaper. With icons shown the
//! DefView is color-keyed (the list view background is `KEY`). With icons hidden the list view
//! cannot paint that key, so the whole DefView is transparent. WorkerW forwards mouse messages
//! that pass through the view. A wallpaper child retains its own input and the desktop also gets
//! a right-click on blank background over that child.

use crate::view_layer::{attributes, holds, keep_layered, view_layer};
use crate::{log, progman, screen};
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetClipBox, InvalidateRect, MapWindowPoints, PAINTSTRUCT, HDC};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::{GetVersionExW, OSVERSIONINFOW};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, GWL_EXSTYLE, GWL_STYLE,
    GetClientRect, GetWindowLongPtrW, HWND_BOTTOM, IDC_ARROW, LWA_ALPHA, LoadCursorW,
    RegisterClassExW, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SendMessageW, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, WINDOWPOS, WM_ERASEBKGND,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT, WM_PRINTCLIENT, WM_RBUTTONDBLCLK,
    GetLayeredWindowAttributes, LAYERED_WINDOW_ATTRIBUTES_FLAGS, STYLESTRUCT, SetTimer, WM_STYLECHANGING, WM_TIMER,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING, WM_XBUTTONDBLCLK,
    WM_XBUTTONDOWN, WM_XBUTTONUP, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_EX_LAYERED, WS_VISIBLE,
};
use windows_core::{PCWSTR, w};

/// Sent to Progman by wallpaper apps (wParam 0xD, lParam 1 for Lively and weebp; 0, 0 for older
/// code): raise the desktop, create the WorkerW if it does not exist.
pub const MSG_RAISE: u32 = 0x052C;

/// The list view background once raised: those pixels of the DefView are transparent.
pub const KEY: COLORREF = COLORREF(0x0001_0101);

const CLASS: PCWSTR = w!("WorkerW");

static PAINTS: AtomicU32 = AtomicU32::new(0);
static RESTORES: AtomicU32 = AtomicU32::new(0);

/// Checks that the view and the WorkerW still carry their layers. A wallpaper app writes them
/// from its own process, which sends no message for layered attributes. Checks stay at 500 ms
/// during a 10 s settle window after raise, style changes, or a restore, then stretch to 1 s: a
/// wallpaper app that rewrites them hides the wallpaper until the next check.
const LAYERS_TIMER: usize = 0x4C59;
const LAYERS_FAST_MS: u32 = 500;
const LAYERS_IDLE_MS: u32 = 1_000;
const LAYERS_SETTLE_TICKS: u32 = 20;

thread_local! {
    static CACHED_LIST: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static LAYER_FAST_TICKS: std::cell::Cell<u32> = const { std::cell::Cell::new(LAYERS_SETTLE_TICKS) };
    static LAYER_PERIOD: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn arm_layers_fast(workerw: HWND) {
    LAYER_FAST_TICKS.set(LAYERS_SETTLE_TICKS);
    if LAYER_PERIOD.get() != LAYERS_FAST_MS {
        // SAFETY: timer on this thread's own WorkerW.
        if unsafe { SetTimer(Some(workerw), LAYERS_TIMER, LAYERS_FAST_MS, None) } != 0 {
            LAYER_PERIOD.set(LAYERS_FAST_MS);
        }
    }
}

/// True when a fullscreen application covers the foreground monitor, so background desktop
/// housekeeping can be skipped until the user leaves fullscreen.
pub(crate) fn fullscreen_in_front() -> bool {
    use windows::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
    };
    // SAFETY: plain Shell query returning the user notification state enum.
    matches!(
        unsafe { SHQueryUserNotificationState() },
        Ok(QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_BUSY)
    )
}

#[path = "wallpaper_input.rs"]
pub mod input;

/// Layered child windows need the Windows 8+ manifest; without it the process sees 6.2 and the
/// classic layout (an opaque Progman with GDI content) is kept.
pub fn supported() -> bool {
    let mut v = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    // SAFETY: `v` has its size set.
    #[allow(deprecated)]
    let ok = unsafe { GetVersionExW(&mut v) }.is_ok();
    ok && (v.dwMajorVersion, v.dwMinorVersion) >= (6, 3)
}

/// Makes the DefView a layered child and follows live icon visibility once raised.
pub fn layer_view(dv: HWND, raised: bool) -> bool {
    let layered = apply_view_layer(dv, raised);
    crate::view_layer::follow(dv, raised);
    if layered && raised
        && let Some(list) = folder_view(dv)
        // SAFETY: the list view and its parent belong to this thread.
        && !unsafe { SetWindowSubclass(list, Some(icon_visibility), 0, dv.0 as usize) }.as_bool()
    {
        log::line("DefView: could not track desktop icon visibility");
    }
    layered
}

fn apply_view_layer(dv: HWND, raised: bool) -> bool {
    // SAFETY: style and layering of the view window this thread created.
    unsafe {
        let ex = GetWindowLongPtrW(dv, GWL_EXSTYLE);
        if ex & WS_EX_LAYERED.0 as isize == 0 {
            SetWindowLongPtrW(dv, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
        }
        let layer = view_layer(raised, folder_view(dv).is_some_and(icons_visible));
        let (color, alpha, flags) = attributes(layer, KEY.0);
        let ok = SetLayeredWindowAttributes(dv, COLORREF(color), alpha, LAYERED_WINDOW_ATTRIBUTES_FLAGS(flags)).is_ok();
        let layered = GetWindowLongPtrW(dv, GWL_EXSTYLE) & WS_EX_LAYERED.0 as isize != 0;
        log::line(&format!("DefView layered {layered} (attributes {ok}), raised {raised}, {layer:?}"));
        layered && ok
    }
}

unsafe extern "system" fn icon_visibility(
    list: HWND, msg: u32, wp: WPARAM, lp: LPARAM, id: usize, data: usize,
) -> LRESULT {
    // SAFETY: WM_WINDOWPOSCHANGED carries a live WINDOWPOS and the subclass owns this list view.
    unsafe {
        if msg == WM_WINDOWPOSCHANGED {
            let flags = (*(lp.0 as *const WINDOWPOS)).flags;
            if flags & (SWP_SHOWWINDOW | SWP_HIDEWINDOW) != Default::default() {
                apply_view_layer(HWND(data as _), true);
            }
        } else if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(list, Some(icon_visibility), id);
        }
        DefSubclassProc(list, msg, wp, lp)
    }
}

/// Creates the WorkerW as the bottom child of Progman, covering its client area.
pub fn create(progman: HWND) -> windows_core::Result<HWND> {
    // SAFETY: registers and creates a child window owned by this thread.
    unsafe {
        let inst = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc_),
            hInstance: inst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let mut rc = Default::default();
        GetClientRect(progman, &mut rc)?;
        let h = CreateWindowExW(
            WS_EX_LAYERED,
            CLASS,
            None,
            // Clip an attached wallpaper's pixels from our static GDI paint. Do not clip siblings:
            // the layered DefView above covers the virtual screen and would clip the entire host.
            WS_CHILD | WS_CLIPCHILDREN | WS_VISIBLE,
            0,
            0,
            rc.right,
            rc.bottom,
            Some(progman),
            None,
            Some(inst.into()),
            None,
        )?;
        if let Err(error) = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA) {
            let _ = DestroyWindow(h);
            return Err(error);
        }
        let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        arm_layers_fast(h);
        Ok(h)
    }
}

/// Repaints the list view from scratch (its icon backgrounds included).
pub fn repaint_list() {
    if let Some(lv) = list_view() {
        // SAFETY: invalidates a window of this thread.
        let _ = unsafe { InvalidateRect(Some(lv), None, true) };
    }
}

fn list_view() -> Option<HWND> {
    folder_view(progman::defview()?)
}

pub fn icons_visible(list: HWND) -> bool {
    // SAFETY: queries the list's own visibility bit, even while Progman is still being shown.
    unsafe { GetWindowLongPtrW(list, GWL_STYLE) & WS_VISIBLE.0 as isize != 0 }
}

pub fn folder_view(dv: HWND) -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{GetParent, IsWindow};
    let cached = CACHED_LIST.get();
    if cached != 0 {
        let hwnd = HWND(cached as *mut _);
        // SAFETY: validates cached child handle belongs to dv before returning it.
        if unsafe { IsWindow(Some(hwnd)).as_bool() && GetParent(hwnd).ok() == Some(dv) } {
            return Some(hwnd);
        }
        CACHED_LIST.set(0);
    }
    // SAFETY: a child lookup in this thread's view window.
    let found = unsafe { FindWindowExW(Some(dv), None, w!("SysListView32"), None) }.ok()?;
    CACHED_LIST.set(found.0 as isize);
    Some(found)
}

fn read_layer(h: HWND) -> Option<(u32, u8, u32)> {
    let (mut key, mut alpha, mut flags) = (COLORREF(0), 0u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
    // SAFETY: reads a window's layered attributes into locals.
    unsafe { GetLayeredWindowAttributes(h, Some(&mut key), Some(&mut alpha), Some(&mut flags)) }
        .ok()
        .map(|_| (key.0, alpha, flags.0))
}

fn restored(what: &str, read: Option<(u32, u8, u32)>) {
    if RESTORES.fetch_add(1, Ordering::Relaxed) < 20 {
        log::line(&format!("{what} layer rewritten by another process ({read:?}): restored"));
    }
}

/// Puts back the layers another process rewrote: the view at its raised layer (Wallpaper Engine
/// leaves it opaque, hiding the wallpaper), the WorkerW layered at alpha 255 (else grey).
/// Returns true if any layer or extended style had to be repaired.
fn keep_layers(workerw: HWND) -> bool {
    let mut repaired = false;
    // SAFETY: style and layer of the WorkerW this thread created.
    unsafe {
        let ex = GetWindowLongPtrW(workerw, GWL_EXSTYLE) as u32;
        if keep_layered(ex) != ex {
            SetWindowLongPtrW(workerw, GWL_EXSTYLE, keep_layered(ex) as isize);
            repaired = true;
        }
        let wanted = attributes(crate::view_layer::ViewLayer::Opaque, 0);
        let read = read_layer(workerw);
        if !holds(wanted, read) {
            let _ = SetLayeredWindowAttributes(workerw, COLORREF(0), 255, LWA_ALPHA);
            let _ = InvalidateRect(Some(workerw), None, true);
            restored("WorkerW", read);
            repaired = true;
        }
    }
    let Some(dv) = progman::defview() else { return repaired };
    let layer = view_layer(true, folder_view(dv).is_some_and(icons_visible));
    let read = read_layer(dv);
    if !holds(attributes(layer, KEY.0), read) {
        apply_view_layer(dv, true);
        restored("DefView", read);
        repaired = true;
    }
    repaired
}

fn paint(hdc: HDC, hwnd: HWND) {
    let mut rc = Default::default();
    // SAFETY: reads this window's client rectangle.
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    progman::paint_wallpaper(hdc, screen::rect(&rc));
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match std::panic::catch_unwind(|| handle(hwnd, msg, wp, lp)) {
        Ok(Some(l)) => l,
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn handle(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_STYLECHANGING if wp.0 as i32 == GWL_EXSTYLE.0 => {
            // SAFETY: for this message lParam points to the STYLESTRUCT being applied.
            let style = unsafe { &mut *(lp.0 as *mut STYLESTRUCT) };
            if keep_layered(style.styleNew) != style.styleNew {
                log::line(&format!("WorkerW: extended style {:#x} kept layered", style.styleNew));
                style.styleNew = keep_layered(style.styleNew);
                arm_layers_fast(hwnd);
            }
            Some(LRESULT(0))
        }
        WM_TIMER if wp.0 == LAYERS_TIMER => {
            if fullscreen_in_front() {
                if LAYER_PERIOD.get() != LAYERS_IDLE_MS {
                    // SAFETY: stretches the timer on this thread's own WorkerW while fullscreen is in front.
                    if unsafe { SetTimer(Some(hwnd), LAYERS_TIMER, LAYERS_IDLE_MS, None) } != 0 {
                        LAYER_PERIOD.set(LAYERS_IDLE_MS);
                    }
                }
                return Some(LRESULT(0));
            }
            if keep_layers(hwnd) {
                arm_layers_fast(hwnd);
            } else {
                let left = LAYER_FAST_TICKS.get().saturating_sub(1);
                LAYER_FAST_TICKS.set(left);
                if left == 0 && LAYER_PERIOD.get() != LAYERS_IDLE_MS {
                    // SAFETY: stretches the timer on this thread's own WorkerW once layers are stable.
                    if unsafe { SetTimer(Some(hwnd), LAYERS_TIMER, LAYERS_IDLE_MS, None) } != 0 {
                        LAYER_PERIOD.set(LAYERS_IDLE_MS);
                    }
                }
            }
            Some(LRESULT(0))
        }
        WM_WINDOWPOSCHANGING => {
            // SAFETY: for this message lParam points to the WINDOWPOS being applied.
            let pos = unsafe { &mut *(lp.0 as *mut WINDOWPOS) };
            if pos.flags & SWP_NOZORDER == Default::default() {
                pos.hwndInsertAfter = HWND_BOTTOM;
            }
            None
        }
        WM_ERASEBKGND | WM_PRINTCLIENT => {
            paint(HDC(wp.0 as _), hwnd);
            Some(LRESULT(1))
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: a paint cycle of this window.
            unsafe {
                let dc = BeginPaint(hwnd, &mut ps);
                let mut clip = Default::default();
                GetClipBox(dc, &mut clip);
                if PAINTS.fetch_add(1, Ordering::Relaxed) < 3 {
                    log::line(&format!("WorkerW paint {:?} clip {:?}", screen::rect(&ps.rcPaint), screen::rect(&clip)));
                }
                progman::paint_wallpaper(dc, screen::rect(&ps.rcPaint));
                let _ = EndPaint(hwnd, &ps);
            }
            Some(LRESULT(0))
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let lv = list_view().filter(|&list| icons_visible(list))?;
            // SAFETY: same-thread message to the list view; wheel points are in screen pixels.
            Some(unsafe { SendMessageW(lv, msg, Some(wp), Some(lp)) })
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP
        | WM_RBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MBUTTONDBLCLK | WM_XBUTTONDOWN | WM_XBUTTONUP
        | WM_XBUTTONDBLCLK => {
            // A click on a transparent pixel of the view: give it back to the list view.
            forward_mouse(hwnd, msg, wp, input::unpack(lp))
        }
        _ => None,
    }
}

fn forward_mouse(from: HWND, msg: u32, wp: WPARAM, pt: POINT) -> Option<LRESULT> {
    let dv = progman::defview()?;
    let list = folder_view(dv);
    let mut pt = [pt];
    let Some(lv) = list.filter(|&list| icons_visible(list)) else {
        if msg == WM_RBUTTONUP {
            // SAFETY: maps the point to screen coordinates for WM_CONTEXTMENU.
            unsafe { MapWindowPoints(Some(from), None, &mut pt) };
            input::background_menu(dv, list, input::pack(pt[0]));
        }
        return Some(LRESULT(0));
    };
    // SAFETY: maps one point to the list view and sends a mouse message to this thread's window.
    unsafe {
        MapWindowPoints(Some(from), Some(lv), &mut pt);
        Some(SendMessageW(lv, msg, Some(wp), Some(input::pack(pt[0]))))
    }
}
