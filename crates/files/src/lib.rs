//! explorust's File Explorer windows, the folder handler.
//!
//! Windows' own folder view is hosted in our window through `IExplorerBrowser`
//! (CLSID_ExplorerBrowser) with its frames on, so the items view (columns, icons, thumbnails,
//! the context menu with third-party handlers, rename, drag and drop, ZIP folders) and the
//! navigation pane (an `INameSpaceTreeControl` the browser hosts) come from Windows. The chrome
//! above it (tab strip, back, forward, up, refresh, the breadcrumb and its edit mode, the search
//! box, the command bar) is drawn with Direct2D on a DirectComposition swap chain over Mica.
//!
//! `bus::Command::FilesOpen` (Win+E) opens a window on the configured Windows starting folder;
//! `explorust-open.exe <path>` hands a path over with `WM_COPYDATA` (`handover`). A hidden window
//! is kept ready for the next request (`win::views`), its items, icons and free space painted
//! ahead behind DWM's cloak. What may wait for another process comes after it is on screen.
//!
//! Contract with the shell (`crates/shell/src/components.rs`): `run()` is called on a thread of
//! its own, creates its windows (its command window has the class `bus::class_of(Owner::Files)`),
//! runs its message loop and returns on `bus::Command::Shutdown` or `WM_QUIT`.

#[cfg(any(test, target_os = "windows"))]
mod address;
#[cfg(any(test, target_os = "windows"))]
mod automation;
#[cfg(any(test, target_os = "windows"))]
mod chrome_look;
#[cfg(any(test, target_os = "windows"))]
mod command_line;
#[cfg(any(test, target_os = "windows"))]
mod completions;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod contextual;
#[cfg(any(test, target_os = "windows"))]
mod cut;
#[cfg(any(test, target_os = "windows"))]
mod details_look;
pub mod edit;
#[cfg(any(test, target_os = "windows"))]
mod file_commands;
pub mod handler;
pub mod handover;
pub mod history;
pub mod layout;
#[cfg(any(test, target_os = "windows"))]
mod listing;
#[cfg(any(test, target_os = "windows"))]
mod panes;
pub mod placement;
#[cfg(any(test, target_os = "windows"))]
mod restyle;
mod scope;
#[cfg(any(test, target_os = "windows"))]
mod search_delivery;
#[cfg(any(test, target_os = "windows"))]
mod settle;
#[cfg(any(test, target_os = "windows"))]
mod shortcuts;
#[cfg(any(test, target_os = "windows"))]
mod start_folder;
#[cfg(any(test, target_os = "windows"))]
mod stops;
#[cfg(any(test, target_os = "windows"))]
mod tab_menu;
pub mod text;
pub mod uri;
#[cfg(any(test, target_os = "windows"))]
mod view_mode;
#[cfg(any(test, target_os = "windows"))]
mod zoom;

#[cfg(target_os = "windows")]
mod win;

#[cfg(target_os = "windows")]
pub use win::{listed, dark_mode_for_process, prepare_graphics_restart, prepare_reload, reopen_folders};

/// Opens an initial folder in isolation when running the standalone Files test application.
/// With no path, the dev instance can serve the Files command bus as before.
#[cfg(target_os = "windows")]
pub fn run_dev(path: Option<&str>) {
    win::run_with_initial(path);
}

/// Runs the component until shutdown.
pub fn run() {
    #[cfg(target_os = "windows")]
    win::run_with_initial(None);
}
