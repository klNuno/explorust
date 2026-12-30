//! explorust's icon in the bar that runs in this one's place: registered there like any
//! program's, with the menu of our own bar's. Windows waits for that bar to answer, for seconds
//! when it hangs, so all of it happens on a thread that lives while our bar is aside.

use super::{context, log};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_SELECT, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, GetWindowThreadProcessId,
    KillTimer, MSG, PostMessageW, RegisterClassW, RegisterWindowMessageW, SetTimer, TranslateMessage, WM_APP, WM_CLOSE, WM_CONTEXTMENU,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows_core::{PCWSTR, w};

const CLASS: PCWSTR = w!("explorust.own-icon");
const CALLBACK: u32 = WM_APP + 1;
const NIN_KEYSELECT: u32 = NIN_SELECT + 1;
const RETRY: usize = 1;
const RETRY_MS: u32 = 2_000;
/// Tries after a refusal, each twice as long after the one before: a minute in all. Later, the
/// `TaskbarCreated` of a bar that starts again brings the icon back.
const RETRIES: u32 = 5;

const ADD: u8 = 1;
const MENU: u8 = 2;

struct Icon {
    wanted: AtomicBool,
    window: AtomicIsize,
}

/// The icon that shows, if one does.
static SHOWN: Mutex<Option<Arc<Icon>>> = Mutex::new(None);

thread_local! {
    /// What the window was asked, by messages that may come while a menu is open.
    static ASKED: Cell<u8> = const { Cell::new(0) };
}

/// Puts the icon in the other bar, or takes it away. Never waits for that bar.
pub fn show(on: bool) {
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    if !on {
        if let Some(icon) = shown.take() {
            icon.wanted.store(false, Ordering::SeqCst);
            wake(&icon, WM_NULL);
        }
        return;
    }
    if let Some(icon) = &*shown {
        // The other bar may have started again.
        wake(icon, WM_TIMER);
        return;
    }
    let icon = Arc::new(Icon { wanted: AtomicBool::new(true), window: AtomicIsize::new(0) });
    let own = icon.clone();
    match std::thread::Builder::new().name("own-icon".into()).spawn(move || run(&own)) {
        Ok(_) => *shown = Some(icon),
        Err(e) => log::line(&format!("own icon: no thread: {e}")),
    }
}

/// Before the window exists there is nothing to wake: its thread looks at `wanted` once it does.
fn wake(icon: &Icon, msg: u32) {
    let window = HWND(icon.window.load(Ordering::SeqCst) as _);
    if !window.is_invalid() {
        // SAFETY: posted to our own window; one that is gone only makes it fail.
        let _ = unsafe { PostMessageW(Some(window), msg, WPARAM(RETRY), LPARAM(0)) };
    }
}

fn taskbar_created() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    // SAFETY: registers a message name.
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

fn run(icon: &Icon) {
    // SAFETY: COM, a window and its messages, all on this thread.
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        match create() {
            Ok(window) => {
                icon.window.store(window.0 as isize, Ordering::SeqCst);
                serve(icon, window);
                icon.window.store(0, Ordering::SeqCst);
                let _ = DestroyWindow(window);
            }
            Err(e) => log::line(&format!("own icon: no window: {e}")),
        }
        if com.is_ok() {
            CoUninitialize();
        }
    }
}

unsafe fn create() -> windows_core::Result<HWND> {
    // SAFETY: a class with a literal name and a hidden top-level window, which broadcasts reach.
    unsafe {
        let module = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: module.into(), lpszClassName: CLASS, ..Default::default() });
        CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!("explorust"), WS_POPUP, 0, 0, 0, 0, None, None, Some(module.into()), None)
    }
}

fn serve(icon: &Icon, window: HWND) {
    let mut logo = None;
    let mut tries = 0;
    ASKED.set(ADD);
    while icon.wanted.load(Ordering::SeqCst) {
        let asked = ASKED.take();
        if asked & ADD != 0 {
            // SAFETY: a timer of this thread's window.
            let _ = unsafe { KillTimer(Some(window), RETRY) };
            if add(window, &mut logo) {
                tries = 0;
            } else if tries < RETRIES {
                // SAFETY: as above.
                unsafe { SetTimer(Some(window), RETRY, RETRY_MS << tries, None) };
                tries += 1;
            } else {
                tries = 0;
                log::line("own icon: the other bar does not take it");
            }
        }
        if asked & MENU != 0 {
            let mut at = POINT::default();
            // SAFETY: writes a local.
            let _ = unsafe { GetCursorPos(&mut at) };
            context::show(window, at.x, at.y, context::Kind::Explorust);
            // The clicks of a double click, or the one that closed the menu.
            ASKED.set(ASKED.get() & !MENU);
        }
        if asked != 0 {
            continue;
        }
        let mut msg = MSG::default();
        // SAFETY: this thread's message loop.
        unsafe {
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if logo.is_some() {
        // SAFETY: names the icon by its window and id.
        let gone = unsafe { Shell_NotifyIconW(NIM_DELETE, &data(window, None)) }.as_bool();
        log::line(&format!("own icon: taken away ({gone})"));
    }
}

fn data(window: HWND, logo: Option<&context::Logo>) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 1, ..Default::default() };
    if let Some(logo) = logo {
        let ours = logo.registration(window);
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = CALLBACK;
        data.hIcon.0 = ours.hicon as _;
        for (to, from) in data.szTip.iter_mut().zip(ours.tip.encode_utf16()) {
            *to = from;
        }
    }
    data
}

/// Adds the icon at the scale of now, or brings the one already there up to date.
fn add(window: HWND, kept: &mut Option<context::Logo>) -> bool {
    let mut pid = 0;
    // SAFETY: lookups, then calls with an icon that outlives them.
    unsafe {
        // Windows gives icons to the first taskbar it finds, which may still be ours.
        if let Ok(taskbar) = FindWindowW(w!("Shell_TrayWnd"), None) {
            GetWindowThreadProcessId(taskbar, Some(&mut pid));
        }
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }
        let Some(logo) = context::Logo::new(window) else { return false };
        let data = data(window, Some(&logo));
        let added = Shell_NotifyIconW(NIM_ADD, &data).as_bool();
        let ok = added || Shell_NotifyIconW(NIM_MODIFY, &data).as_bool();
        log::line(&format!("own icon: {} by process {pid}", if added { "added" } else if ok { "updated" } else { "refused" }));
        if ok {
            *kept = Some(logo);
        }
        ok
    }
}

unsafe extern "system" fn proc_(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ask = match msg {
        CALLBACK => match lp.0 as u32 & 0xFFFF {
            WM_LBUTTONUP | WM_RBUTTONUP | WM_CONTEXTMENU | NIN_SELECT | NIN_KEYSELECT => MENU,
            _ => 0,
        },
        WM_TIMER | WM_DPICHANGED | WM_DISPLAYCHANGE => ADD,
        // Only `show` ends it.
        WM_CLOSE => return LRESULT(0),
        m if m == taskbar_created() => ADD,
        // SAFETY: default handling.
        _ => return unsafe { DefWindowProcW(window, msg, wp, lp) },
    };
    if ask != 0 {
        ASKED.set(ASKED.get() | ask);
        // A message that was sent does not make GetMessage return.
        // SAFETY: posted to this very window.
        let _ = unsafe { PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0)) };
    }
    LRESULT(0)
}
