//! Argument parsing and the process lifetime: host thread up, optional self-test, ready signal,
//! then wait for a quit request or the host's end.

use crate::startup_retry::SessionStartup;
use crate::app_host::{WINDOWS_HOST, WINDOWS_HOST_FLAG};
use crate::app_runtime::Runtime;
use crate::{actions, app_list, components, events, guardwatch, keyhost, launch_timing, log, minimized, problem, reopen, selftest, startup, wallpaper, welcome_screen};
use std::sync::mpsc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;

pub const CLEAN: i32 = 0;
pub const HOST_FAILED: i32 = 2;
pub const OTHER_SHELL: i32 = 3;
pub const SELF_TEST_FAILED: i32 = 4;
/// `--reload`: the guard swaps in `explorust.next.exe` if present and starts explorust again.
pub const RELOAD: i32 = 5;
/// A problem found inside (`problem`): the guard starts explorer.exe and tells the user.
pub const PROBLEM: i32 = 6;
const FILE_DRAIN_LIMIT: Duration = Duration::from_secs(120);
static GRAPHICS_LOST: AtomicBool = AtomicBool::new(false);
struct Args {
    ready_event: Option<String>,
    staged_ready: bool,
    guard: Option<u32>,
    self_test: bool,
    app_runtime: bool,
    quit: bool,
    reload: bool,
}

fn parse() -> Result<Args, String> {
    let mut args =
        Args { ready_event: None, staged_ready: false, guard: None, self_test: false, app_runtime: false, quit: false, reload: false };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--ready-event" => args.ready_event = Some(it.next().ok_or("--ready-event needs a name")?),
            "--staged-ready" => args.staged_ready = true,
            "--guard" => args.guard = it.next().and_then(|p| p.parse().ok()),
            "--self-test" => args.self_test = true,
            WINDOWS_HOST_FLAG => args.app_runtime = true,
            "--quit" => args.quit = true,
            "--reload" => args.reload = true,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(args)
}

struct PhaseEvents {
    native: events::Owned,
    immersive: events::Owned,
    verified: events::Owned,
    /// Offered by guards that keep a shell whose UWP host waits for the network.
    pending: Option<events::Owned>,
    /// Offered by guards that wait for Windows' app host when ours fails.
    runtime: Option<events::Owned>,
}

impl PhaseEvents {
    fn open(name: &str) -> Result<Self, String> {
        // Retain the handles so a replacement guard can observe the same phase after adoption.
        Ok(Self {
            native: events::Owned::create(&launch_timing::native_event(name))?,
            immersive: events::Owned::create(&launch_timing::immersive_event(name))?,
            verified: events::Owned::create(name)?,
            pending: events::Owned::open_for_signal(&launch_timing::pending_event(name)),
            runtime: events::Owned::open_for_signal(&launch_timing::app_runtime_event(name)),
        })
    }
}

/// Our UWP host and the thread it runs on.
struct OwnHost {
    registered: mpsc::Receiver<()>,
    ready: mpsc::Receiver<uwp_host::HostStatus>,
    done: mpsc::Receiver<()>,
}

impl OwnHost {
    fn spawn() -> Result<Self, String> {
        let (registered_tx, registered) = mpsc::sync_channel(1);
        // Room for "symbols pending network" and the late answer after it.
        let (ready_tx, ready) = mpsc::sync_channel(2);
        uwp_host::set_network_wait(launch_timing::NETWORK_WAIT);
        let (done_tx, done) = mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("uwp-host".into())
            .spawn(move || {
                // A panic also has to wake the main loop, which sleeps until told of the end.
                let code = std::panic::catch_unwind(|| uwp_host::run_shell_host(registered_tx, ready_tx));
                log::line(&format!("uwp host ended: {code:?}"));
                let _ = done_tx.send(());
                events::wake_main();
            })
            .map_err(|e| format!("uwp host thread: {e}"))?;
        Ok(Self { registered, ready, done })
    }

    /// The host thread ended.
    fn ended_within(&self, limit: Duration) -> bool {
        !matches!(self.done.recv_timeout(limit), Err(mpsc::RecvTimeoutError::Timeout))
    }
}

