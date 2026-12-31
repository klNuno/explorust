//! Owns the shell STA, lifecycle messages, and UWP presentation loop.

use crate::{
    auto_present,
    controller::start_immersive_shell_controller,
    fallback_band1,
    presentation_callbacks::{
        probe_frame_fit_to_work_area, probe_frame_set_position, probe_frame_set_presented_window,
        probe_view_wrapper_discovery, probe_view_wrapper_foreground, probe_view_wrapper_readiness,
        probe_view_wrapper_set_frame, probe_view_wrapper_set_size, probe_view_wrapper_uncloak,
        probe_window_discovery, probe_window_layout, probe_window_visibility,
    },
    shell_window::ShellWindowGuard,
};
use std::{
    process::ExitCode,
    time::{Duration, Instant},
};
#[cfg(target_os = "windows")]
use windows::core::Interface;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewEventCallbackResult {
    Success,
    NotImplemented,
}

#[cfg(all(target_os = "windows", feature = "diagnostics"))]
fn terminate_view_event_app(process_id: u32) -> Result<(), String> {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess},
    };

    let process = unsafe { OpenProcess(PROCESS_TERMINATE, false, process_id) }
        .map_err(|error| error.to_string())?;
    let result = unsafe { TerminateProcess(process, 0) }.map_err(|error| error.to_string());
    let _ = unsafe { CloseHandle(process) };
    result
}

#[cfg(all(target_os = "windows", feature = "diagnostics"))]
fn log_view_event_window_state(kind: &str, hwnd: usize) {
    use std::ffi::c_void;
    use windows::Win32::{
        Foundation::{HWND, RECT},
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetParent, GetWindowLongPtrW, GetWindowRect,
            GetWindowThreadProcessId, IsWindowVisible,
        },
    };

    let window = HWND(hwnd as *mut c_void);
    let mut pid = 0;
    let mut rect = RECT::default();
    let mut client = RECT::default();
    // SAFETY: These calls only inspect a live HWND supplied by the view wrapper.
    let tid = unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    let parent = unsafe { GetParent(window) }
        .ok()
        .map(|value| value.0 as usize)
        .unwrap_or_default();
    let style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) } as usize;
    let ex_style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as usize;
    let visible = unsafe { IsWindowVisible(window) }.as_bool();
    let _ = unsafe { GetWindowRect(window, &mut rect) };
    let _ = unsafe { GetClientRect(window, &mut client) };
    hlog!(
        "phase=view-event-window-state kind={kind} hwnd={hwnd:#x} pid={pid} tid={tid} parent={parent:#x} visible={visible} style={style:#x} ex_style={ex_style:#x} rect={rect:?} client={client:?}"
    );
}

/// explorust: what the host tells its embedder about its start. `SymbolsPending` may come first,
/// then `Ready` or `Failed` once the network answers.
#[derive(Debug)]
pub enum HostStatus {
    Ready,
    /// The PDBs could not be fetched because the network is not up: the shell window is
    /// registered and pumped, the controller waits, and the host keeps trying in the background.
    SymbolsPending(String),
    Failed {
        error: String,
        /// Nothing of twinui ran in this process yet: once the host thread has ended, the embedder
        /// can go on without it.
        untouched: bool,
    },
}

/// Asks a host that reported `SymbolsPending` to give its shell window back and end. The fetch
/// goes on in the background, so the next start has its symbols.
#[cfg(target_os = "windows")]
pub fn release_waiting_host() {
    use std::sync::atomic::Ordering;
    RELEASED.store(true, Ordering::Release);
    let raw = WAITING_WINDOW.load(Ordering::Acquire);
    if raw != 0 {
        use windows::Win32::{
            Foundation::{HWND, LPARAM, WPARAM},
            UI::WindowsAndMessaging::PostMessageW,
        };
        // SAFETY: wait_for_symbols clears WAITING_WINDOW before its window is destroyed.
        let _ = unsafe { PostMessageW(Some(HWND(raw as *mut _)), MSG_SYMBOL_WAKE, WPARAM(0), LPARAM(0)) };
    }
}

#[cfg(target_os = "windows")]
static RELEASED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "windows")]
static WAITING_WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
#[cfg(target_os = "windows")]
const MSG_HOST_WAKE: u32 = 0x8071;
/// The host loop's timer on the shell window: the next pass that is due, or a wake that got lost.
#[cfg(target_os = "windows")]
const HOST_TIMER: usize = 0x71;
#[cfg(target_os = "windows")]
const LOST_WAKE_MS: u32 = 2_000;
#[cfg(target_os = "windows")]
const MSG_SYMBOL_WAKE: u32 = 0x8073;

#[cfg(target_os = "windows")]
#[derive(Default)]
struct HostReadiness {
    ready: Option<std::sync::mpsc::SyncSender<HostStatus>>,
    registered: Option<std::sync::mpsc::SyncSender<()>>,
    /// The embedder handles `SymbolsPending`; otherwise a network outage fails the start.
    defer: bool,
}

#[cfg(target_os = "windows")]
impl HostReadiness {
    fn ready(&mut self) {
        // explorust: the startup deadline is over; later lookups get a plain try.
        crate::symbols::set_network_wait(std::time::Duration::ZERO);
        if let Some(sender) = self.ready.take() {
            hlog!("phase=host-ready result=signalled");
            let _ = sender.send(HostStatus::Ready);
        }
    }

    fn failed(&mut self, phase: &'static str, error: impl std::fmt::Display) {
        hlog!("phase={phase} result=failed error={error}");
        if let Some(sender) = self.ready.take() {
            let untouched = matches!(phase, "host-com" | "host-symbols");
            let _ = sender.send(HostStatus::Failed { error: format!("{phase}: {error}"), untouched });
        }
    }

