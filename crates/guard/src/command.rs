//! explorust-guard: the per-user Winlogon shell. It starts explorust and keeps a way back to plain
//! Windows at every step. No UI dependencies, so it keeps working when explorust cannot.
//!
//! - no argument: run as the shell (see `supervise`).
//! - `--install`: set the per-user Winlogon `Shell` value to this exe; takes effect at next logon.
//!   Elevated, it first copies the shell to `%ProgramFiles%\explorust`, trusts the signing
//!   certificate (the uiAccess build, see `install`) and writes the Apps entry, and the Shell value
//!   points to that copy (`manage`).
//! - `--restore`: delete that value (next logon is plain Windows) and bring explorer back now.
//!   Elevated, it also removes the Program Files copy, the certificate and the Apps entry, unless
//!   another account still uses them.
//! - `--fallback`: ask a running guard to kill explorust and start explorer (same as Ctrl+Alt+Shift+F12).
//! - `--status`: print the Shell value, the Windows build and the last good build.
//! - `--adopt <pid>`: started by explorust when its guard died; supervises that explorust.
//! - `--setup`: interactive installation or an update of the running shell (`setup`).
//! - `--update`, `--update-status`, `--update-install <version>`: see `update`.
//! - `--live`: supervise explorust after the separate switch command has freed the desktop.
//! - `--uninstall [--yes|--quiet]`: the user's way back (`uninstall`), asks Windows for rights.
//!   `--machine [--for <sid>]` is its elevated half.

use crate::{account, install, log, manage, policy, proc, reg, reopen, setup, supervise, taskbar, uninstall, watchdog};
use crate::proc::Event;
use crate::switch_events::{CANCEL_FOR_RESTORE, EXITING_EXPLORER, GUARD_MUTEX, SWITCH_EXE, switch_event};
use std::time::{Duration, Instant};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::core::HSTRING;

fn say(msg: &str) {
    log::line(msg);
    println!("{msg}");
}

pub fn run() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    // The settings window reads `--update-status` through a pipe, which a console would replace.
    if !matches!(arg.as_str(), "--live" | "--update-status" | "--update-install") {
        // SAFETY: lets a console caller see the output; harmless without one.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
    let code = match arg.as_str() {
        "" => match shell_start() {
            None => 0,
            Some(claim) if option_env!("EXPLORUST_PACKAGE_BUILD").is_some() => bootstrap(claim),
            Some(claim) => run_shell(None, None, None, None, Some(claim)),
        },
        "--adopt" => adopt(),
        "--install" => manage::install(),
        "--restore" => manage::restore(),
        "--setup" => setup::run(),
        "--update" => crate::update::run(),
        "--update-status" => crate::update::status(),
        "--update-install" => crate::update::install(&std::env::args().nth(2).unwrap_or_default()),
        "--live" => run_live(std::env::args().skip(2), None, option_env!("EXPLORUST_PACKAGE_BUILD").is_some()),
        "--uninstall" => {
            let rest: Vec<String> = std::env::args().skip(2).collect();
            let has = |f: &str| rest.iter().any(|a| a == f);
            if has("--machine") {
                let sid = rest.iter().position(|a| a == "--for").and_then(|i| rest.get(i + 1)).cloned();
                uninstall::machine(sid.as_deref())
            } else {
                uninstall::run(has("--yes"), has("--quiet"))
            }
        }
        "--fallback" => match proc::Event::set_existing(supervise::FALLBACK_EVENT) {
            Ok(()) => {
                say("fallback requested");
                0
            }
            Err(e) => {
                say(&format!("no running guard: {e}"));
                1
            }
        },
        "--status" => {
            say(&format!(
                "Shell={:?} build={} last_good={:?} installed={} certificate_trusted={} apps_entry={} problem_streak={}",
                reg::shell(),
                reg::windows_build(),
                reg::last_good_build(),
                install::dir().join("explorust.exe").exists(),
                install::trusted(),
                reg::has_uninstall_entry(),
                reg::problem_streak()
            ));
            0
        }
        other => {
            say(&format!("unknown argument {other}; use --setup, --update, --install, --uninstall, --restore, --fallback or --status"));
            2
        }
    };
    std::process::exit(code as i32);
}