/// What shows Windows' apps.
enum Apps {
    /// `waiting`: for the network, to fetch its symbols; the shell runs without it meanwhile.
    Own { host: OwnHost, waiting: bool },
    Windows(Runtime),
}

pub fn main() -> i32 {
    let args = match parse() {
        Ok(a) => a,
        Err(e) => {
            log::line(&e);
            return HOST_FAILED;
        }
    };
    if args.quit || args.reload {
        let event = if args.quit { events::QUIT_EVENT } else { events::RELOAD_EVENT };
        return match events::set_existing(event) {
            Ok(()) => CLEAN,
            Err(e) => {
                log::line(&format!("--quit/--reload: no running explorust ({e})"));
                1
            }
        };
    }
    let code = shell(&args);
    log::line(&format!("exit {code}"));
    code
}

fn shell(args: &Args) -> i32 {
    let launched = Instant::now();
    log::line(&format!("start (self-test: {}, ready event: {:?})", args.self_test, args.ready_event));
    // SAFETY: a plain query of the session's shell window.
    if !unsafe { GetShellWindow() }.is_invalid() {
        log::line("another shell owns the shell window: exiting");
        return OTHER_SHELL;
    }
    components::log_panics();
    let made = events::Owned::create(events::QUIT_EVENT).and_then(|q| {
        Ok((q, events::Owned::create(events::RELOAD_EVENT)?, events::Owned::create_auto()?))
    });
    let (quit, reload, wake) = match made {
        Ok(q) => q,
        Err(e) => {
            log::line(&e);
            return HOST_FAILED;
        }
    };
    let _wake_guard = events::MainWakeGuard::register(&wake);
    if components::parts_off().iter().any(|line| line == "render-stats") {
        render::Device::trace(log::line);
    }
    render::Device::on_device_lost(|error| {
        log::line(&format!("graphics device lost: {error}"));
        GRAPHICS_LOST.store(true, Ordering::Release);
        events::wake_main();
    });
    let postponed = events::Owned::create(&launch_timing::reload_postponed_event(std::process::id()))
        .inspect_err(|error| log::line(&format!("reload postponed event: {error}")))
        .ok();
    let exits = ExitRequests { quit, reload, wake, postponed };
    let _reload_capability = events::Owned::create(&launch_timing::reload_preserves_files_event(std::process::id()))
        .inspect_err(|error| log::line(&format!("reload capability: {error}")))
        .ok();
    let offered = args.ready_event.as_deref()
        .and_then(|name| events::Owned::open_for_signal(&launch_timing::staged_event(name)));
    let negotiated = offered.is_some();
    let staged = args.ready_event.as_deref().filter(|_| args.staged_ready || negotiated);
    let phases = match staged.map(PhaseEvents::open).transpose() {
        Ok(phases) => phases,
        Err(e) => {
            log::line(&format!("readiness events: {e}"));
            return HOST_FAILED;
        }
    };
    if let Some(event) = offered && let Err(e) = event.signal() {
        log::line(&format!("staged readiness negotiation: {e}"));
        return HOST_FAILED;
    }
    if let Some(pid) = args.guard {
        guardwatch::spawn(pid, staged.map(str::to_string));
    }
    if let Err(e) = uwp_host::configure_dpi_awareness() {
        log::line(&format!("process DPI: {e}"));
        return HOST_FAILED;
    }
    let app_list_init = app_list::start();
    let own = match (!args.app_runtime).then(OwnHost::spawn).transpose() {
        Ok(own) => own,
        Err(e) => {
            log::line(&e);
            return HOST_FAILED;
        }
    };
    // Dark menus and shell views for every part (uxtheme's app mode is process-wide).
    files::dark_mode_for_process();
    minimized::hide();
    if let Some(own) = &own
        && let Err(code) = exits.wait_reply(&own.registered, launch_timing::REGISTRATION, HOST_FAILED, "shell window registration")
    {
        return code;
    }
    app_list_init.wait();
    let awaited = startup::awaited();
    if awaited.smooth {
        taskbar::smooth_starts_with_session();
    }
    components::spawn_parts(false);
    actions::spawn();
    keyhost::start();
    if let Err(code) = exits.wait_parts(false) {
        return code;
    }
    if let Some(guard) = reopen::guard_stamp(guardwatch::pid()) {
        match reopen::take(&log::dir(), guard) {
            Ok(folders) if !folders.is_empty() => {
                log::line(&format!("reload: reopening {} Files windows", folders.len()));
                files::reopen_folders(folders);
            }
            Ok(_) => {}
            Err(error) => log::line(&format!("reload: could not read Files windows: {error}")),
        }
    }
    log::line(&format!("native desktop ready in {} ms", launched.elapsed().as_millis()));
    components::spawn_watchdog(false);
    if let Some(phases) = &phases {
        signal(&phases.native, "native ready");
    }
    welcome_screen::end_when_drawn(awaited);
    components::spawn_deferred();
    let mut startup = SessionStartup::default();
    if args.guard.is_some() && !negotiated {
        // Earlier guards either leave startup to the shell or launch a single unobserved runner.
        match std::env::current_exe() {
            Ok(exe) => startup.desktop_ready(&exe),
            Err(e) => log::line(&format!("session startup claim unacknowledged: {e}. Will retry on reload.")),
        }
    }
    let legacy_ready_sent = launch_timing::legacy_ready_at_native(args.guard.is_some(), phases.is_some(), args.self_test)
        && signal_legacy_ready(args.ready_event.as_deref());
    // Without a guard nobody falls back; a guard must have offered the event it waits on.
    let offers = |event: fn(&PhaseEvents) -> bool| phases.as_ref().map_or(args.ready_event.is_none(), event);
    let can_defer = offers(|phases| phases.pending.is_some());
    let can_replace = offers(|phases| phases.runtime.is_some());
    let started = match own {
        None => start_windows_host(&exits, phases.as_ref(), None, "left out as asked"),
        Some(own) => match exits.wait_reply(&own.ready, launch_timing::HOST, HOST_FAILED, "immersive host startup") {
            Ok(uwp_host::HostStatus::Ready) => {
                log::line("uwp host ready");
                start_immersive_parts(&exits).map(|()| Apps::Own { host: own, waiting: false })
            }
            Ok(uwp_host::HostStatus::SymbolsPending(e)) if can_replace => {
                uwp_host::release_waiting_host();
                start_windows_host(&exits, phases.as_ref(), Some(own), &format!("no network for its symbols: {e}"))
            }
            Ok(uwp_host::HostStatus::SymbolsPending(e)) if can_defer => {
                log::line(&format!(
                    "uwp host waits for the network ({e}): running without it (UWP app frames, Settings, \
                     the notification center and quick settings, Win+V and Win+.); this Windows build stays unverified"
                ));
                Ok(Apps::Own { host: own, waiting: true })
            }
            Ok(uwp_host::HostStatus::Failed { error, untouched: true }) if can_replace => {
                start_windows_host(&exits, phases.as_ref(), Some(own), &error)
            }
            Ok(uwp_host::HostStatus::SymbolsPending(error) | uwp_host::HostStatus::Failed { error, .. }) => {
                log::line(&format!("uwp host failed: {error}"));
                Err(shutdown(HOST_FAILED))
            }
            Err(code) => Err(code),
        },
    };
    let mut apps = match started {
        Ok(apps) => apps,
        Err(code) => return code,
    };
    // Only our own host, up, says something about this Windows build.
    let verified = matches!(apps, Apps::Own { waiting: false, .. });
    if let Some(phases) = &phases {
        match &apps {
            Apps::Own { waiting: false, .. } => _ = signal(&phases.immersive, "immersive ready"),
            Apps::Own { waiting: true, .. } => _ = phases.pending.as_ref().map(|event| signal(event, "symbols pending network")),
            Apps::Windows(_) => {}
        }
    }
    // No self-test and no verdict while the host waits: the guard keeps this build unverified.
    let shown = match &apps {
        Apps::Own { waiting, .. } if !args.self_test || *waiting => Ok(Ok(())),
        _ => self_test(&exits),
    };
    match (shown, &apps) {
        (Ok(Ok(())), _) => {}
        (Ok(Err(e)), Apps::Own { .. }) => {
            log::line(&format!("self-test failed: {e}"));
            return shutdown(SELF_TEST_FAILED);
        }
        (Ok(Err(e)), Apps::Windows(_)) => {
            problem::report(format!("no app shows through Windows' {WINDOWS_HOST}: {e}"));
            return exits.requested(0).unwrap_or_else(|| shutdown(PROBLEM));
        }
        (Err(code), _) => return code,
    }
    if let Some(code) = exits.requested(0) {
        return code;
    }
    if phases.is_none() && !legacy_ready_sent && verified {
        signal_legacy_ready(args.ready_event.as_deref());
    }
    let settled = !matches!(apps, Apps::Own { waiting: true, .. });
    let verdict_signalled = settled && phases.as_ref().is_none_or(|phases| signal(&phases.verified, "build verdict"));
    // Setup and the switch know this shell by PID, whatever protocol its guard uses: the same
    // verdict for them, or the word that the shell holds the session without one.
    let by_pid = match verified {
        true if verdict_signalled => Some((launch_timing::build_verdict_event(std::process::id()), "setup build verdict")),
        true => None,
        false => Some((launch_timing::symbols_pending_pid_event(std::process::id()), "build left unverified")),
    };
    let _by_pid = by_pid.filter(|_| args.guard.is_some()).and_then(|(name, label)| {
        events::Owned::create(&name)
            .inspect(|event| { signal(event, label); })
            .inspect_err(|error| log::line(&format!("{label}: {error}")))
            .ok()
    });
    crate::welcome::spawn();
    compact_heap();
    loop {
        if let Some(code) = exits.requested(0) {
            return code;
        }
        match &mut apps {
            Apps::Own { host, waiting } => {
                match host.ready.try_recv() {
                    Ok(uwp_host::HostStatus::Ready) if *waiting => {
                        log::line(&format!("uwp host ready after the network came back, {} s after start", launched.elapsed().as_secs()));
                        *waiting = false;
                        if let Err(code) = start_immersive_parts(&exits) {
                            return code;
                        }
                        compact_heap();
                    }
                    Ok(uwp_host::HostStatus::Failed { error, .. }) => {
                        log::line(&format!("uwp host failed: {error}"));
                        return exits.replace_host();
                    }
                    _ => {}
                }
                if host.ended_within(Duration::ZERO) {
                    log::line("uwp host thread ended: stopping");
                    return exits.replace_host();
                }
                let wait_ms = if *waiting {
                    1000
                } else {
                    windows::Win32::System::Threading::INFINITE
                };
                exits.wait_any(None, wait_ms);
            }
            Apps::Windows(runtime) => {
                if let Some(code) = runtime.exited() {
                    problem::report(format!("Windows' {WINDOWS_HOST} ended, code {code:#x}"));
                    continue;
                }
                exits.wait_any(Some(runtime.process_handle()), windows::Win32::System::Threading::INFINITE);
            }
        }
    }
}