    fn pending(&mut self, error: impl std::fmt::Display) {
        hlog!("phase=host-symbols result=pending-network error={error}");
        if let Some(sender) = &self.ready {
            let _ = sender.try_send(HostStatus::SymbolsPending(error.to_string()));
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for HostReadiness {
    fn drop(&mut self) {
        if let Some(sender) = self.ready.take() {
            let _ = sender.send(HostStatus::Failed {
                error: "UWP shell host exited before ready".into(),
                untouched: false,
            });
        }
    }
}

#[cfg(target_os = "windows")]
pub fn configure_dpi_awareness() -> Result<(), String> {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };

    // SAFETY: Callers invoke this before creating any HWND in this process.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
        .map_err(|error| error.to_string())?;
    hlog!("phase=SetProcessDpiAwarenessContext result=per-monitor-v2");
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn run_host(pump_messages: bool) -> ExitCode {
    run_host_with_parent(
        pump_messages,
        None,
        true,
        false,
        true,
        None,
        None,
        HostReadiness::default(),
    )
}

/// Diagnostic variant that publishes the ImmersiveShellBroker class.
#[cfg(all(target_os = "windows", feature = "diagnostics"))]
pub fn run_host_with_broker(pump_messages: bool) -> ExitCode {
    run_host_with_parent(
        pump_messages,
        None,
        true,
        true,
        true,
        None,
        None,
        HostReadiness::default(),
    )
}

/// Diagnostic fixture for comparing broker publication without AutoPresent.
#[cfg(all(target_os = "windows", feature = "diagnostics"))]
pub fn run_host_without_auto_present(publish_broker: bool) -> ExitCode {
    run_host_with_parent(
        true,
        None,
        true,
        publish_broker,
        false,
        None,
        None,
        HostReadiness::default(),
    )
}

/// Runs the regular controller with a local view-event listener and no polling.
#[cfg(all(target_os = "windows", feature = "diagnostics"))]
pub fn run_host_view_events(app_id: String) -> ExitCode {
    run_host_with_parent(
        true,
        None,
        true,
        false,
        false,
        Some(ViewEventCallbackResult::Success),
        Some(app_id),
        HostReadiness::default(),
    )
}

/// Runs the view-event probe while returning E_NOTIMPL from its callback.
/// twinui.pcshell then skips ConnectedStandbyHelper::HandleViewCreated.
#[cfg(all(target_os = "windows", feature = "diagnostics"))]
pub fn run_host_view_events_fail_callback() -> ExitCode {
    run_host_with_parent(
        true,
        None,
        true,
        false,
        false,
        Some(ViewEventCallbackResult::NotImplemented),
        Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_string()),
        HostReadiness::default(),
    )
}

/// Short-lived controller test for an injected RuntimeBroker diagnostic DLL.
/// The caller must first stop Explorer so this process can own GetShellWindow.
/// No band redirection, component filtering, or AutoPresent is installed.
#[cfg(all(target_os = "windows", feature = "diagnostics"))]
pub fn run_runtimebroker_controller_probe(log_path: &std::path::Path) -> u32 {
    use std::{
        fs::OpenOptions,
        io::Write,
        time::{Duration, Instant},
    };
    use windows::Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, KillTimer, MSG, SetTimer, TranslateMessage, WM_TIMER,
        },
    };

    let log = |phase: &str| {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log_path) {
            let _ = writeln!(file, "phase={phase}");
        }
    };
    log("runtimebroker-host-enter");
    let Some(shell_window) = ShellWindowGuard::register() else {
        log("runtimebroker-shell-window-failed");
        return 1;
    };
    log("runtimebroker-shell-window-ready");
    // SAFETY: This dedicated remote thread balances COM initialization below.
    if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
        log("runtimebroker-com-failed");
        return 2;
    }
    log("runtimebroker-controller-starting");
    let controller = match start_immersive_shell_controller(false, false, false) {
        Ok(controller) => controller,
        Err(error) => {
            log(&format!("runtimebroker-controller-failed error={error}"));
            // SAFETY: Balances this thread's successful COM initialization.
            unsafe { CoUninitialize() };
            return 3;
        }
    };
    log("runtimebroker-controller-ready");
    // SAFETY: This thread owns the shell window and pumps its message queue.
    if unsafe { SetTimer(Some(shell_window.window), 0x72, 250, None) } == 0 {
        log("runtimebroker-timer-failed");
        drop(controller);
        unsafe { CoUninitialize() };
        return 4;
    }
    let deadline = Instant::now() + Duration::from_secs(45);
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        if message.hwnd == shell_window.window
            && message.message == WM_TIMER
            && message.wParam.0 == 0x72
        {
            if Instant::now() >= deadline {
                break;
            }
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    let _ = unsafe { KillTimer(Some(shell_window.window), 0x72) };
    log("runtimebroker-controller-stopping");
    drop(controller);
    // SAFETY: Balances this thread's successful COM initialization.
    unsafe { CoUninitialize() };
    log("runtimebroker-controller-stopped");
    0
}

/// Runs the shell controller on an STA owned by the main Nickel process.
#[cfg(target_os = "windows")]
pub fn run_embedded_host(
    ready: std::sync::mpsc::SyncSender<HostStatus>,
    configure_process_dpi: bool,
) -> ExitCode {
    run_host_with_parent(
        true,
        None,
        configure_process_dpi,
        false,
        true,
        None,
        None,
        HostReadiness { ready: Some(ready), registered: None, defer: false },
    )
}

/// The process configured DPI before starting the STA. Its UI can start as soon as the
/// host owns the shell window, while the controller and its symbols are still loading.
#[cfg(target_os = "windows")]
pub fn run_shell_host(
    registered: std::sync::mpsc::SyncSender<()>,
    ready: std::sync::mpsc::SyncSender<HostStatus>,
) -> ExitCode {
    run_host_with_parent(
        true,
        None,
        false,
        false,
        true,
        None,
        None,
        HostReadiness { ready: Some(ready), registered: Some(registered), defer: true },
    )
}

/// Runs the shell controller for a Nickel process. The open process handle
/// prevents PID reuse from making an orphaned host appear owned by Nickel.
#[cfg(target_os = "windows")]
pub fn run_managed_host(parent_pid: u32) -> ExitCode {
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};

    if parent_pid == 0 {
        hlog!("phase=host-parent error=invalid-pid");
        return ExitCode::FAILURE;
    }
    // SAFETY: Windows validates the PID and requested right. The handle is
    // kept open until the host stops, then closed by ParentHandle::drop.
    let parent = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) } {
        Ok(handle) => ParentHandle(handle),
        Err(error) => {
            hlog!("phase=host-parent error={error}");
            return ExitCode::FAILURE;
        }
    };
    run_host_with_parent(
        true,
        Some(parent),
        true,
        false,
        true,
        None,
        None,
        HostReadiness::default(),
    )
}

