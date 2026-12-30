//! The first run: opens the welcome of explorust's settings while nobody has seen it
//! (`welcome.txt` is missing), once per logon, when the desktop is up and nothing else goes on.

use crate::{launch_timing, log};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_CREATE_SUB_KEY, REG_CREATED_NEW_KEY, REG_OPTION_VOLATILE, RegCloseKey, RegCreateKeyExW,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetShellWindow, GetWindowRect, IsZoomed, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, w};

const CHECK: Duration = Duration::from_secs(1);
/// No key and no mouse for this long: the person looks at the desktop that just came.
const IDLE_MS: u32 = 2_000;
/// Past this the person is at work: the next logon asks again.
const GIVE_UP: u32 = 15 * 60;

pub fn spawn() {
    if log::dir().join("welcome.txt").exists() {
        return;
    }
    let Some(settings) = std::env::current_exe().ok().map(|exe| exe.with_file_name("explorust-settings.exe")).filter(|exe| exe.is_file()) else {
        return;
    };
    let _ = std::thread::Builder::new().name("welcome".into()).spawn(move || {
        for _ in 0..GIVE_UP {
            std::thread::sleep(CHECK);
            if !idle() || fullscreen() {
                continue;
            }
            match first_of_logon() {
                Ok(true) => {
                    // SAFETY: COM and a ShellExecute on this thread alone, with strings that outlive it.
                    let code = unsafe {
                        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                        ShellExecuteW(None, w!("open"), &HSTRING::from(settings.as_os_str()), w!("--welcome"), None, SW_SHOWNORMAL)
                    };
                    log::line(&format!("welcome: opened, code {}", code.0 as usize));
                }
                Ok(false) => log::line("welcome: already opened since this logon"),
                Err(e) => log::line(&format!("welcome: not opened: {e}")),
            }
            return;
        }
        log::line("welcome: no quiet moment, left for the next logon");
    });
}

fn idle() -> bool {
    let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: writes a local of the stated size.
    unsafe { GetLastInputInfo(&mut last).as_bool() && GetTickCount().wrapping_sub(last.dwTime) >= IDLE_MS }
}

/// A window in front covers its whole monitor, and is not a maximized one under a hidden taskbar.
fn fullscreen() -> bool {
    // SAFETY: plain queries; a window that is gone reads as empty.
    unsafe {
        let front = GetForegroundWindow();
        if front == HWND::default() || front == GetShellWindow() || IsZoomed(front).as_bool() {
            return false;
        }
        let mut rect = RECT::default();
        let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let known = GetWindowRect(front, &mut rect).is_ok()
            && GetMonitorInfoW(MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST), &mut monitor).as_bool();
        let all = monitor.rcMonitor;
        known && rect.left <= all.left && rect.top <= all.top && rect.right >= all.right && rect.bottom >= all.bottom
    }
}

/// Marks this logon, as `startup` does for the startup apps: a volatile key that ends with it, so
/// a restart of explorust does not ask twice.
fn first_of_logon() -> windows::core::Result<bool> {
    let mut session = 0;
    let mut key = HKEY::default();
    let mut made = Default::default();
    // SAFETY: outputs are locals, and the key is closed at once.
    unsafe {
        ProcessIdToSessionId(std::process::id(), &mut session)?;
        let path = HSTRING::from(format!(r"{}\explorust.welcome", launch_timing::startup_session_key(session)));
        RegCreateKeyExW(
            HKEY_CURRENT_USER, &path, None, PCWSTR::null(), REG_OPTION_VOLATILE, KEY_CREATE_SUB_KEY, None, &mut key, Some(&mut made),
        )
        .ok()?;
        let _ = RegCloseKey(key);
    }
    Ok(made == REG_CREATED_NEW_KEY)
}
