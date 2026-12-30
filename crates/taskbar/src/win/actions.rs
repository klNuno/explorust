//! What a button does to windows and apps: activate, minimize, launch through the shell.

use super::{log, winx};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistStream,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};
use windows::core::{Interface, PCSTR, PCWSTR, PWSTR, w};
use windows::Win32::UI::Shell::{
    CMF_DEFAULTONLY, CMINVOKECOMMANDINFO, IContextMenu, SEE_MASK_INVOKEIDLIST, SHCreateMemStream, SHELLEXECUTEINFOW, SHGetIDListFromObject,
    ShellExecuteExW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreatePopupMenu, DestroyMenu, FindWindowExW, GMDI_USEDISABLED, GetMenuDefaultItem, GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, IsHungAppWindow, IsIconic, PostMessageW, SC_CLOSE, SC_MINIMIZE, SC_RESTORE,
    SW_SHOWNORMAL, SetForegroundWindow, SwitchToThisWindow, WM_SYSCOMMAND,
};

/// A shortcut, as the bytes of its file. The log gives its size alone.
#[derive(Clone)]
pub struct Shortcut(pub Vec<u8>);

impl std::fmt::Debug for Shortcut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} bytes", self.0.len())
    }
}

/// How to start an app.
#[derive(Clone, Debug)]
pub enum Launch {
    /// A pin's absolute PIDL (AppsFolder item or shortcut).
    Pidl(Vec<u8>),
    /// An AUMID, with the running application's executable as a fallback.
    Aumid { id: String, exe: Option<String> },
    /// An exe path.
    Path(String),
    /// An exe path with its command line.
    Command(String, String),
    Link(Shortcut),
    /// Any of the others, as administrator (Ctrl+Shift+click, Win+Ctrl+Shift+number).
    Elevated(Box<Launch>),
    /// The property sheet of a file or folder.
    Properties(String),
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
            let ok = run_launch(&what, false);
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

unsafe fn run_launch(what: &Launch, admin: bool) -> bool {
    // SAFETY: the shell calls get pointers that live for the call.
    unsafe {
        match what {
            Launch::Pidl(p) => exec_idlist(p.as_ptr() as _, admin),
            Launch::Aumid { id, exe } => match (exec_aumid(id, admin), exe) {
                (Some(ok), _) => ok,
                (None, Some(path)) => winx::open_asking(path, None, admin),
                (None, None) => false,
            },
            Launch::Path(path) => winx::open_asking(path, None, admin),
            Launch::Command(path, arg) => winx::open_asking(path, Some(arg), admin),
            Launch::Link(shortcut) => match run_link(&shortcut.0) {
                Ok(()) => true,
                Err(e) => {
                    log::line(&format!("shortcut of a jump list: {e}"));
                    false
                }
            },
            Launch::Elevated(what) => run_launch(what, true),
            Launch::Properties(path) => winx::properties(path),
        }
    }
}

/// Runs a shortcut by the default command of its own menu.
unsafe fn run_link(bytes: &[u8]) -> windows::core::Result<()> {
    // SAFETY: the objects live on this thread, the menu is destroyed after the command.
    unsafe {
        let link: IContextMenu = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let stream = SHCreateMemStream(Some(bytes)).ok_or_else(windows::core::Error::from_thread)?;
        link.cast::<IPersistStream>()?.Load(&stream)?;
        let menu = CreatePopupMenu()?;
        let ran = link.QueryContextMenu(menu, 0, 1, 0x7fff, CMF_DEFAULTONLY).ok().and_then(|()| {
            let id = GetMenuDefaultItem(menu, 0, GMDI_USEDISABLED);
            let info = CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                lpVerb: PCSTR(id.saturating_sub(1) as usize as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            if id == 0 || id == u32::MAX { Err(windows::core::Error::from_thread()) } else { link.InvokeCommand(&info) }
        });
        let _ = DestroyMenu(menu);
        ran
    }
}

/// None when the applications folder does not know the app: its exe is then opened instead.
unsafe fn exec_aumid(id: &str, admin: bool) -> Option<bool> {
    let item = shelldata::items::apps_folder_item(id)?;
    // SAFETY: the returned PIDL is valid until freed with the COM allocator.
    unsafe {
        let pidl = SHGetIDListFromObject(&item).ok()?;
        let ok = exec_idlist(pidl as _, admin);
        CoTaskMemFree(Some(pidl as _));
        Some(ok)
    }
}

unsafe fn exec_idlist(pidl: *mut core::ffi::c_void, admin: bool) -> bool {
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST,
        lpVerb: if admin { w!("runas") } else { PCWSTR::null() },
        lpIDList: pidl,
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: `pidl` is a valid ITEMIDLIST for the call.
    unsafe { ShellExecuteExW(&mut sei).is_ok() }
}

/// WM_POPUPSYSTEMMENU: a window shows its system menu at the point of the screen in lParam.
const WM_POPUPSYSTEMMENU: u32 = 0x0313;

/// Opens the window's own system menu, as Shift+right click on its button does in Windows.
pub fn system_menu(window: HWND, at: LPARAM) {
    // SAFETY: window calls on a handle; a stale one only fails. The menu closes on a click
    // elsewhere only when its window is the foreground one.
    unsafe {
        let _ = SetForegroundWindow(window);
        let _ = PostMessageW(Some(window), WM_POPUPSYSTEMMENU, WPARAM(0), at);
    }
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
        let attached = fg_thread != 0 && fg_thread != me && !IsHungAppWindow(fg).as_bool() && AttachThreadInput(me, fg_thread, true).as_bool();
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

/// `activate`, else through explorust-keys.exe: over an elevated window the medium explorust may
/// be refused (a UWP frame above all), and that one has UI access. Tells what came of it.
pub fn bring_forward(h: HWND) -> &'static str {
    if activate(h) {
        "foreground"
    } else if bus::post(bus::Command::Activate, h.0 as isize) {
        "not foreground, asked explorust-keys"
    } else {
        "not foreground"
    }
}

/// Minimizes like the window's own button, so Windows asks the shell hook where to animate.
pub fn minimize(h: HWND) {
    // SAFETY: posts a system command to the window.
    let _ = unsafe { PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0)) };
}

