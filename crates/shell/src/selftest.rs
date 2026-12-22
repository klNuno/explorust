//! The self-test run after a Windows update: open Calculator through the system activation
//! manager and wait until its frame is on screen (visible and not cloaked), then close it. It
//! proves that the host in place, ours or Windows', shows apps before the guard trusts explorust
//! with the session. Settings stands in when Calculator cannot be opened or belongs to the user.

use crate::log;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, TRUE, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess,
};
use windows::Win32::UI::Shell::{AO_NONE, ApplicationActivationManager, IApplicationActivationManager};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};
use windows::core::{BOOL, HSTRING};

/// The app to open, then the one to try when the first gave no window.
const APPS: [(&str, &str); 2] = [
    ("Calculator", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
    ("Settings", "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"),
];
const FRAME_TIMEOUT: Duration = Duration::from_secs(45);
/// An app opened before the immersive shell is up never gets a frame, the next one does. Each
/// attempt waits twice as long as the one before, so a slow start is not cut short every time.
const FIRST_ATTEMPT: Duration = Duration::from_secs(5);

/// The app shown and the milliseconds from the first activation to its frame on screen.
pub fn run() -> Result<(&'static str, u128), String> {
    // SAFETY: this thread is ours; COM stays initialized until it ends.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().map_err(|e| format!("COM: {e}"))?;
    // SAFETY: standard creation of the activation manager.
    let manager: IApplicationActivationManager =
        unsafe { CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER) }
            .map_err(|e| format!("activation manager: {e}"))?;
    let start = Instant::now();
    // SAFETY: a plain query.
    let began = ticks(unsafe { GetSystemTimePreciseAsFileTime() });
    let deadline = start + FRAME_TIMEOUT;
    let mut patience = FIRST_ATTEMPT;
    let mut app = 0;
    loop {
        let (name, id) = APPS[app];
        let open = frames(None);
        // SAFETY: the AUMID and empty arguments are valid strings for the call.
        let opened = unsafe { manager.ActivateApplication(&HSTRING::from(id), &HSTRING::new(), AO_NONE) };
        let activated = opened.is_ok();
        let failure = match opened {
            Ok(pid) => {
                let attempt = (Instant::now() + patience).min(deadline);
                let shown = loop {
                    let shown = frames(Some(pid)).first().copied();
                    if shown.is_some() || Instant::now() >= attempt {
                        break shown;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                };
                // An app the user had open answers with the process it had: that one is theirs.
                let ours = started(pid).is_some_and(|at| at >= began);
                if ours {
                    end(pid);
                } else if let Some(frame) = shown.filter(|frame| !open.contains(frame)) {
                    // SAFETY: posts to the frame this activation brought up.
                    let _ = unsafe { PostMessageW(Some(HWND(frame as _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
                }
                if shown.is_some() {
                    return Ok((name, start.elapsed().as_millis()));
                }
                if !ours {
                    app = 1 - app;
                }
                format!("{name} pid {pid} has no frame on screen after {} s", patience.as_secs())
            }
            Err(e) => {
                app = 1 - app;
                std::thread::sleep(Duration::from_millis(500));
                format!("activate {name}: {e}")
            }
        };
        if Instant::now() >= deadline {
            return Err(format!("{failure}, {} s in all", start.elapsed().as_secs()));
        }
        log::line(&format!("self-test: {failure}, opening {} next", APPS[app].0));
        if activated {
            patience *= 2;
        }
    }
}

fn ticks(at: FILETIME) -> u64 {
    u64::from(at.dwHighDateTime) << 32 | u64::from(at.dwLowDateTime)
}

/// When a process started. None when it cannot be asked.
fn started(pid: u32) -> Option<u64> {
    let (mut created, mut other) = (FILETIME::default(), [FILETIME::default(); 3]);
    let [exit, kernel, user] = &mut other;
    // SAFETY: opens, queries and closes a process handle; the outputs are locals.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let read = GetProcessTimes(h, &mut created, exit, kernel, user);
        let _ = CloseHandle(h);
        read.ok()?;
    }
    Some(ticks(created))
}

fn class_is(hwnd: HWND, want: &str) -> bool {
    let mut buf = [0u16; 64];
    // SAFETY: the buffer outlives the call.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n]) == want
}

fn cloaked(hwnd: HWND) -> bool {
    let mut v = 0u32;
    // SAFETY: DWMWA_CLOAKED writes one DWORD.
    let r = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut v as *mut u32).cast(), 4) };
    r.is_err() || v != 0
}

struct Search {
    /// The app whose CoreWindow the frame must hold. None: any frame.
    pid: Option<u32>,
    holds: bool,
    frames: Vec<isize>,
}

unsafe extern "system" fn child(hwnd: HWND, lp: LPARAM) -> BOOL {
    // SAFETY: lp is the &mut Search passed by `frames` for the duration of the enumeration.
    let s = unsafe { &mut *(lp.0 as *mut Search) };
    let mut owner = 0u32;
    // SAFETY: plain query.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
    if Some(owner) == s.pid && class_is(hwnd, "Windows.UI.Core.CoreWindow") {
        s.holds = true;
        return false.into();
    }
    TRUE
}

unsafe extern "system" fn top(hwnd: HWND, lp: LPARAM) -> BOOL {
    // SAFETY: plain queries on a window handed out by EnumWindows.
    if class_is(hwnd, "ApplicationFrameWindow") && unsafe { IsWindowVisible(hwnd) }.as_bool() && !cloaked(hwnd) {
        // SAFETY: the same Search pointer, handed down to the child enumeration, no reference to it held meanwhile.
        unsafe {
            (*(lp.0 as *mut Search)).holds = false;
            let _ = EnumChildWindows(Some(hwnd), Some(child), lp);
            let s = &mut *(lp.0 as *mut Search);
            if s.pid.is_none() || s.holds {
                s.frames.push(hwnd.0 as isize);
            }
        }
    }
    TRUE
}

/// The visible, uncloaked ApplicationFrameWindows, only those hosting a CoreWindow of `pid` when given.
fn frames(pid: Option<u32>) -> Vec<isize> {
    let mut s = Search { pid, holds: false, frames: Vec::new() };
    // SAFETY: `s` outlives the enumeration; the callbacks only read and write through it.
    let _ = unsafe { EnumWindows(Some(top), LPARAM(&mut s as *mut Search as isize)) };
    s.frames
}

/// Ends an app this test started.
fn end(pid: u32) {
    // SAFETY: opens, terminates and closes the process handle.
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(h, 0);
            let _ = CloseHandle(h);
        }
    }
}