/// Releases temporary graphics staging buffers and compacts the process heap once startup peaks
/// end. The other heaps belong to DLLs, which may destroy them or use them under their own lock.
fn compact_heap() {
    use windows::Win32::System::Memory::{GetProcessHeap, HEAP_FLAGS, HeapCompact};
    render::Device::trim_shared();
    // SAFETY: the process heap is serialized and lives as long as the process.
    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            let _ = HeapCompact(heap, HEAP_FLAGS(0));
        }
    }
}

/// Windows' app host in the place of ours, which failed (`why`) before it touched this process, or
/// was never started. When it fails too, that is a problem and Explorer takes the session.
fn start_windows_host(exits: &ExitRequests, phases: Option<&PhaseEvents>, own: Option<OwnHost>, why: &str) -> Result<Apps, i32> {
    log::line(&format!("own uwp host out ({why}): starting Windows' {WINDOWS_HOST}"));
    if let Some(event) = phases.and_then(|phases| phases.runtime.as_ref()) {
        signal(event, "app runtime");
    }
    let failed = |error: String| {
        problem::report(format!("no app host starts: {why}; Windows' {WINDOWS_HOST}: {error}"));
        exits.requested(0).unwrap_or_else(|| shutdown(PROBLEM))
    };
    // Its thread gives the desktop window back as it ends.
    if own.is_some_and(|own| !own.ended_within(Duration::from_secs(5))) {
        return Err(failed("our own host did not end".into()));
    }
    let (tx, rx) = mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new().name("app-runtime".into()).spawn(move || {
        // Dropped, and the process with it, when nobody waits for the answer any more.
        let _ = tx.send(Runtime::start(launch_timing::RUNTIME));
    });
    if let Err(e) = spawned {
        return Err(failed(format!("thread: {e}")));
    }
    let limit = launch_timing::RUNTIME + launch_timing::RUNTIME_END;
    let runtime = match exits.wait_reply(&rx, limit, PROBLEM, "the start of Windows' app host")? {
        Ok(runtime) => runtime,
        Err(e) => return Err(failed(e)),
    };
    start_immersive_parts(exits)?;
    Ok(Apps::Windows(runtime))
}

