//! explorust's own clipboard history (Win+V) and emoji panel (Win+. and Win+;), two pages of one
//! window. Windows' emoji panel stays cloaked without Explorer and its clipboard history opens only
//! through private calls, so both are drawn here.
//!
//! The clipboard page lists Windows' own history (`Clipboard::GetHistoryItemsAsync`). Its entries
//! live in memory only: nothing about them reaches the disk or the log. The emoji page reads the
//! tables of `data/`, made by `data/generate.py` from Unicode's emoji list and CLDR annotations.
//!
//! Contract with the shell (`crates/shell/src/components.rs`): `run()` is called on a thread of its
//! own, creates its command window (class `bus::class_of(Owner::Panels)`), runs its message loop
//! and returns on `bus::Command::Shutdown` or `WM_QUIT`.

pub mod clip;
pub mod model;
pub mod place;
pub mod recents;
pub mod slots;
pub mod strings;
pub mod table;

#[cfg(target_os = "windows")]
mod log;
#[cfg(target_os = "windows")]
mod win;

/// Runs the component until shutdown.
pub fn run() {
    #[cfg(target_os = "windows")]
    win::run();
}
