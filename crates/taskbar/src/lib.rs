//! explorust's taskbar: `Shell_TrayWnd` on the primary monitor's bottom edge (and, with
//! `MMTaskbarEnabled`, a `Shell_SecondaryTrayWnd` on each other one's), with Start, task
//! buttons from live windows (grouped by AppUserModelID, pins first) and the clock. It reserves
//! the work area, answers the shell hook (minimize animations land on the buttons) and the bus
//! commands Win+1..9, Win+T and Shutdown.
//!
//! Contract with the shell (`crates/shell/src/components.rs`): `run()` is called on a thread of
//! its own, creates its windows (its command window has the class `bus::class_of(Owner::Taskbar)`),
//! runs its message loop and returns on `bus::Command::Shutdown` or `WM_QUIT`. A panic is caught
//! and logged by the shell, which starts `run()` again (at most 3 times in 5 minutes).

pub mod anchor;
pub mod appbar;
pub mod appcommand;
pub mod displays;
pub mod drag_over;
pub mod geom;
pub mod icon_order;
pub mod jump;
pub mod lent;
pub mod media_queue;
pub mod model;
pub mod presence;
pub mod quick;
#[cfg(any(target_os = "windows", test))]
mod reorder;
#[cfg(any(target_os = "windows", test))]
mod pins;
#[cfg(any(target_os = "windows", test))]
mod pin_updates;
pub mod input_lang;
pub mod band_retry;
pub mod pe_imports;
pub mod right;
pub mod settings;
pub mod smooth;
pub mod surfaces;
pub mod taskband;
#[cfg(any(windows, test))]
mod task_windows;
pub mod theme;
pub mod thumbbar;
pub mod thumbs;
pub mod tray;
pub mod deferred;
pub mod flyout_cells;
pub mod tray_commit;
pub mod tray_drag_flyout;
pub mod tray_drop;
pub mod tray_edge;
pub mod tray_key;
pub mod tray_order;
pub mod tray_rect;
#[cfg(any(windows, test))]
mod volume;
pub mod winx;

#[cfg(target_os = "windows")]
mod win;

/// Power items of the Win+X menu only log the call they would make (the dev exe's default).
pub fn set_dry_power(dry: bool) {
    #[cfg(target_os = "windows")]
    win::set_dry_power(dry);
    #[cfg(not(target_os = "windows"))]
    let _ = dry;
}

/// Windows starts Smooth with this session: told before `run`, the bar leaves its place empty for
/// it from the first frame, for a few seconds.
#[cfg(target_os = "windows")]
pub fn smooth_starts_with_session() {
    win::smooth::starts_with_session();
}

/// The bar still leaves its place to a Smooth whose own bar is not up.
#[cfg(target_os = "windows")]
pub fn smooth_is_awaited() -> bool {
    win::smooth::is_awaited()
}

/// Runs the taskbar until shutdown.
pub fn run() {
    #[cfg(target_os = "windows")]
    win::run();
}
