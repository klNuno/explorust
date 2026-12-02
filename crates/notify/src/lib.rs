//! explorust's toasts (step notify-1) and Windows' own notification center, clipboard history and
//! emoji panel on Win+N, Win+V and Win+. (step notify-2, `win/twinui.rs`).
//!
//! Without explorer nobody starts ShellExperienceHost, which draws Windows' toasts, yet the
//! notification platform still accepts and stores every toast. This part reads them through the
//! documented `UserNotificationListener` (it answers an unpackaged process when the user allows
//! notification access) and draws each new one as a toast card above the taskbar's right side,
//! Windows 11's look, 5 s on screen (paused while hovered), with Windows' notification sound. A
//! click activates the sender, the close button dismisses it, Do Not Disturb and the per-app
//! banner settings are honoured. Research and evidence: `.agents/results/notify-1.md`.
//!
//! Contract with the shell (`crates/shell/src/components.rs`): `run()` is called on a thread of
//! its own, creates its windows (its command window has the class `bus::class_of(Owner::Notify)`),
//! runs its message loop and returns on `bus::Command::Shutdown` or `WM_QUIT`.

pub mod commands;
pub mod model;
pub mod seen;

#[cfg(target_os = "windows")]
mod log;
#[cfg(target_os = "windows")]
#[path = "../../msix-identity.rs"]
mod msix_identity;
#[cfg(target_os = "windows")]
mod win;

/// Dev probe: writes the WNF state names whose stamp moves (see `win/wnf.rs`).
#[cfg(target_os = "windows")]
pub fn dev_wnf_scan(out: &std::path::Path, quiet: u64, after: u64) {
    win::wnf::scan(out, quiet, after);
}

/// Dev probe: publishes the shell-ready WNF signal if nobody did (see `win/wnf.rs`), logs it.
#[cfg(target_os = "windows")]
pub fn dev_shell_ready() {
    log::line(&format!("notify-dev: {}", win::wnf::ensure_shell_ready()));
}

/// `explorust-notify.exe`: the change-event helper with package identity (`win/helper.rs`).
#[cfg(target_os = "windows")]
pub fn helper(parent: u32, hwnd: isize) -> i32 {
    win::helper::run(parent, hwnd)
}

/// `explorust-notify.exe --toast <text>` (dev): a toast sent as the helper's package.
#[cfg(target_os = "windows")]
pub fn helper_toast(text: &str) -> i32 {
    win::helper::toast(text)
}

/// Dev: activates the helper through its package so that it sends a toast (`helper_toast`).
#[cfg(target_os = "windows")]
pub fn dev_toast(text: &str) -> bool {
    // SAFETY: COM for this dev process's only thread.
    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
    let r = win::helper::activate(&format!("--toast \"{}\"", text.replace('"', "'")));
    log::line(&format!("notify-dev: package toast: {r:?}"));
    r.is_ok()
}

/// Runs the component until shutdown.
pub fn run() {
    #[cfg(target_os = "windows")]
    win::run();
}
