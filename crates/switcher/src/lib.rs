//! explorust's Alt+Tab. The hotkey hook sends `SwitcherNext` on Alt+Tab, `SwitcherAltUp` on
//! Alt release and `SwitcherCancel` on Esc to `explorust.switcher`. Ctrl+Alt+Tab opens a
//! persistent selector that takes the keyboard focus and waits for Enter, Escape or a click. The first
//! Tab snapshots the Alt+Tab windows (taskbar-eligible, in Z-order, the foreground one first) and
//! selects the next one; when Alt is still held 100 ms later a topmost panel shows, centered like
//! Windows 11's: acrylic backdrop, one tile per window with its app icon, title and a live DWM
//! thumbnail, the selection ring gliding between tiles, hover and click to select, a close button.
//! Commit brings the selected window to the foreground (restoring it when minimized), Cancel
//! leaves the original foreground in place. Win+Tab opens Task View (`taskview`), Ctrl+Win+D/Left/Right/F4 drive Windows' virtual desktops
//! (`desktops`, `vdesk`), Win+Z opens the snap layouts flyout (`snap`).
//!
//! Contract with the shell (`crates/shell/src/components.rs`): `run()` is called on a thread of
//! its own, creates its windows (its command window has the class `bus::class_of(Owner::Switcher)`),
//! runs its message loop and returns on `bus::Command::Shutdown` or `WM_QUIT`.

pub mod layout;
pub mod model;
pub mod snap_layout;
pub mod tv_layout;
#[cfg(any(windows, test))]
mod snap_keys;
#[cfg(any(windows, test))]
mod tv_keys;

#[cfg(target_os = "windows")]
mod activate;
#[cfg(target_os = "windows")]
mod desktops;
#[cfg(target_os = "windows")]
mod log;
#[cfg(target_os = "windows")]
mod scene;
#[cfg(target_os = "windows")]
mod snap;
#[cfg(target_os = "windows")]
mod taskview;
#[cfg(target_os = "windows")]
mod tv_scene;
#[cfg(target_os = "windows")]
mod vdesk;
#[cfg(target_os = "windows")]
mod window;
#[cfg(target_os = "windows")]
mod windows_list;

/// The English or the French text, in the language explorust speaks now.
#[cfg(windows)]
fn tr(en: &'static str, fr: &'static str) -> &'static str {
    if render::lang::french() { fr } else { en }
}

/// Runs the switcher until shutdown.
pub fn run() {
    #[cfg(target_os = "windows")]
    window::run();
}
