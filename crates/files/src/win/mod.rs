//! The Files part on its UI thread: the command window `explorust.files` (bus commands and the
//! `WM_COPYDATA` handover) and the message loop.

mod address;
mod breadcrumb;
mod chrome;
mod clipboard;
mod columns;
mod details;
mod drops;
mod folder_options;
mod frame;
mod gfx;
mod icons;
mod inbox;
pub mod listed;
mod input;
mod log;
mod menus;
mod move_progress;
mod opening;
mod operations;
mod place;
mod search;
mod share;
mod shell;
mod shellwindows;
mod tab;
mod tree;
mod typed_paths;
mod verbs;
mod view_state;
mod views;
mod web_browser;

use crate::handover;
use crate::placement::Placement;
use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex, Weak};
use views::{Destination, Open, Windows};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::HSTRING;

const TIMER_SPARE: usize = 1;
/// The next spare is prepared once the window that took the last one has its content and its
/// opening animation behind it, or this long after the request when it never says so.
const SPARE_DELAY_MS: u32 = 800;
const SPARE_AFTER_CONTENT_MS: u32 = 150;
/// The spare is taken (wParam 0), or a window that was opened has its content (1).
pub(super) const MSG_REARM_SPARE: u32 = WM_APP + 0x135;

thread_local! {
    static VIEWS: RefCell<Option<Arc<Windows>>> = const { RefCell::new(None) };
    static PREWARM_ENABLED: Cell<bool> = const { Cell::new(false) };
}

static RUNNING: Mutex<Weak<Windows>> = Mutex::new(Weak::new());

fn folders_for_restart() -> Vec<String> {
    let windows = RUNNING.lock().unwrap().upgrade();
    windows.map(|windows| windows.folders_for_reload()).unwrap_or_default()
}

pub fn prepare_graphics_restart() -> Vec<String> {
    operations::drain_for_graphics_restart();
    folders_for_restart()
}

pub fn prepare_reload(limit: Duration, graphics_lost: impl FnOnce() -> bool) -> Option<Vec<String>> {
    operations::drain_for_reload(limit, graphics_lost).then(folders_for_restart)
}

pub fn reopen_folders(folders: Vec<String>) {
    let windows = RUNNING.lock().unwrap().upgrade();
    if let Some(windows) = windows {
        for path in folders {
            windows.open(Open { destination: Destination::Path(path, false), placement: Placement::Restored, requested: Instant::now(), queued_ms: 0 });
        }
    }
}

/// Dark menus and controls for the process; the dev exe calls it before `run`, the shell should.
pub fn dark_mode_for_process() {
    shell::dark_process();
}

/// The user's UI language tag, such as `fr-FR`.
pub fn ui_language() -> String {
    let id = unsafe { GetUserDefaultUILanguage() };
    match id & 0x3ff {
        0x0c => "fr-FR".into(),
        _ => "en-US".into(),
    }
}

fn request_open(destination: Destination, requested: Instant, queued_ms: u32) {
    VIEWS.with(|views| {
        if let Some(views) = views.borrow().as_ref() {
            // The monitor is read now: resolving a slow folder must not follow a later focus change.
            views.open(Open { destination, placement: Placement::Center(Some(place::launch_monitor())), requested, queued_ms });
        }
    });
}

unsafe extern "system" fn cmd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            bus::MSG_COMMAND => {
                let t0 = Instant::now();
                let queued = GetTickCount().wrapping_sub(GetMessageTime() as u32);
                match bus::decode(wp, lp) {
                    Some((bus::Command::FilesOpen, arg)) => {
                        if arg != 0 {
                            log::line(&format!("FilesOpen lParam {arg}: no path protocol yet, using the default folder"));
                        }
                        request_open(Destination::Start(shell::start_folder()), t0, queued);
                        let _ = SetTimer(Some(hwnd), TIMER_SPARE, SPARE_DELAY_MS, None);
                    }
                    Some((bus::Command::Shutdown, _)) => {
                        log::line("shutdown");
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_COPYDATA => {
                let t0 = Instant::now();
                let cds = &*(lp.0 as *const COPYDATASTRUCT);
                let select = cds.dwData == handover::MAGIC_SELECT;
                if (cds.dwData != handover::MAGIC && !select) || cds.lpData.is_null() {
                    return LRESULT(0);
                }
                let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                let Some(path) = handover::decode(bytes) else { return LRESULT(0) };
                // Reply first: the sender waits in SendMessage.
                let _ = ReplyMessage(LRESULT(1));
                request_open(Destination::Path(path, select), t0, 0);
                LRESULT(1)
            }
            clipboard::MSG_COMMAND => {
                clipboard::execute(wp.0);
                LRESULT(0)
            }
            MSG_REARM_SPARE => {
                if PREWARM_ENABLED.with(Cell::get) {
                    let delay = if wp.0 == 0 { SPARE_DELAY_MS } else { SPARE_AFTER_CONTENT_MS };
                    let _ = SetTimer(Some(hwnd), TIMER_SPARE, delay, None);
                }
                LRESULT(0)
            }
            WM_TIMER if wp.0 == TIMER_SPARE => {
                let _ = KillTimer(Some(hwnd), TIMER_SPARE);
                VIEWS.with(|views| {
                    if let Some(views) = views.borrow().as_ref() {
                        views.prewarm();
                    }
                });
                LRESULT(0)
            }
            WM_DESTROY => {
                VIEWS.with(|views| {
                    if let Some(windows) = views.borrow_mut().take() { windows.shutdown() }
                });
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

pub fn run_with_initial(initial: Option<&str>) {
    let ole = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
    if let Err(error) = ole {
        log::line(&format!("Files command OLE initialization failed: {error}"));
        return;
    }
    let t0 = Instant::now();
    let cmd = unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        // A direct-path test can run beside the real Files part. Sharing its command class would
        // make the shell's watchdog find this window instead of the one inside explorust.exe.
        let name = if initial.is_some() {
            HSTRING::from("explorust.FilesTestCommands")
        } else {
            HSTRING::from(bus::class_of(bus::Owner::Files))
        };
        let class = WNDCLASSW {
            lpfnWndProc: Some(cmd_proc),
            hInstance: inst.into(),
            lpszClassName: windows_core::PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&class);
        match CreateWindowExW(
            WS_EX_TOOLWINDOW,
            &name,
            &name,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(inst.into()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                log::line(&format!("command window failed: {e}"));
                windows::Win32::System::Ole::OleUninitialize();
                return;
            }
        }
    };
    bus::listen(cmd);
    unsafe {
        let _ = ChangeWindowMessageFilterEx(cmd, WM_COPYDATA, MSGFLT_ALLOW, None);
    }
    let windows = Windows::new(cmd);
    *RUNNING.lock().unwrap() = Arc::downgrade(&windows);
    VIEWS.with(|views| *views.borrow_mut() = Some(windows.clone()));
    PREWARM_ENABLED.with(|enabled| enabled.set(initial.is_none()));
    log::line(&format!("files: listening in {:.1} ms", t0.elapsed().as_secs_f64() * 1000.0));
    if let Some(path) = initial {
        request_open(Destination::Path(path.to_owned(), false), Instant::now(), 0);
    } else {
        windows.prewarm();
    }
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.hwnd.is_invalid() && msg.message == clipboard::MSG_RETIRE {
                clipboard::retire(msg.wParam.0 != 0);
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if IsWindow(Some(cmd)).as_bool() {
            let _ = DestroyWindow(cmd);
        }
    }
    clipboard::release();
    unsafe { windows::Win32::System::Ole::OleUninitialize() };
    log::line("files: stopped");
}