/// Opens an app and waits for its window: `Err` is an exit code, the inner one a failed test.
fn self_test(exits: &ExitRequests) -> Result<Result<(), String>, i32> {
    let (tx, rx) = mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new().name("self-test".into()).spawn(move || {
        let _ = tx.send(selftest::run());
    });
    if let Err(e) = spawned {
        return Ok(Err(format!("thread: {e}")));
    }
    let shown = exits.wait_reply(&rx, launch_timing::SELF_TEST, SELF_TEST_FAILED, "self-test")?;
    Ok(shown.map(|(app, ms)| log::line(&format!("self-test passed: {app} frame shown in {ms} ms"))))
}

/// The parts that need the UWP host: today the notification center and quick settings.
fn start_immersive_parts(exits: &ExitRequests) -> Result<(), i32> {
    components::spawn_parts(true);
    exits.wait_parts(true)?;
    components::spawn_watchdog(true);
    Ok(())
}

fn signal_legacy_ready(name: Option<&str>) -> bool {
    let Some(name) = name else { return false };
    match events::set_existing(name) {
        Ok(()) => true,
        Err(e) => {
            log::line(&format!("ready event: {e}"));
            false
        }
    }
}

fn signal(event: &events::Owned, phase: &str) -> bool {
    event.signal().inspect_err(|e| log::line(&format!("{phase} event: {e}"))).is_ok()
}

