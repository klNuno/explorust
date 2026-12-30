//! `app:<route>,<path>` of files-test: a program the user clicks in, which then opens a folder.
//! The click matters: it gives the program the foreground, which a script never has, and what it
//! starts inherits the right to come in front. The line says how long the call held the program
//! and which window ended up in front, and when.

use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{SHELLEXECUTEINFOW, SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{HSTRING, PCWSTR, w};

const TITLE: PCWSTR = w!("files-test app");
/// Longer than the wait of `SHOpenFolderAndSelectItems` when no window answers it.
const LIMIT: Duration = Duration::from_secs(40);

static ASKED: Mutex<Option<(String, String)>> = Mutex::new(None);
static STARTED: Mutex<Option<Instant>> = Mutex::new(None);
static RETURNED: Mutex<Option<String>> = Mutex::new(None);

pub fn run(argument: &str) -> String {
    let Some((route, path)) = argument.split_once(',') else { return "app:<route>,<path>".into() };
    *ASKED.lock().unwrap() = Some((route.into(), path.into()));
    *STARTED.lock().unwrap() = None;
    *RETURNED.lock().unwrap() = None;
    let before = folder_windows();
    let Some(hwnd) = create() else { return "no window".into() };
    click(hwnd);
    let begun = Instant::now();
    let (mut shown, mut front) = (None, None);
    loop {
        pump();
        let started = *STARTED.lock().unwrap();
        let Some(started) = started else {
            if begun.elapsed() > Duration::from_secs(3) {
                break;
            }
            continue;
        };
        let new: Vec<HWND> = folder_windows().into_iter().filter(|h| !before.contains(h)).collect();
        if shown.is_none() && let Some(&h) = new.first() {
            shown = Some(format!("{} at {} ms", describe(h), started.elapsed().as_millis()));
        }
        let now = unsafe { GetForegroundWindow() };
        if front.is_none() && now != hwnd && class(now) != "" && folder_windows().contains(&now) {
            front = Some(format!("{} at {} ms", describe(now), started.elapsed().as_millis()));
        }
        let returned = RETURNED.lock().unwrap().is_some();
        let settled = started.elapsed() > Duration::from_secs(5) || front.is_some();
        if (returned && settled) || started.elapsed() > LIMIT {
            break;
        }
    }
    let new = folder_windows().into_iter().filter(|h| !before.contains(h)).count();
    let last = unsafe { GetForegroundWindow() };
    let line = format!(
        "clicked {}; call {}; shown {}; in front {}; {new} new; foreground now {} iconic={}",
        STARTED.lock().unwrap().is_some(),
        RETURNED.lock().unwrap().clone().unwrap_or_else(|| "still waiting".into()),
        shown.unwrap_or_else(|| "never".into()),
        front.unwrap_or_else(|| "never".into()),
        describe(last),
        unsafe { IsIconic(last) }.as_bool(),
    );
    let _ = unsafe { DestroyWindow(hwnd) };
    line
}

fn open(route: &str, path: &str) -> String {
    let name = HSTRING::from(path);
    match route {
        "exec" => {
            let mut info = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                lpFile: PCWSTR(name.as_ptr()),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            format!("{:?}", unsafe { ShellExecuteExW(&mut info) })
        }
        "select" => unsafe {
            let mut item = std::ptr::null_mut();
            if let Err(error) = SHParseDisplayName(&name, None, &mut item, 0, None) {
                return format!("parse: {error}");
            }
            let done = SHOpenFolderAndSelectItems(item, None, 0);
            CoTaskMemFree(Some(item as *const _));
            format!("{done:?}")
        },
        "explorer" => format!("{:?}", std::process::Command::new("explorer.exe").arg(path).spawn().map(|_| ())),
        "explorer-select" => {
            use std::os::windows::process::CommandExt;
            let line = format!("/select,\"{path}\"");
            format!("{:?}", std::process::Command::new("explorer.exe").raw_arg(line).spawn().map(|_| ()))
        }
        _ => "unknown route".into(),
    }
}

fn create() -> Option<HWND> {
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        let class = w!("explorust.FilesTestApp");
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST, class, TITLE, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 40, 40, 360, 200, None, None, Some(module.into()), None,
        )
        .ok()?;
        pump();
        Some(hwnd)
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_LBUTTONUP {
        // The app stops being topmost, or no folder window could show over it.
        let _ = unsafe { SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        let asked = ASKED.lock().unwrap().take();
        if let Some((route, path)) = asked {
            *STARTED.lock().unwrap() = Some(Instant::now());
            std::thread::spawn(move || {
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                let from = Instant::now();
                let result = open(&route, &path);
                *RETURNED.lock().unwrap() = Some(format!("{result} in {} ms", from.elapsed().as_millis()));
            });
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn click(hwnd: HWND) {
    let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    let _ = unsafe { SetCursorPos(200, 150) };
    for flags in [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP] {
        let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, ..Default::default() } } };
        unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn pump() {
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    std::thread::sleep(Duration::from_millis(5));
}

fn class(hwnd: HWND) -> String {
    let mut name = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut name) } as usize;
    String::from_utf16_lossy(&name[..n])
}

fn describe(hwnd: HWND) -> String {
    let mut text = [0u16; 128];
    let n = unsafe { GetWindowTextW(hwnd, &mut text) } as usize;
    format!("{} {:?}", class(hwnd), String::from_utf16_lossy(&text[..n]))
}

/// The folder windows on screen, ours and Explorer's, the front one first.
fn folder_windows() -> Vec<HWND> {
    unsafe extern "system" fn one(hwnd: HWND, data: LPARAM) -> windows_core::BOOL {
        let list = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
        if unsafe { IsWindowVisible(hwnd) }.as_bool() && matches!(class(hwnd).as_str(), "explorust.FilesWindow" | "CabinetWClass") {
            list.push(hwnd);
        }
        true.into()
    }
    let mut list = Vec::new();
    let _ = unsafe { EnumWindows(Some(one), LPARAM(&raw mut list as isize)) };
    list
}