/// How long a Winlogon start waits for a live switch or a desktop recovery in this session.
const SESSION_BUSY_WAIT: Duration = Duration::from_secs(5 * 60);

/// Winlogon starts the shell again when the process it watched ends with an error code, also
/// mid-session: Explorer crashing while a live switch retires it. That start must not take a
/// session that already has a shell, nor count as a sign-in. `None`: leave the session alone.
/// `Some(claim)`: a sign-in; both locks stay held until the guard owns its mutex, fallback
/// included, so no switch or desktop recovery acts between this decision and the takeover.
fn shell_start() -> Option<install::SessionClaim> {
    // A live switch, then its rollback, owns the session until it releases these (taken in the
    // order restores use). One still held after the wait is stuck: decide from what the session shows.
    // A watcher past its recovery budget releases its lock yet still waits for the retiring
    // Explorer while EXITING_EXPLORER is signalled: let it finish, then look at the session.
    let deadline = Instant::now() + SESSION_BUSY_WAIT;
    let left = || deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
    let lock = |name: &str, lock: Result<install::Lock, String>| {
        lock.inspect_err(|error| log::line(&format!("shell start: {name}: {error} after 5 min; deciding without it"))).ok()
    };
    let claim = loop {
        let switch = lock("switch", install::switch_lock_for(left()));
        let recovery = lock("recovery", install::recovery_lock_for(left()));
        let claim = install::SessionClaim { switch, recovery };
        if !Event::is_signalled(EXITING_EXPLORER) {
            break claim;
        }
        if left() == 0 {
            log::line("shell start: Explorer's exit still pending after 5 min; deciding without it");
            break claim;
        }
        drop(claim);
        std::thread::sleep(Duration::from_millis(200));
    };
    let guard = install::guard_running().unwrap_or_else(|error| {
        log::line(&format!("shell start: {error}"));
        false
    });
    match policy::shell_start(guard, taskbar::explorer()) {
        policy::ShellStart::SignIn => Some(claim),
        policy::ShellStart::GuardRuns => {
            log::line("shell start: a guard already holds this session; leaving it");
            None
        }
        policy::ShellStart::ExplorerRuns(pid) => {
            log::line(&format!("shell start: Explorer pid {pid} already owns the taskbar; leaving it"));
            None
        }
    }
}

/// Winlogon must be able to run this program even if the loader rejects the bound supervisor.
/// Hand over only once the supervisor has checked its identity and owns the session mutex.
fn bootstrap(claim: install::SessionClaim) -> u32 {
    let mut claim = Some(claim);
    if crate::hotkey::shift_held() {
        log::line("Shift held at logon: plain explorer");
        return run_shell(None, None, Some(Logon::Explorer), None, claim);
    }
    let mut start = || -> Result<(), String> {
        crate::package::repair_at_logon(&install::dir())?;
        let name = format!(r"Local\explorust-supervisor-{}", std::process::id());
        let ready = Event::named(&name)?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?
            .with_file_name(install::SUPERVISOR_EXE);
        watchdog::run(&exe, &format!("--bootstrap {name}"), Some(&ready), None, &mut claim)
    };
    match start() {
        Ok(()) => 0,
        Err(error) => {
            log::line(&format!("guard: {error}; starting Explorer without package identity"));
            run_shell(None, None, Some(Logon::Explorer), None, claim)
        }
    }
}

pub fn run_supervisor() {
    if let Err(error) = crate::msix_identity::require() {
        log::line(&format!("supervisor: {error}"));
        std::process::exit(1);
    }
    log::line(&format!("supervisor: package identity {}", crate::msix_identity::FAMILY));
    let mut args = std::env::args().skip(1);
    let mut mode = args.next();
    let explorer_ready = if mode.as_deref() == Some("--watchdog") {
        let Some(event) = args.next().and_then(|name| Event::open_for_signal(&name).ok()) else {
            std::process::exit(2);
        };
        mode = args.next();
        Some(event)
    } else {
        None
    };
    let code = match mode.as_deref() {
        Some("--bootstrap") => match args.next().as_deref().and_then(|name| Event::open_for_signal(name).ok()) {
            Some(ready) => run_shell(None, None, Some(Logon::Takeover(ready)), explorer_ready.as_ref(), None),
            None => 2,
        },
        Some("--adopt") => adopt(),
        Some("--live") => run_live(args, explorer_ready.as_ref(), false),
        _ => 2,
    };
    std::process::exit(code as i32);
}

