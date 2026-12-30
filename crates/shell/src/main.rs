//! explorust.exe: the shell process the guard starts. Today it hosts the UWP shell controller
//! (`uwp-host`), so Settings and Store apps work with no explorer.exe; the taskbar, Start and the
//! rest join it step by step.
//!
//! - `--ready-event <name>`: signal final readiness, or native readiness for a pre-stage guard
//!   that already verified this Windows build.
//! - `--staged-ready`: also signal native and immersive readiness on separate events.
//! - `--guard <pid>`: the guard that started it; if it ends, explorust starts one that adopts it.
//! - `--self-test`: before signalling ready, open Calculator and wait for its frame on screen.
//! - `--app-runtime`: leave `uwp-host` out and run Windows' `ShellAppRuntime.exe` in its place. The
//!   guard asks for it after an own host that failed; explorust also does it by itself when that
//!   host fails before it touched the process.
//! - `--prefetch-symbols`: populate this user's cache for the installed Windows build and exit.
//! - `--quit`: ask the running explorust of this session to exit cleanly (code 0).
//! - `--reload`: ask it to exit with code 5; the guard then swaps in `explorust.next.exe` beside it,
//!   if there is one, and starts explorust again (the guest's deploy loop).
//!
//! Keys: installed in Program Files, explorust starts `explorust-keys.exe` (the UI-access hook,
//! `keyhost`); a dev build hooks the keyboard in-process.
//!
//! Exit codes: 0 clean quit, 2 the UWP host failed, 3 another shell owns the session, 4 self-test
//! failed, 5 reload, 6 a problem (`problem`), 7 the graphics device was lost. The guard starts
//! explorust again on 5 and 7, and once with `--app-runtime` when its own host is to blame
//! (`app_host`); anything else brings Explorer back.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
mod actions;
#[cfg(any(target_os = "windows", test))]
#[path = "../../guard/src/app_host.rs"]
#[allow(dead_code)]
mod app_host;
#[cfg(target_os = "windows")]
mod app_list;
#[cfg(target_os = "windows")]
mod app_runtime;
#[cfg(target_os = "windows")]
mod components;
#[cfg(target_os = "windows")]
mod comsec;
#[cfg(target_os = "windows")]
mod events;
#[cfg(target_os = "windows")]
mod guardwatch;
#[cfg(target_os = "windows")]
mod keyhost;
#[cfg(any(target_os = "windows", test))]
#[path = "../../guard/src/launch_timing.rs"]
#[allow(dead_code)]
mod launch_timing;
#[cfg(target_os = "windows")]
mod log;
#[cfg(target_os = "windows")]
mod minimized;
#[cfg(target_os = "windows")]
#[path = "../../msix-identity.rs"]
#[allow(dead_code)]
mod msix_identity;
#[cfg(target_os = "windows")]
mod prefetch;
mod problem;
#[cfg(target_os = "windows")]
mod run;
#[cfg(windows)]
mod run_dialog;
#[cfg(any(target_os = "windows", test))]
mod reopen;
#[cfg(target_os = "windows")]
mod selftest;
#[cfg(target_os = "windows")]
mod signature;
#[cfg(target_os = "windows")]
mod startup;
#[cfg(any(target_os = "windows", test))]
#[path = "../../guard/src/startup_retry.rs"]
mod startup_retry;
#[cfg(any(target_os = "windows", test))]
mod startup_rules;
#[cfg(target_os = "windows")]
#[path = "../../guard/src/switch_events.rs"]
#[allow(dead_code)]
mod switch_events;
#[cfg(target_os = "windows")]
mod wallpaper;
#[cfg(target_os = "windows")]
mod welcome;
#[cfg(target_os = "windows")]
mod welcome_screen;

#[cfg(target_os = "windows")]
fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--prefetch-symbols") => std::process::exit(prefetch::run()),
        Some("--download-symbols") => std::process::exit(if uwp_host::prefetch() { 0 } else { 1 }),
        Some("--startup-apps") => std::process::exit(startup::run(args.next().as_deref())),
        _ => {}
    }
    if option_env!("EXPLORUST_PACKAGE_BUILD").is_some()
        && let Err(error) = msix_identity::require()
    {
        log::line(&format!("shell: {error}"));
        std::process::exit(6);
    }
    // Before any COM call of the process (AppContainer hosts call back into twinui here).
    match comsec::init() {
        Ok(()) => log::line("COM security set (explorer's SDDL, AppContainers allowed)"),
        Err(e) => log::line(&format!("COM security not set: {e}")),
    }
    std::process::exit(run::main());
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("explorust runs on Windows only");
    std::process::exit(1);
}