/// The process that owns `h`'s content: a UWP frame's hosted CoreWindow, else the window's own.
/// None for a frame whose app cannot be found (ending its host would close other apps' frames).
fn content_pid(h: HWND) -> Option<u32> {
    let mut pid = 0u32;
    let mut class = [0u16; 64];
    // SAFETY: window queries on a handle; a stale one gives 0.
    unsafe {
        let n = GetClassNameW(h, &mut class);
        if String::from_utf16_lossy(&class[..n.max(0) as usize]) == "ApplicationFrameWindow" {
            let core = FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), None).ok()?;
            GetWindowThreadProcessId(core, Some(&mut pid));
        } else {
            GetWindowThreadProcessId(h, Some(&mut pid));
        }
    }
    (pid != 0).then_some(pid)
}

/// The full image path of an open process, None when Windows does not give it.
fn image_path(h: HANDLE) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut n = buf.len() as u32;
    // SAFETY: fills a local buffer of `n` units.
    unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n) }.ok()?;
    Some(String::from_utf16_lossy(&buf[..n as usize]))
}

/// Ends the processes behind a button's windows at once, like Windows' "End task" (Settings >
/// System > For developers), which also stops an app that no longer answers. Never ends this
/// shell, explorer.exe, a UWP frame host or a process unknown by name. A process that also owns
/// a window of another button (`others`) is not ended: this button's windows get a close instead.
pub fn end_task(wins: &[isize], others: &[isize]) {
    // SAFETY: plain process id query.
    let me = unsafe { GetCurrentProcessId() };
    let shared: Vec<u32> = others.iter().filter_map(|h| content_pid(HWND(*h as _))).collect();
    let mut pids = Vec::new();
    for &w in wins {
        let h = HWND(w as _);
        match content_pid(h) {
            Some(pid) if shared.contains(&pid) => {
                log::line(&format!("end task: pid {pid} also owns another button's window, closing {w:#x} instead"));
                // SAFETY: asks the window to close, like its own close button.
                let _ = unsafe { PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
            }
            Some(pid) if pid != me => pids.push(pid),
            Some(_) => {}
            None => log::line(&format!("end task: no app process for window {w:#x}, skipped")),
        }
    }
    pids.sort_unstable();
    pids.dedup();
    for pid in pids {
        // SAFETY: a handle we open, query, use and close here.
        unsafe {
            let h = match OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(h) => h,
                Err(e) => {
                    log::line(&format!("end task: cannot open pid {pid}: {e}"));
                    continue;
                }
            };
            match image_path(h) {
                None => log::line(&format!("end task: pid {pid} has no image path, kept")),
                Some(path) => {
                    let name = path.rsplit('\\').next().unwrap_or("");
                    if ["explorer.exe", "ApplicationFrameHost.exe"].iter().any(|k| name.eq_ignore_ascii_case(k)) {
                        log::line(&format!("end task: kept {path} (pid {pid})"));
                    } else {
                        match TerminateProcess(h, 1) {
                            Ok(()) => log::line(&format!("end task: ended {path} (pid {pid})")),
                            Err(e) => log::line(&format!("end task: {path} (pid {pid}): {e}")),
                        }
                    }
                }
            }
            let _ = CloseHandle(h);
        }
    }
}
