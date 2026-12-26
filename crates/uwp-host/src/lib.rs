#![allow(dead_code, unused_imports, unused_variables)]

#[macro_use]
mod log;

#[cfg(target_os = "windows")]
mod appframe_band;
#[cfg(all(target_os = "windows", target_arch = "x86_64", feature = "diagnostics"))]
mod breakpoints;
#[cfg(target_os = "windows")]
mod auto_present;
#[cfg(target_os = "windows")]
mod lightdismiss_band;
#[cfg(target_os = "windows")]
mod controller;
#[cfg(target_os = "windows")]
mod fallback_band1;
#[cfg(all(target_os = "windows", feature = "diagnostics"))]
mod frame_service_direct;
#[cfg(target_os = "windows")]
mod frame_factory_host;
#[cfg(target_os = "windows")]
mod frameless_present;
#[cfg(target_os = "windows")]
mod host;
#[cfg(target_os = "windows")]
mod presentation_callbacks;
#[cfg(target_os = "windows")]
mod shell_hook;
#[cfg(target_os = "windows")]
mod shell_window;
#[cfg(target_os = "windows")]
mod symbols;
#[cfg(all(target_os = "windows", feature = "diagnostics"))]
mod view_event_trace;
#[cfg(target_os = "windows")]
mod wrapper_inspect;
mod xaml_islands;
mod fetch_policy;

#[cfg(target_os = "windows")]
pub use xaml_islands::islands_allowed;

#[cfg(target_os = "windows")]
pub use host::{run_embedded_host, run_host, run_managed_host};
#[cfg(target_os = "windows")]
pub use host::{HostStatus, configure_dpi_awareness, release_waiting_host, run_shell_host};
#[cfg(target_os = "windows")]
pub use symbols::{clean_prefetch_downloads, prefetch, set_network_wait};