#[cfg(target_os = "windows")]
struct ParentHandle(windows::Win32::Foundation::HANDLE);

#[cfg(target_os = "windows")]
impl ParentHandle {
    fn exited(&self) -> bool {
        use windows::Win32::{Foundation::WAIT_TIMEOUT, System::Threading::WaitForSingleObject};
        // SAFETY: This guard owns a process handle with SYNCHRONIZE access.
        unsafe { WaitForSingleObject(self.0, 0) != WAIT_TIMEOUT }
    }
}

#[cfg(target_os = "windows")]
impl Drop for ParentHandle {
    fn drop(&mut self) {
        // SAFETY: This guard owns exactly one open process handle.
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(target_os = "windows")]
enum SymbolWait {
    Fetched,
    Failed(String),
    /// WM_QUIT or the parent process ended.
    Stopped,
    /// The embedder goes on without this host (`release_waiting_host`).
    Released,
}

#[cfg(target_os = "windows")]
enum NextMessage {
    Message,
    Quit,
    ParentExited,
}

#[cfg(target_os = "windows")]
fn next_message(
    parent: Option<&ParentHandle>,
    message: &mut windows::Win32::UI::WindowsAndMessaging::MSG,
) -> NextMessage {
    use windows::Win32::{
        Foundation::WAIT_OBJECT_0,
        System::Threading::INFINITE,
        UI::WindowsAndMessaging::{
            GetMessageW, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW,
            QS_ALLINPUT, WM_QUIT,
        },
    };
    let Some(parent) = parent else {
        // SAFETY: the message structure stays valid through the call.
        return if unsafe { GetMessageW(message, None, 0, 0) }.as_bool() {
            NextMessage::Message
        } else {
            NextMessage::Quit
        };
    };
    loop {
        // SAFETY: PeekMessageW writes into our valid MSG and dispatches sent messages.
        if unsafe { PeekMessageW(message, None, 0, 0, PM_REMOVE) }.as_bool() {
            return if message.message == WM_QUIT {
                NextMessage::Quit
            } else {
                NextMessage::Message
            };
        }
        // SAFETY: parent.0 is a valid SYNCHRONIZE process handle owned for this wait.
        let waited = unsafe {
            MsgWaitForMultipleObjectsEx(Some(&[parent.0]), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if waited == WAIT_OBJECT_0 || parent.exited() {
            return NextMessage::ParentExited;
        }
    }
}

#[cfg(target_os = "windows")]
struct WaitingWindowGuard;

#[cfg(target_os = "windows")]
impl Drop for WaitingWindowGuard {
    fn drop(&mut self) {
        WAITING_WINDOW.store(0, std::sync::atomic::Ordering::Release);
    }
}

#[cfg(target_os = "windows")]
thread_local! {
    static HOST_WAKE_HWND: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static HOST_WAKE_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The UWP window that came to the foreground since the last pass.
    static FRONT_WINDOW: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static TRACKED_WINDOWS: std::cell::RefCell<std::collections::HashSet<usize>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

#[cfg(target_os = "windows")]
struct HostWinEventHooks {
    hooks: [windows::Win32::UI::Accessibility::HWINEVENTHOOK; 4],
}

#[cfg(target_os = "windows")]
impl HostWinEventHooks {
    fn install(window: windows::Win32::Foundation::HWND) -> Self {
        use windows::Win32::UI::{
            Accessibility::SetWinEventHook,
            WindowsAndMessaging::{
                EVENT_OBJECT_CLOAKED, EVENT_OBJECT_CREATE, EVENT_OBJECT_PARENTCHANGE,
                EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND,
                WINEVENT_OUTOFCONTEXT,
            },
        };
        HOST_WAKE_HWND.set(window.0 as isize);
        HOST_WAKE_PENDING.set(false);
        let ranges = [
            (EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW),
            (EVENT_OBJECT_PARENTCHANGE, EVENT_OBJECT_PARENTCHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
            // The first activation of an app Windows started ahead of time.
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        ];
        // SAFETY: out-of-context WinEvent hooks run on this STA thread's message loop and are
        // unhooked on Drop before the window is destroyed.
        let hooks = ranges.map(|(min, max)| unsafe {
            SetWinEventHook(min, max, None, Some(on_host_win_event), 0, 0, WINEVENT_OUTOFCONTEXT)
        });
        Self { hooks }
    }

    fn all_installed(&self) -> bool {
        self.hooks.iter().all(|hook| !hook.is_invalid())
    }
}

#[cfg(target_os = "windows")]
impl Drop for HostWinEventHooks {
    fn drop(&mut self) {
        use windows::Win32::UI::Accessibility::UnhookWinEvent;
        for hook in self.hooks {
            if !hook.is_invalid() {
                // SAFETY: each valid hook was returned by SetWinEventHook on this thread.
                let _ = unsafe { UnhookWinEvent(hook) };
            }
        }
        HOST_WAKE_HWND.set(0);
        HOST_WAKE_PENDING.set(false);
        TRACKED_WINDOWS.with(|tracked| tracked.borrow_mut().clear());
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn on_host_win_event(
    _hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
    event: u32,
    hwnd: windows::Win32::Foundation::HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    use windows::Win32::UI::WindowsAndMessaging::{EVENT_OBJECT_DESTROY, EVENT_SYSTEM_FOREGROUND, OBJID_WINDOW};
    let front = event == EVENT_SYSTEM_FOREGROUND;
    if id_object != OBJID_WINDOW.0 || id_child != 0 || hwnd.is_invalid() || HOST_WAKE_PENDING.get() && !front {
        return;
    }
    let key = hwnd.0 as usize;
    let relevant = if event == EVENT_OBJECT_DESTROY {
        TRACKED_WINDOWS.with(|tracked| tracked.borrow().contains(&key))
    } else {
        auto_present::is_uwp_window_class(hwnd)
            || TRACKED_WINDOWS.with(|tracked| tracked.borrow().contains(&key))
    };
    if !relevant {
        return;
    }
    if front {
        FRONT_WINDOW.set(Some(key));
    }
    if !HOST_WAKE_PENDING.get() {
        ask_host_pass();
    }
}

/// Wakes the host loop on this thread. The message is lost when the post fails or a nested message
/// loop takes it: the timer then brings the pass. Every pass sets that timer again or ends it.
#[cfg(target_os = "windows")]
fn ask_host_pass() {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{PostMessageW, SetTimer},
    };
    let target = HOST_WAKE_HWND.get();
    if target != 0 {
        let target = Some(HWND(target as *mut _));
        // SAFETY: target is this thread's live shell window, cleared before destruction.
        unsafe {
            HOST_WAKE_PENDING.set(SetTimer(target, HOST_TIMER, LOST_WAKE_MS, None) != 0);
            let _ = PostMessageW(target, MSG_HOST_WAKE, WPARAM(0), LPARAM(0));
        }
    }
}

/// explorust: keeps the shell window's queue pumped while a worker fetches the PDBs once the
/// network is back.
#[cfg(target_os = "windows")]
fn wait_for_symbols(window: windows::Win32::Foundation::HWND, parent: Option<&ParentHandle>) -> SymbolWait {
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{DispatchMessageW, MSG, PostMessageW, TranslateMessage},
    };
    WAITING_WINDOW.store(window.0 as isize, Ordering::Release);
    let _guard = WaitingWindowGuard;
    if RELEASED.load(Ordering::Acquire) {
        return SymbolWait::Released;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = std::sync::mpsc::channel();
    let worker_stop = stop.clone();
    let wake_raw = window.0 as isize;
    let spawned = std::thread::Builder::new().name("symbols-background".into()).spawn(move || {
        if let Some(result) = crate::symbols::fetch_in_background(&|| worker_stop.load(Ordering::Relaxed)) {
            let _ = sender.send(result);
        }
        // Always wake the waiting STA so it notices both completion and unexpected exit.
        if WAITING_WINDOW.load(Ordering::Acquire) == wake_raw {
            // SAFETY: PostMessageW safely fails if the window has already gone away.
            let _ = unsafe { PostMessageW(Some(HWND(wake_raw as *mut _)), MSG_SYMBOL_WAKE, WPARAM(0), LPARAM(0)) };
        }
    });
    if let Err(error) = spawned {
        return SymbolWait::Failed(format!("background symbol thread: {error}"));
    }
    let mut message = MSG::default();
    let outcome = loop {
        if RELEASED.load(Ordering::Acquire) {
            break SymbolWait::Released;
        }
        match receiver.try_recv() {
            Ok(Ok(())) => break SymbolWait::Fetched,
            Ok(Err(error)) => break SymbolWait::Failed(error),
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            // The worker sends before it ends unless it was stopped: it panicked.
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                break SymbolWait::Failed("the background symbol fetch ended without an answer".into());
            }
        }
        match next_message(parent, &mut message) {
            NextMessage::Quit | NextMessage::ParentExited => break SymbolWait::Stopped,
            NextMessage::Message => {
                if message.hwnd == window && message.message == MSG_SYMBOL_WAKE {
                    continue;
                }
                // SAFETY: the message structure stays valid through each dispatch.
                unsafe {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
    };
    stop.store(!matches!(outcome, SymbolWait::Released), Ordering::Relaxed);
    outcome
}

#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
fn run_host_with_parent(
    pump_messages: bool,
    parent: Option<ParentHandle>,
    configure_process_dpi: bool,
    publish_broker: bool,
    auto_present: bool,
    trace_view_events: Option<ViewEventCallbackResult>,
    view_event_app: Option<String>,
    mut readiness: HostReadiness,
) -> ExitCode {
    use windows::Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, KillTimer, MSG, SetTimer, TranslateMessage, WM_TIMER,
        },
    };

    let started = Instant::now();
    hlog!(
        "phase=host-start windows={} pid={} auto_present={auto_present}",
        crate::log::windows_build(),
        std::process::id()
    );
    crate::xaml_islands::log_state();
    if configure_process_dpi && let Err(error) = configure_dpi_awareness() {
        hlog!("phase=host-dpi error={error}");
        readiness.failed("host-dpi", error);
        return ExitCode::FAILURE;
    }
    let mut presenter = auto_present::AutoPresent::new();
    // Off by default: no wrapper is keyed by ShellExperienceHost's CoreWindows on 26300 (notify-11),
    // so every try is a 50 MB scan. EXPLORUST_FRAMELESS=1 turns it on for the next trace.
    let mut frameless = std::env::var_os("EXPLORUST_FRAMELESS")
        .is_some_and(|v| v == "1")
        .then(crate::frameless_present::FramelessPresent::default);
    let Some(shell_window) = ShellWindowGuard::register() else {
        readiness.failed("host-shell-window", "shell window registration failed");
        return ExitCode::FAILURE;
    };
    if let Some(sender) = readiness.registered.take() {
        let _ = sender.send(());
    }
    // SAFETY: This thread balances successful COM initialization below.
    if let Err(error) = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok() {
        hlog!("phase=host-com error={error}");
        readiness.failed("host-com", error);
        return ExitCode::FAILURE;
    }
    // explorust: the PDBs first, so a network that is not up yet is told apart from a build whose
    // symbols do not resolve.
    match crate::symbols::ensure_host_symbols() {
        Ok(()) => {}
        Err(crate::symbols::SymbolError::NetworkPending(error)) if readiness.defer => {
            readiness.pending(&error);
            match wait_for_symbols(shell_window.window, parent.as_ref()) {
                SymbolWait::Fetched => hlog!("phase=host-symbols result=fetched; starting the controller"),
                SymbolWait::Failed(error) => {
                    readiness.failed("host-symbols", error);
                    unsafe { CoUninitialize() };
                    return ExitCode::FAILURE;
                }
                SymbolWait::Released => {
                    hlog!("phase=host-symbols result=released; the fetch goes on in the background");
                    unsafe { CoUninitialize() };
                    return ExitCode::SUCCESS;
                }
                SymbolWait::Stopped => {
                    hlog!("phase=host-symbols result=stopped before the network came back");
                    unsafe { CoUninitialize() };
                    return ExitCode::SUCCESS;
                }
            }
        }
        Err(error) => {
            readiness.failed("host-symbols", error);
            unsafe { CoUninitialize() };
            return ExitCode::FAILURE;
        }
    }
    let redirect = match fallback_band1::FallbackBandRedirect::install() {
        Ok(redirect) => redirect,
        Err(error) => {
            hlog!("phase=host-band-redirect error={error}");
            readiness.failed("host-band-redirect", error);
            unsafe { CoUninitialize() };
            return ExitCode::FAILURE;
        }
    };
    hlog!("phase=host-band-redirect result=installed");
    // explorust: optional, Win+V and Win+. need it; the shell runs without it.
    let appframe_redirect = match crate::appframe_band::AppFrameBandRedirect::install() {
        Ok(redirect) => {
            hlog!("phase=host-appframe-redirect result=installed");
            Some(redirect)
        }
        Err(error) => {
            hlog!("phase=host-appframe-redirect error={error}");
            None
        }
    };
    // explorust: optional, SmartScreen's dialog needs it; the shell runs without it.
    let frame_factory_redirect = match crate::frame_factory_host::FrameFactoryRedirect::install() {
        Ok(redirect) => {
            hlog!("phase=host-frame-factory-redirect result=installed");
            Some(redirect)
        }
        Err(error) => {
            hlog!("phase=host-frame-factory-redirect error={error}");
            None
        }
    };
    // explorust: optional, the notification center stays open with it; the shell runs without it.
    let lightdismiss_redirect = match crate::lightdismiss_band::LightDismissBandRedirect::install() {
        Ok(redirect) => {
            hlog!("phase=host-lightdismiss-redirect result=installed");
            Some(redirect)
        }
        Err(error) => {
            hlog!("phase=host-lightdismiss-redirect error={error}");
            None
        }
    };
    let skip_touch_keyboard = skip_touch_keyboard();
    let controller = match start_immersive_shell_controller(false, false, skip_touch_keyboard) {
        Ok(controller) => controller,
        Err(error) => {
            hlog!("phase=host-controller error={error}");
            readiness.failed("host-controller", error);
            drop(redirect);
            unsafe { CoUninitialize() };
            return ExitCode::FAILURE;
        }
    };
    // explorust dev probe, diagnostics builds only: no effect without %LOCALAPPDATA%\explorust\bp.txt.
    #[cfg(all(target_arch = "x86_64", feature = "diagnostics"))]
    crate::breakpoints::arm_from_file();
    #[cfg(feature = "diagnostics")]
    let frame_pool = if trace_view_events.is_some() {
        const IMMERSIVE_APPLICATION_MANAGER: windows_core::GUID =
            windows_core::GUID::from_u128(0x50fdbb99_5c92_495e_9e81_e2c2f48cddae);
        let manager = match unsafe {
            windows::Win32::System::Com::CoCreateInstance::<_, windows::core::IUnknown>(
                &IMMERSIVE_APPLICATION_MANAGER,
                None,
                windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
            )
        } {
            Ok(manager) => manager,
            Err(error) => {
                hlog!("phase=view-event-frame-manager error={error}");
                drop(controller);
                drop(redirect);
                unsafe { CoUninitialize() };
                return ExitCode::FAILURE;
            }
        };
        match crate::frame_service_direct::ensure_frame_pool(&manager) {
            Ok(pool) => {
                hlog!("phase=view-event-frame-pool result=ready");
                Some((manager, pool))
            }
            Err(error) => {
                hlog!("phase=view-event-frame-pool error={error}");
                drop(manager);
                drop(controller);
                drop(redirect);
                unsafe { CoUninitialize() };
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    let broker = if publish_broker {
        match publish_immersive_shell_broker() {
            Ok(broker) => Some(broker),
            Err(error) => {
                hlog!("phase=broker-host error={error}");
                readiness.failed("broker-host", error);
                #[cfg(feature = "diagnostics")]
                drop(frame_pool);
                drop(controller);
                drop(redirect);
                unsafe { CoUninitialize() };
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    #[cfg(feature = "diagnostics")]
    let mut view_event_presentation = None;
    #[cfg(feature = "diagnostics")]
    let view_event_timeout_at = trace_view_events.map(|_| Instant::now() + Duration::from_secs(30));
    #[cfg(feature = "diagnostics")]
    let mut view_event_exit_at = None;
    #[cfg(feature = "diagnostics")]
    let mut view_event_frame_hwnd = None;
    #[cfg(feature = "diagnostics")]
    let mut view_event_foreground_complete = false;
    #[cfg(feature = "diagnostics")]
    let mut view_event_core_hwnd = None;
    #[cfg(feature = "diagnostics")]
    let mut view_event_frame_proxy: Option<windows::core::IUnknown> = None;
    #[cfg(feature = "diagnostics")]
    let mut view_event_app_pid = None;
    #[cfg(feature = "diagnostics")]
    let mut view_event_trace = if let Some(callback_result) = trace_view_events {
        let app_id = view_event_app
            .as_deref()
            .unwrap_or("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
        match crate::view_event_trace::ViewEventTrace::register(callback_result, app_id) {
            Ok(trace) => Some(trace),
            Err(error) => {
                hlog!("phase=view-event-register error={error}");
                None
            }
        }
    } else {
        None
    };
    #[cfg(not(feature = "diagnostics"))]
    let _ = trace_view_events;
    hlog!("phase=host-ready");
    #[cfg(feature = "diagnostics")]
    if trace_view_events.is_some()
        && let Some(app_id) = view_event_app.as_deref()
    {
        let probe = std::env::current_exe()
            .ok()
            .map(|path| path.with_file_name("nickel-windows-app-probe.exe"));
        match probe.and_then(|probe| std::process::Command::new(probe).arg(app_id).spawn().ok()) {
            Some(child) => hlog!("phase=view-event-test-launch pid={}", child.id()),
            None => hlog!("phase=view-event-test-launch error=spawn-failed"),
        }
    }
    #[cfg(feature = "diagnostics")]
    let keep_alive = (broker, controller, redirect, appframe_redirect, frame_factory_redirect, lightdismiss_redirect);
    #[cfg(not(feature = "diagnostics"))]
    let keep_alive = (broker, controller, redirect, appframe_redirect, frame_factory_redirect, lightdismiss_redirect);
    if pump_messages {
        struct AppFrameWakeGuard;
        impl Drop for AppFrameWakeGuard {
            fn drop(&mut self) {
                crate::appframe_band::clear_wake();
            }
        }
        crate::appframe_band::set_wake(shell_window.window, MSG_HOST_WAKE);
        let _appframe_wake = AppFrameWakeGuard;
        let win_hooks = HostWinEventHooks::install(shell_window.window);
        let hooks_ok = win_hooks.all_installed();
        if !hooks_ok {
            hlog!("phase=auto-present warning=SetWinEventHook-incomplete; keeping 250 ms fallback timer");
        }
        hlog!("phase=host-message-loop ready_ms={}", started.elapsed().as_millis());
        readiness.ready();
        // Run the first shell-hook and AutoPresent pass immediately instead of waiting 250 ms.
        let mut shell_hook = crate::shell_hook::ShellHookBridge::new();
        ask_host_pass();
        let mut message = MSG::default();
        loop {
            match next_message(parent.as_ref(), &mut message) {
                NextMessage::Quit => break,
                NextMessage::ParentExited => {
                    hlog!("phase=host-parent result=exited");
                    break;
                }
                NextMessage::Message => {}
            }
            let is_timer = message.hwnd == shell_window.window
                && message.message == WM_TIMER
                && message.wParam.0 == HOST_TIMER;
            let is_wake = message.hwnd == shell_window.window && message.message == MSG_HOST_WAKE;
            if is_timer || is_wake {
                HOST_WAKE_PENDING.set(false);
                if parent.as_ref().is_some_and(ParentHandle::exited) {
                    hlog!("phase=host-parent result=exited");
                    break;
                }
                #[cfg(feature = "diagnostics")]
                if view_event_exit_at.is_some_and(|deadline| Instant::now() >= deadline) {
                    if let Some(process_id) = view_event_app_pid {
                        match terminate_view_event_app(process_id) {
                            Ok(()) => hlog!(
                                "phase=view-event-cleanup pid={process_id} result=terminated"
                            ),
                            Err(error) => {
                                hlog!("phase=view-event-cleanup pid={process_id} error={error}")
                            }
                        }
                    }
                    hlog!("phase=view-event-one-shot result=complete");
                    break;
                }
                #[cfg(feature = "diagnostics")]
                if view_event_exit_at.is_none()
                    && view_event_timeout_at.is_some_and(|deadline| Instant::now() >= deadline)
                {
                    if let Some(process_id) = view_event_app_pid {
                        match terminate_view_event_app(process_id) {
                            Ok(()) => hlog!(
                                "phase=view-event-cleanup pid={process_id} result=terminated"
                            ),
                            Err(error) => {
                                hlog!("phase=view-event-cleanup pid={process_id} error={error}")
                            }
                        }
                    }
                    hlog!("phase=view-event-one-shot result=timeout");
                    break;
                }
                shell_hook.tick();
                crate::appframe_band::show_attached_frames();
                if auto_present {
                    let live = presenter.tick(FRONT_WINDOW.take());
                    TRACKED_WINDOWS.with(|tracked| *tracked.borrow_mut() = live);
                    if let Some(frameless) = frameless.as_mut() {
                        frameless.tick();
                    }
                }
                #[cfg(feature = "diagnostics")]
                if let Some(frame) = view_event_trace
                    .as_mut()
                    .and_then(crate::view_event_trace::ViewEventTrace::poll_frame_hwnd)
                {
                    hlog!("phase=view-event-frame-ready hwnd={frame:#x}");
                    view_event_frame_hwnd = Some(frame);
                    log_view_event_window_state("frame", frame);
                    if let Some(core) = view_event_core_hwnd {
                        log_view_event_window_state("core", core);
                    }
                    if view_event_foreground_complete {
                        view_event_exit_at = Some(Instant::now() + Duration::from_secs(10));
                    }
                }
                #[cfg(feature = "diagnostics")]
                if let Some((
                    wrapper,
                    interface,
                    cloak_interface,
                    frame_window_interface,
                    hwnd,
                    process_id,
                )) = view_event_trace
                    .as_mut()
                    .and_then(crate::view_event_trace::ViewEventTrace::poll_core_target)
                {
                    hlog!("phase=view-event-core-ready interface={interface:#x} hwnd={hwnd:#x}");
                    view_event_core_hwnd = Some(hwnd);
                    view_event_app_pid = Some(process_id);
                    match probe_view_wrapper_discovery(interface, hwnd) {
                        Ok(()) => {
                            hlog!("phase=view-event-discovery result=called");
                            view_event_presentation = Some((
                                wrapper,
                                interface,
                                cloak_interface,
                                frame_window_interface,
                                hwnd,
                                process_id,
                            ));
                        }
                        Err(error) => hlog!("phase=view-event-discovery error={error}"),
                    }
                }
                #[cfg(feature = "diagnostics")]
                if let Some((
                    wrapper,
                    interface,
                    cloak_interface,
                    frame_window_interface,
                    hwnd,
                    process_id,
                )) = view_event_presentation
                {
                    if view_event_frame_proxy.is_none() {
                        let app_id = view_event_app.as_deref().unwrap_or_default();
                        let acquired = match frame_pool.as_ref() {
                            Some((_, pool)) => pool.acquire_frame(app_id),
                            None => Err("frame pool unavailable".to_string()),
                        };
                        match acquired {
                            Ok(proxy) => {
                                hlog!("phase=view-event-get-frame result=called");
                                view_event_frame_proxy = Some(proxy);
                            }
                            Err(error) => hlog!("phase=view-event-get-frame error={error}"),
                        }
                    }
                    if let Some(proxy) = view_event_frame_proxy.as_ref() {
                        let app_id = view_event_app.as_deref().unwrap_or_default();
                        match probe_frame_set_presented_window(
                            proxy.as_raw() as usize,
                            hwnd,
                            app_id,
                        ) {
                            Ok(frame_hwnd) => {
                                hlog!(
                                    "phase=view-event-set-presented-window frame={frame_hwnd:#x} core={hwnd:#x} result=called"
                                );
                                match probe_view_wrapper_set_frame(
                                    frame_window_interface,
                                    frame_hwnd,
                                ) {
                                    Ok(()) => hlog!(
                                        "phase=view-event-set-frame hwnd={frame_hwnd:#x} result=called"
                                    ),
                                    Err(error) => hlog!(
                                        "phase=view-event-set-frame hwnd={frame_hwnd:#x} error={error}"
                                    ),
                                }
                                match probe_frame_set_position(proxy.as_raw() as usize) {
                                    Ok(()) => {}
                                    Err(error) => hlog!(
                                        "phase=view-event-set-position hwnd={hwnd:#x} error={error}"
                                    ),
                                }
                                match probe_frame_fit_to_work_area(proxy.as_raw() as usize) {
                                    Ok(()) => hlog!(
                                        "phase=view-event-fit-frame hwnd={frame_hwnd:#x} result=called"
                                    ),
                                    Err(error) => hlog!(
                                        "phase=view-event-fit-frame hwnd={frame_hwnd:#x} error={error}"
                                    ),
                                }
                                match probe_view_wrapper_set_size(wrapper, frame_hwnd) {
                                    Ok(()) => {}
                                    Err(error) => hlog!(
                                        "phase=view-event-set-size hwnd={hwnd:#x} error={error}"
                                    ),
                                }
                            }
                            Err(error) => {
                                hlog!("phase=view-event-set-presented-window error={error}")
                            }
                        }
                    }
                    match probe_view_wrapper_readiness(interface, hwnd) {
                        Ok(()) => hlog!("phase=view-event-readiness result=called"),
                        Err(error) => hlog!("phase=view-event-readiness error={error}"),
                    }
                    match probe_view_wrapper_uncloak(cloak_interface) {
                        Ok(()) => {
                            hlog!(
                                "phase=view-event-uncloak hwnd={hwnd:#x} pid={process_id} result=called"
                            );
                            let app_id = view_event_app.as_deref().unwrap_or_default();
                            let frame = crate::auto_present::frame_window_for_app(app_id);
                            let parent = unsafe {
                                windows::Win32::UI::WindowsAndMessaging::GetParent(
                                    windows::Win32::Foundation::HWND(hwnd as *mut _),
                                )
                            }
                            .ok()
                            .map(|window| window.0 as usize)
                            .unwrap_or_default();
                            hlog!(
                                "phase=view-event-frame-state app={app_id} frame={frame:?} core={hwnd:#x} parent={parent:#x}"
                            );
                            hlog!(
                                "phase=view-event-frame-windows values={:?}",
                                crate::auto_present::frame_windows()
                            );
                            match probe_view_wrapper_foreground(cloak_interface) {
                                Ok(()) => {
                                    hlog!(
                                        "phase=view-event-foreground hwnd={hwnd:#x} result=called"
                                    );
                                }
                                Err(error) => hlog!(
                                    "phase=view-event-foreground hwnd={hwnd:#x} error={error}"
                                ),
                            }
                            view_event_presentation = None;
                            view_event_foreground_complete = true;
                            if frame.is_some() || view_event_frame_hwnd.is_some() {
                                view_event_exit_at = Some(Instant::now() + Duration::from_secs(10));
                            }
                        }
                        Err(error) => {
                            hlog!(
                                "phase=view-event-uncloak hwnd={hwnd:#x} pid={process_id} error={error}"
                            )
                        }
                    }
                }
                let now = Instant::now();
                let mut next_ms: Option<u32> = None;
                let mut want = |ms: u32| {
                    next_ms = Some(match next_ms {
                        Some(current) => current.min(ms),
                        None => ms,
                    });
                };
                if !hooks_ok
                    || shell_hook.active()
                    || crate::appframe_band::has_active_pending()
                    || (auto_present && frameless.is_some())
                {
                    want(250);
                }
                if auto_present
                    && let Some(ms) = presenter.next_tick_ms(now)
                {
                    want(ms);
                }
                #[cfg(feature = "diagnostics")]
                if view_event_trace.is_some()
                    || view_event_exit_at.is_some()
                    || view_event_timeout_at.is_some()
                {
                    want(250);
                }
                // SAFETY: this thread owns shell_window.window and consumes its timer above.
                unsafe {
                    match next_ms {
                        Some(ms) => _ = SetTimer(Some(shell_window.window), HOST_TIMER, ms, None),
                        // Asked for during this pass: its wake may be lost too, and the timer is the way back.
                        None if HOST_WAKE_PENDING.get() => {}
                        None => _ = KillTimer(Some(shell_window.window), HOST_TIMER),
                    }
                }
                continue;
            }
            if message.hwnd == shell_window.window && message.message == 0x806c {
                match switch_settings_view_in_host() {
                    Ok(()) => hlog!("phase=host-switch-settings result=success"),
                    Err(error) => hlog!("phase=host-switch-settings error={error}"),
                }
                continue;
            }
            if message.hwnd == shell_window.window && message.message == 0x806d {
                let wrapper = message.wParam.0;
                let hwnd = message.lParam.0 as usize;
                match probe_window_discovery(wrapper, hwnd) {
                    Ok(()) => hlog!(
                        "phase=host-window-discovery wrapper={wrapper:#x} hwnd={hwnd:#x} result=called"
                    ),
                    Err(error) => hlog!("phase=host-window-discovery error={error}"),
                }
                continue;
            }
            if message.hwnd == shell_window.window && message.message == 0x806e {
                let wrapper = message.wParam.0;
                let hwnd = message.lParam.0 as usize;
                match probe_window_visibility(wrapper, hwnd) {
                    Ok(()) => hlog!(
                        "phase=host-window-visible wrapper={wrapper:#x} hwnd={hwnd:#x} result=called"
                    ),
                    Err(error) => hlog!("phase=host-window-visible error={error}"),
                }
                continue;
            }
            if message.hwnd == shell_window.window && message.message == 0x806f {
                let wrapper = message.wParam.0;
                let hwnd = message.lParam.0 as usize;
                match probe_window_layout(wrapper, hwnd) {
                    Ok(()) => hlog!(
                        "phase=host-window-layout wrapper={wrapper:#x} hwnd={hwnd:#x} result=called"
                    ),
                    Err(error) => hlog!("phase=host-window-layout error={error}"),
                }
                continue;
            }
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        hlog!("phase=host-message-loop result=ended");
        // SAFETY: Cancel the timer before the window guard destroys its HWND.
        let _ = unsafe { KillTimer(Some(shell_window.window), HOST_TIMER) };
    } else {
        // The one-shot probe kept this thread blocked during activation.
        loop {
            std::thread::park();
        }
    }
    drop(keep_alive);
    #[cfg(feature = "diagnostics")]
    drop(frame_pool);
    // SAFETY: COM references are released before leaving this apartment.
    unsafe { CoUninitialize() };
    ExitCode::SUCCESS
}

/// explorust: whether the controller skips twinui's TouchKeyboardExperienceManager component
/// (emoji panel, clipboard view, voice typing). `EXPLORUST_UWP_TOUCH_KEYBOARD=0` skips it,
/// `1` creates it. Created by default since uwp-3: on 26300.9974 with explorust as the shell it
/// starts TextInputHost and nothing broke (the panels themselves did not show yet).
#[cfg(target_os = "windows")]
fn skip_touch_keyboard() -> bool {
    match std::env::var("EXPLORUST_UWP_TOUCH_KEYBOARD").as_deref() {
        Ok("0") => true,
        Ok("1") => false,
        _ => SKIP_TOUCH_KEYBOARD_DEFAULT,
    }
}

#[cfg(target_os = "windows")]
const SKIP_TOUCH_KEYBOARD_DEFAULT: bool = false;

#[cfg(target_os = "windows")]
fn publish_immersive_shell_broker() -> windows::core::Result<windows::core::IUnknown> {
    use std::ffi::c_void;
    use windows::{
        Win32::System::Com::{
            CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance, IServiceProvider,
        },
        core::{GUID, HRESULT, IUnknown, Interface},
    };

    const IMMERSIVE_SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
    const BROKER_HOST: GUID = GUID::from_u128(0x4075b76f_fcdc_43b6_b0b9_5a005b38b335);
    type PublishServices =
        unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT;

    // SAFETY: The shell controller has already published ImmersiveShell for
    // this process. Both CoCreateInstance calls return owned COM references.
    let shell: IServiceProvider =
        unsafe { CoCreateInstance(&IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER) }?;
    let host: IUnknown = unsafe { CoCreateInstance(&BROKER_HOST, None, CLSCTX_INPROC_SERVER) }?;
    // SAFETY: This build's PDB places PublishServices at slot 3 of the host's
    // primary IImmersiveShellComponent vtable. Disassembly shows that its
    // IProfferService argument is unused; the IServiceProvider is retained by
    // the broker class factory. The host stays alive until the fixture exits.
    let publish: PublishServices = unsafe {
        let vtable = host.as_raw().cast::<*const usize>().read();
        std::mem::transmute(vtable.add(3).read())
    };
    let status = unsafe { publish(host.as_raw(), shell.as_raw(), std::ptr::null_mut()) };
    hlog!("phase=broker-host-publish hresult={status:?}");
    status.ok()?;
    Ok(host)
}

#[cfg(target_os = "windows")]
fn switch_settings_view_in_host() -> windows::core::Result<()> {
    use std::ffi::c_void;
    use windows::{
        Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance, IServiceProvider},
        core::{GUID, HRESULT, IUnknown, Interface},
    };

    const IMMERSIVE_SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
    const VIEW_COLLECTION: GUID = GUID::from_u128(0x1841c6d7_4f9d_42c0_af41_8747538f10e5);
    const VIEW_SWITCHER: GUID = GUID::from_u128(0xe0fe7384_5482_4659_ab2c_4ff038948779);
    const SETTINGS_AUMID: &str =
        "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";

    type QueryService = unsafe extern "system" fn(
        *mut c_void,
        *const GUID,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT;
    type GetViewForAppUserModelId =
        unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> HRESULT;
    type SwitchTo = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;

    // SAFETY: Windows owns this registered local COM server; run_host already
    // initialized this shell thread's COM apartment.
    let shell: IServiceProvider =
        unsafe { CoCreateInstance(&IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER) }?;
    // SAFETY: Slot 3 of IServiceProvider is QueryService, returning owned
    // references released by the wrappers below.
    let query: QueryService = unsafe {
        let vtable = shell.as_raw().cast::<*const usize>().read();
        std::mem::transmute(vtable.add(3).read())
    };
    let mut collection_raw = std::ptr::null_mut();
    unsafe {
        query(
            shell.as_raw(),
            &VIEW_COLLECTION,
            &VIEW_COLLECTION,
            &mut collection_raw,
        )
    }
    .ok()?;
    let collection = unsafe { IUnknown::from_raw(collection_raw) };
    let wide_app_id: Vec<u16> = SETTINGS_AUMID.encode_utf16().chain(Some(0)).collect();
    let mut view_raw = std::ptr::null_mut();
    // SAFETY: This build's collection vtable identifies slot 8 as the AUMID
    // lookup method, which writes an owned IApplicationView reference.
    let get_view: GetViewForAppUserModelId = unsafe {
        let vtable = collection.as_raw().cast::<*const usize>().read();
        std::mem::transmute(vtable.add(8).read())
    };
    unsafe { get_view(collection.as_raw(), wide_app_id.as_ptr(), &mut view_raw) }.ok()?;
    if view_raw.is_null() {
        return Err(windows::core::Error::from_hresult(HRESULT(
            0x8002802b_u32 as i32,
        )));
    }
    let view = unsafe { IUnknown::from_raw(view_raw) };
    let mut switcher_raw = std::ptr::null_mut();
    unsafe {
        query(
            shell.as_raw(),
            &VIEW_SWITCHER,
            &VIEW_SWITCHER,
            &mut switcher_raw,
        )
    }
    .ok()?;
    let switcher = unsafe { IUnknown::from_raw(switcher_raw) };
    // SAFETY: This build's switcher vtable identifies slot 3 as SwitchTo.
    let switch_to: SwitchTo = unsafe {
        let vtable = switcher.as_raw().cast::<*const usize>().read();
        std::mem::transmute(vtable.add(3).read())
    };
    unsafe { switch_to(switcher.as_raw(), view.as_raw()) }.ok()
}