fn adopt() -> u32 {
    match std::env::args().nth(2).and_then(|p| p.parse().ok()) {
        Some(pid) => run_shell(Some((pid, std::env::args().nth(3))), None, None, None, None),
        None => {
            say("--adopt needs the explorust pid");
            2
        }
    }
}

fn run_live(mut args: impl Iterator<Item = String>, explorer_ready: Option<&Event>, bootstrap: bool) -> u32 {
    let Some(worker) = args.next().and_then(|pid| pid.parse::<u32>().ok()) else {
        return 2;
    };
    let Some(stamp) = args.next().and_then(|stamp| stamp.parse::<u64>().ok()) else {
        return 2;
    };
    let rollback = match Event::open_for_wait(&switch_event(stamp, "rollback")) {
        Ok(event) => event,
        Err(error) => {
            log::line(&format!("guard: live handoff event unavailable: {error}"));
            return 1;
        }
    };
    let switch = install::dir().join(SWITCH_EXE);
    let guard = install::dir().join(install::GUARD_EXE);
    if Event::is_signalled(CANCEL_FOR_RESTORE)
        || !reg::shell().is_some_and(|shell| shell.eq_ignore_ascii_case(&format!("\"{}\"", guard.display())))
        || install::elevated()
        || !account::is_session_user()
        || reopen::guard_stamp(worker) != Some(stamp)
        || !taskbar::image_path(worker).is_some_and(|path| {
            path.eq_ignore_ascii_case(&switch.to_string_lossy())
        })
        || taskbar::explorer_window().is_some()
    {
        log::line("guard: live handoff requires the installed switch worker and a free desktop");
        return 1;
    }
    if bootstrap {
        let exe = guard.with_file_name(install::SUPERVISOR_EXE);
        return match watchdog::run(&exe, &format!("--live {worker} {stamp}"), None, Some(stamp), &mut None) {
            Ok(()) => 0,
            Err(error) => {
                log::line(&format!("guard: live supervisor: {error}"));
                1
            }
        };
    }
    run_shell(None, Some((stamp, rollback)), None, explorer_ready, None)
}

enum Logon {
    Takeover(Event),
    Explorer,
}

/// `claim` is a sign-in's hold on the switch and recovery locks, released once this guard owns
/// the session mutex.
fn run_shell(adopt: Option<(u32, Option<String>)>, handoff: Option<(u64, Event)>, logon: Option<Logon>, explorer_ready: Option<&Event>, claim: Option<install::SessionClaim>) -> u32 {
    // SAFETY: one guard per session; the last-error value is read immediately after creation.
    let handle = match unsafe { CreateMutexW(None, false, &HSTRING::from(GUARD_MUTEX)) } {
        Ok(handle) => handle,
        Err(e) => {
            log::line(&format!("guard mutex: {e}"));
            return 1;
        }
    };
    let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    // SAFETY: the supervisory loop owns and closes the handle, even if a dialog is still open.
    let _mutex = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    drop(claim);
    if already {
        log::line("another guard runs in this session: exiting");
        return 0;
    }
    match logon {
        Some(Logon::Takeover(event)) => {
            if let Err(error) = event.signal() {
                log::line(&format!("guard: cannot acknowledge the Winlogon handoff: {error}"));
                return 1;
            }
        }
        Some(Logon::Explorer) => return supervise::explorer_forever(None, None),
        None => {}
    }
    if let Some((stamp, _)) = &handoff {
        let Some(guard) = reopen::guard_stamp(std::process::id()) else {
            log::line("guard: could not identify this supervisor for the Files handoff");
            return 1;
        };
        let dir = log::dir();
        if let Err(error) = reopen::take(&dir, *stamp).and_then(|folders| reopen::save(&dir, guard, &folders)) {
            log::line(&format!("guard: could not transfer the Files handoff: {error}"));
            return 1;
        }
    }
    supervise::run(adopt, handoff.map(|(_, rollback)| rollback), explorer_ready)
}
