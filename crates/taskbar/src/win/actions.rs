//! What a button does to windows and apps: activate, minimize, launch through the shell.

use super::{log, winx};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, SHGetIDListFromObject, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, PostMessageW, SC_MINIMIZE, SC_RESTORE,
    SW_SHOWNORMAL, SetForegroundWindow, SwitchToThisWindow, WM_SYSCOMMAND,
};

/// How to start an app.
#[derive(Clone, Debug)]
pub enum Launch {
    /// A pin's absolute PIDL (AppsFolder item or shortcut).
    Pidl(Vec<u8>),
    /// An AUMID, with the running application's executable as a fallback.
    Aumid { id: String, exe: Option<String> },
    /// An exe path.
    Path(String),
    /// An exe path with a fixed command-line argument.
    Command(String, &'static str),
}

pub struct LaunchClick {
    pub slot: usize,
    pub key: String,
}

/// Starts the app on a short-lived STA thread, so a slow shell verb never blocks the bar.
pub fn launch(what: Launch) {
    launch_with_click(what, None);
}

pub fn launch_with_click(what: Launch, click: Option<LaunchClick>) {
    let worker = std::thread::Builder::new().name("taskbar-launch".into()).spawn(move || {
        // SAFETY: the shell calls and COM initialization are confined to this worker.
        let ok = unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let ok = run_launch(&what);
            if com.is_ok() {
                CoUninitialize();
            }
            ok
        };
        let outcome = if ok { "ok" } else { "failed" };
        if let Some(LaunchClick { slot, key }) = click {
            log::line(&format!("click {slot} {key}: Launch {outcome}"));
        } else {
            log::line(&format!("launch {what:?}: {outcome}"));
        }
    });
    if let Err(error) = worker {
        log::line(&format!("could not start launch thread: {error}"));
    }
}

unsafe fn run_launch(what: &Launch) -> bool {
    // SAFETY: the shell calls get pointers that live for the call.
    unsafe {
        match what {
            Launch::Pidl(p) => exec_idlist(p.as_ptr() as _),
            Launch::Aumid { id, exe } => exec_aumid(id)
                || exe.as_deref().is_some_and(|path| winx::open(path, None, None)),
            Launch::Path(path) => winx::open(path, None, None),
            Launch::Command(path, arg) => winx::open(path, None, Some(arg)),
        }
    }
}

unsafe fn exec_aumid(id: &str) -> bool {
    let Some(item) = shelldata::items::apps_folder_item(id) else { return false };
    // SAFETY: the returned PIDL is valid until freed with the COM allocator.
    unsafe {
        let Ok(pidl) = SHGetIDListFromObject(&item) else { return false };
        let ok = exec_idlist(pidl as _);
        CoTaskMemFree(Some(pidl as _));
        ok
    }
}

unsafe fn exec_idlist(pidl: *mut core::ffi::c_void) -> bool {
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI,
        lpIDList: pidl,
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: `pidl` is a valid ITEMIDLIST for the call.
    unsafe { ShellExecuteExW(&mut sei).is_ok() }
}

/// Restores the window when minimized and brings it to the foreground. True when it is in front.
pub fn activate(h: HWND) -> bool {
    // SAFETY: window calls on a handle; a stale one only fails.
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0));
        }
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h {
            return true;
        }
        // Not allowed by the foreground lock (a command from the bus, not a click): join the
        // foreground thread's input state for the call.
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
        if attached {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
        if GetForegroundWindow() != h {
            SwitchToThisWindow(h, true);
        }
        GetForegroundWindow() == h
    }
}

/// Minimizes like the window's own button, so Windows asks the shell hook where to animate.
pub fn minimize(h: HWND) {
    // SAFETY: posts a system command to the window.
    let _ = unsafe { PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0)) };
}
