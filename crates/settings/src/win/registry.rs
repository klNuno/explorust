//! Reads and writes the taskbar's options where Windows keeps them, then tells the shell like
//! Windows' Settings does (WM_SETTINGCHANGE "TraySettings"), so the bar applies them live.

use settings::options::{self, Store};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_BINARY, REG_DWORD, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, HWND_BROADCAST, SM_CXSCREEN, SM_CYSCREEN, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows_core::{HSTRING, w};

fn dword(path: &str, name: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut len = 4u32;
    // SAFETY: reads one DWORD into a local.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            &HSTRING::from(name),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as _),
            Some(&mut len),
        )
    }
    .ok()
    .ok()
    .map(|_| v)
}

/// Windows' light theme, which the taskbar and the notifications follow.
pub fn light_theme() -> bool {
    dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "SystemUsesLightTheme").unwrap_or(0) != 0
}

fn stuck_rects() -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 256];
    let mut len = buf.len() as u32;
    let (path, name) = Store::AutoHide.location();
    // SAFETY: reads at most `len` bytes into the buffer.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            &HSTRING::from(name),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    }
    .ok()
    .ok()?;
    buf.truncate(len as usize);
    Some(buf)
}

/// The stored value; auto-hide reads as 0 or 1 from StuckRects3.
pub fn read(store: Store) -> Option<u32> {
    match store {
        Store::AutoHide => stuck_rects().map(|b| u32::from(options::autohide(&b))),
        _ => {
            let (path, name) = store.location();
            dword(path, name)
        }
    }
}

fn set(path: &str, name: &str, kind: windows::Win32::System::Registry::REG_VALUE_TYPE, data: &[u8]) -> std::io::Result<()> {
    // SAFETY: writes `data` to a value under HKCU, creating the key when missing.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            &HSTRING::from(name),
            kind.0,
            Some(data.as_ptr().cast()),
            data.len() as u32,
        )
    }
    .ok()
    .map_err(std::io::Error::other)
}

pub fn write(store: Store, value: u32) -> std::io::Result<()> {
    let (path, name) = store.location();
    match store {
        Store::AutoHide => {
            // A missing or short value (a new profile, a damaged one) gets Windows' own layout.
            let blob = stuck_rects();
            // SAFETY: plain metric queries.
            let (screen, dpi) = unsafe { ((GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)), GetDpiForSystem()) };
            let next = options::autohide_blob(blob.as_deref(), value != 0, screen, dpi);
            set(path, name, REG_BINARY, &next)
        }
        _ => set(path, name, REG_DWORD, &value.to_le_bytes()),
    }
}

/// Tells every top-level window, the bar among them, off the UI thread.
pub fn broadcast() {
    let _ = std::thread::Builder::new().name("settings-broadcast".into()).spawn(|| {
        // SAFETY: a broadcast with a static string; hung windows are skipped.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(w!("TraySettings").as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                1000,
                None,
            )
        };
    });
}