struct ExitRequests {
    quit: events::Owned,
    reload: events::Owned,
    wake: events::Owned,
    postponed: Option<events::Owned>,
}

impl ExitRequests {
    fn wait_any(&self, extra: Option<windows::Win32::Foundation::HANDLE>, timeout_ms: u32) {
        if let Some(extra) = extra {
            let handles = [self.quit.handle(), self.reload.handle(), self.wake.handle(), extra];
            let _ = events::wait_any(&handles, timeout_ms);
        } else {
            let handles = [self.quit.handle(), self.reload.handle(), self.wake.handle()];
            let _ = events::wait_any(&handles, timeout_ms);
        }
    }

    fn wait_parts(&self, immersive: bool) -> Result<(), i32> {
        let started = Instant::now();
        let parts = components::enabled(immersive);
        loop {
            if let Some(code) = self.requested(0) {
                return Err(code);
            }
            let missing: Vec<_> = parts.iter().map(|(_, owner)| *owner)
                .filter(|&owner| !components::ready(owner)).map(bus::Owner::name).collect();
            if missing.is_empty() {
                return Ok(());
            }
            if started.elapsed() >= launch_timing::PARTS {
                problem::report(format!("the {} part did not answer within {} s", missing.join(", "), launch_timing::PARTS.as_secs()));
                return Err(self.requested(0).unwrap_or_else(|| shutdown(PROBLEM)));
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    fn wait_reply<T>(&self, receiver: &mpsc::Receiver<T>, limit: Duration, failure: i32, phase: &str) -> Result<T, i32> {
        let started = Instant::now();
        loop {
            if let Some(code) = self.requested(0) {
                return Err(code);
            }
            let remaining = limit.saturating_sub(started.elapsed());
            match receiver.recv_timeout(remaining.min(Duration::from_millis(100))) {
                Ok(value) => return Ok(value),
                Err(mpsc::RecvTimeoutError::Timeout) if started.elapsed() < limit => {}
                Err(e) => {
                    let why = format!("{phase} did not finish within {} s: {e}", limit.as_secs());
                    if failure == PROBLEM {
                        problem::report(why);
                        return Err(self.requested(0).unwrap_or_else(|| shutdown(PROBLEM)));
                    }
                    log::line(&why);
                    return Err(shutdown(failure));
                }
            }
        }
    }

    fn requested(&self, wait: u32) -> Option<i32> {
        let code = if self.quit.wait(wait) {
            log::line("quit requested");
            CLEAN
        } else if GRAPHICS_LOST.load(Ordering::Acquire) {
            return Some(self.recover_graphics());
        } else if self.reload.wait(0) {
            return self.try_reload();
        } else if let Some(why) = problem::take() {
            log::line(&format!("stopping on a problem: {why}"));
            PROBLEM
        } else {
            return None;
        };
        Some(shutdown(code))
    }

    /// The guard starts explorust again, with Windows' app host: the open folders come back.
    fn replace_host(&self) -> i32 {
        restart(HOST_FAILED, &files::prepare_graphics_restart())
    }

    fn recover_graphics(&self) -> i32 {
        // File operations own native dialogs and can finish while the renderer is unavailable.
        let folders = files::prepare_graphics_restart();
        restart(graphics_restart_code(&self.reload), &folders)
    }

    fn try_reload(&self) -> Option<i32> {
        log::line("reload requested");
        if let Some(event) = &self.postponed
            && let Err(error) = event.reset()
        {
            log::line(&format!("reset reload postponed event: {error}"));
        }
        let Some(folders) = files::prepare_reload(FILE_DRAIN_LIMIT, || GRAPHICS_LOST.load(Ordering::Acquire)) else {
            if GRAPHICS_LOST.load(Ordering::Acquire) {
                return Some(self.recover_graphics());
            }
            log::line("reload postponed: accepted file operations still running");
            if let Err(error) = self.reload.reset() {
                log::line(&format!("reset reload event: {error}"));
            }
            if let Some(event) = &self.postponed {
                signal(event, "reload postponed");
            }
            return None;
        };
        Some(restart(RELOAD, &folders))
    }
}

fn graphics_restart_code(reload: &events::Owned) -> i32 {
    if reload.wait(0) {
        RELOAD
    } else {
        launch_timing::GRAPHICS_LOST as i32
    }
}

fn restart(code: i32, folders: &[String]) -> i32 {
    let code = shutdown(code);
    if let Some(guard) = reopen::guard_stamp(guardwatch::pid()) {
        match reopen::save(&log::dir(), guard, folders) {
            Ok(()) if !folders.is_empty() => log::line(&format!("restart: saved {} Files windows", folders.len())),
            Ok(()) => {}
            Err(error) => log::line(&format!("restart: could not save Files windows: {error}")),
        }
    }
    code
}

fn shutdown(code: i32) -> i32 {
    keyhost::stop();
    wallpaper::release(std::process::id());
    components::shutdown_all();
    if code != RELOAD && code != launch_timing::GRAPHICS_LOST as i32 {
        minimized::restore();
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphics_recovery_uses_the_pending_reload_after_draining() {
        let reload = events::Owned::create(&format!(
            r"Local\explorust-test-graphics-reload-{}",
            std::process::id(),
        )).unwrap();

        assert_eq!(graphics_restart_code(&reload), launch_timing::GRAPHICS_LOST as i32);
        reload.signal().unwrap();
        assert_eq!(graphics_restart_code(&reload), RELOAD);
    }
}
