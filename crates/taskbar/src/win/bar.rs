//! `Shell_TrayWnd` and the command window `explorust.taskbar`: window creation, the shell hook,
//! WinEvent hooks, mouse and keyboard, bus commands. State lives in a thread-local `Bar`; calls
//! that can send messages back to our windows (activation, capture, the work area broadcast)
//! are queued as effects and run once the state is released.

use super::actions::{self, Launch, LaunchClick};
use super::embedded::{self, Embedded};
use super::pin_changes::{self, Request as PinRequest};
use super::pin_worker::{self, PinData, Update};
use super::scene::{RightView, Scene, Slot};
use super::side::{self, Asks, Ctx, Place, Side};
use super::proto::Proto;
use super::sources::Sources;
use super::input_switch::InputSwitch;
use crate::deferred;
use crate::lent::{self, Dropped, Kept, Later, Lent, Refused, Shared};
use super::{context, fullscreen, jumplist, menu, popup, settings, trayhost, window_icon, winx};
use crate::icon_order;
use crate::presence::{self, Presence};
use super::taskband::{self as band, Taskband};
use crate::settings::{self as S, Settings};
use super::thumbs::{ButtonEvent, ThumbFlyout};
use crate::jump;
use crate::right::Hit;
use super::{task_lookup, tasks};
use super::workarea::WorkArea;
use super::log;
use super::notification_state;
use crate::geom::{self as G, Row};
use crate::model::{Action, Group, Model};
use crate::pins::{self, Pin};
use crate::theme::Theme;
use crate::tray::Event as TrayEvent;
use render::style::{self, Native, Part, WindowStyle};
use shelldata::{items, pin_identity::TASKBAR_PINS};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, PAINTSTRUCT,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_LEFT, VK_RETURN,
    VK_APPS, VK_RIGHT, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{HSTRING, PCWSTR, w};

struct JumpMenu {
    owner: HWND,
    x: i32,
    y: i32,
    key: String,
    nodes: Vec<menu::Node>,
    recent: Vec<String>,
    pin_request: PinRequest,
}

#[path = "bar_drag.rs"]
mod drag;
#[path = "bar_tray_drag.rs"]
mod tray_drag;

pub(super) const WM_MOUSELEAVE: u32 = 0x02A3;
/// Coalesced repaint after the model changed.
const WM_APP_DIRTY: u32 = WM_APP + 1;
/// A WinEvent, forwarded from the hook callback: wParam = hwnd, lParam = event.
const WM_APP_EVENT: u32 = WM_APP + 2;
/// The volume or the network changed (posted by their callbacks).
const WM_APP_STATUS: u32 = WM_APP + 3;
/// The flyout lost the activation: close it outside its own message.
const WM_APP_CLOSE_FLYOUT: u32 = WM_APP + 4;
const WM_APP_EMBEDDED: u32 = WM_APP + 7;
const WM_APP_AUDIO_OUTPUT: u32 = WM_APP + 8;
/// One of the shell's own windows (Start, search) took the foreground.
const WM_APP_SURFACE: u32 = WM_APP + 9;
/// Applies the taskband messages that arrived while the bar was busy.
const WM_APP_TASKBAND: u32 = WM_APP + 11;
/// Does the bar work tray and AppBar calls asked for (`LATER`): a repaint, the work area.
const WM_APP_ASKS: u32 = WM_APP + 12;
/// Applies the setting changes kept while the bar was lent (`SETTINGS_KEPT`).
const WM_APP_SETTING: u32 = WM_APP + 13;
/// The input profile or the number of keyboards changed (`input_switch`).
const WM_APP_INPUT_LANG: u32 = WM_APP + 14;
const WM_COPYGLOBALDATA: u32 = 0x0049;
const TIMER_ANIM: usize = 1;
const TIMER_CLOCK: usize = 2;
/// The hover delay before the thumbnails open, and the grace before they close.
const TIMER_THUMB_OPEN: usize = 5;
const TIMER_THUMB_CLOSE: usize = 6;
const THUMB_CLOSE_MS: u32 = 300;
/// Auto-hide: the slide frames, the delay before hiding, and the indeterminate progress frames.
const TIMER_SLIDE: usize = 7;
const TIMER_HIDE: usize = 8;
const TIMER_PROGRESS: usize = 9;
const TIMER_REVEAL: usize = 10;
const TIMER_THUMB_PEEK: usize = 11;
/// Looks at the foreground again after a foreground event that read null (auto-hide reveal).
const TIMER_SURFACE: usize = 12;
const THUMB_PEEK_MS: u32 = 400;
const REVEAL_CHECK_MS: u32 = 50;
const HSHELL_RUDEAPPACTIVATED: usize = 0x8004;
const HSHELL_FLASH: usize = 0x8006;
const EVENT_MINIMIZESTART: u32 = 0x0016;
const EVENT_MINIMIZEEND: u32 = 0x0017;

thread_local! {
    static BAR: Lent<Bar> = const { Lent::new() };
    /// The bar's right side, which tray and AppBar calls reach while the bar is lent (`lent`).
    static SIDE: Lent<Shared<Side>> = const { Lent::new() };
    /// The tray and AppBar protocol state the side keeps in its own cell: tray and AppBar calls
    /// are answered from it, also while the side is held by a popup operation (`proto`).
    static PROTO: Lent<Shared<Proto>> = const { Lent::new() };
    /// Where the bar was at the end of its last call, for those calls.
    static PLACE: Cell<Option<Place>> = const { Cell::new(None) };
    static LATER: Later<Asks> = const { Later::new() };
    /// Posted messages that arrived while the bar was lent: (message, wParam, lParam).
    static KEPT: Kept<(u32, usize, isize)> = const { Kept::new() };
    static DROPPED: Dropped = Dropped::default();
    /// The bar's captures, and one lost while it was lent (`deferred`).
    static CAPTURES: deferred::Captures = deferred::Captures::default();
    /// WM_SETTINGCHANGEs that arrived while the bar was lent.
    static SETTINGS_KEPT: deferred::SettingChanges = deferred::SettingChanges::default();
    /// What the command window and the shell hook need without the bar.
    static CMD_HWND: Cell<isize> = const { Cell::new(0) };
    static SHELLHOOK: Cell<u32> = const { Cell::new(0) };
    static PIN_CHANGES: RefCell<Option<std::sync::mpsc::Sender<PinRequest>>> = const { RefCell::new(None) };
    static BAR_HWND: Cell<isize> = const { Cell::new(0) };
    static PANICKED: Cell<bool> = const { Cell::new(false) };
    /// Taskband messages read while the bar was busy, applied once it is free.
    static TASKBAND: RefCell<crate::taskband::Pending<band::Incoming>> = const { RefCell::new(crate::taskband::Pending::new()) };
}

enum Effect {
    Activate(HWND),
    Minimize(HWND),
    Launch(Launch, Option<LaunchClick>),
    Post(bus::Command),
    Capture(bool),
    CaptureWindow(HWND),
    FocusBar,
    FocusFlyout(HWND, usize),
    WorkArea,
    Topmost(bool),
    Reposition,
    Quit,
    /// The Win+X menu above Start, asked from the keyboard (Win+X, the menu key) or the mouse.
    WinX { keyboard: bool },
    /// The jump list of slot n.
    JumpList(usize),
    Context(context::Kind, i32, i32),
}

struct Bar {
    hwnd: HWND,
    notification_session: notification_state::Session,
    cmd: HWND,
    shellhook: u32,
    monitor: RECT,
    h_px: i32,
    theme: Theme,
    scene: Option<Scene>,
    model: Model,
    pins: Vec<Pin<PinData>>,
    pin_inbox: pin_worker::Inbox,
    native_pins: Vec<Vec<u8>>,
    pin_changes: std::sync::mpsc::Sender<PinRequest>,
    pin_order: super::pin_order::PinOrder,
    center_drag: drag::CenterDrag,
    tray_drag: Option<tray_drag::TrayDrag>,
    last_tray_click: Option<(HWND, super::tray_settings::Registration)>,
    task_lookup: task_lookup::Lookup,
    /// Exe path and original-case app id of each task window.
    exes: HashMap<isize, String>,
    /// The icon handle each window answered last, to reload its button's icon on WM_SETICON.
    win_icons: HashMap<isize, isize>,
    /// The lead window each unpinned button's cached icon was looked up for, unless the icon came
    /// from the app's AppsFolder entry.
    icon_wins: HashMap<String, isize>,
    ids: HashMap<String, String>,
    groups: Vec<Group>,
    hover: Option<usize>,
    pressed: Option<usize>,
    hover_v: Vec<f32>,
    press_v: Vec<f32>,
    last_step: Instant,
    focus: Option<pins::Focus>,
    clock: (String, String),
    work: Option<WorkArea>,
    hooks: Vec<HWINEVENTHOOK>,
    dirty_posted: bool,
    effects: Vec<Effect>,
    /// Also reached without the bar by tray and AppBar calls (`SIDE`): one statement at a time.
    side: Shared<Side>,
    /// The status and audio sources, outside the side: their COM waits leave it free.
    sources: Sources,
    /// Windows' input switch control: the input indicator, Win+Space and its flyout.
    input_switch: InputSwitch,
    embedded: Embedded,
    thumbs: Option<ThumbFlyout>,
    /// The slot whose hover delay runs.
    thumb_want: Option<usize>,
    /// A jump list or context menu of the bar is open.
    menu_up: bool,
    /// Bar menus open now: a rejected nested request must not clear the outer one's flag.
    menu_depth: u32,
    /// Keyboard focus on the right side (Win+B): index in `tray_hits()`.
    tray_focus: Option<usize>,
    taskband: Taskband,
    settings: Settings,
    /// Auto-hide slide: 0 hidden, 1 shown, where it goes, and when the last frame ran.
    shown: f32,
    want_shown: bool,
    /// The bar window as it is now: visible, and cloaked while auto-hide has it out of sight
    /// ([`crate::presence`]).
    window: Cell<Presence>,
    /// The last move left the window where and as the slide wanted it.
    settled: Cell<bool>,
    /// The first frame was drawn and `bus::PAINTED_PROP` is set for the shell's start check.
    painted: bool,
    slide_at: Instant,
    /// Start of the indeterminate progress animation.
    progress_t0: Instant,
}

pub fn run() {
    let class = HSTRING::from(bus::class_of(bus::Owner::Taskbar));
    if bus::target(bus::Owner::Taskbar).is_some() {
        log::line("another taskbar answers the bus: not starting");
        return;
    }
    // SAFETY: COM for this UI thread, released when the loop ends.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    match create(&class) {
        Ok(()) => {
            let mut msg = MSG::default();
            // SAFETY: a plain message loop on this thread.
            unsafe {
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        Err(e) => log::line(&format!("not started: {e}")),
    }
    teardown();
    // SAFETY: matches the CoInitializeEx above.
    unsafe { CoUninitialize() };
    if PANICKED.with(|p| p.replace(false)) {
        panic!("taskbar: the window procedure panicked");
    }
    log::line("stopped");
}

fn teardown() {
    let bar = BAR.with(|b| b.set(None));
    SIDE.with(|s| s.set(None));
    PROTO.with(|s| s.set(None));
    PLACE.with(|p| p.set(None));
    PIN_CHANGES.with(|p| p.borrow_mut().take());
    LATER.with(|l| l.take());
    while KEPT.with(|k| k.next()).is_some() {}
    SETTINGS_KEPT.with(|s| s.clear());
    if let Some(mut bar) = bar {
        *TASKBAR_PINS.lock().unwrap() = Default::default();
        for h in bar.hooks.drain(..) {
            // SAFETY: hooks set by this thread.
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
        // SAFETY: windows of this thread.
        unsafe {
            set_taskman(HWND::default());
            let _ = DeregisterShellHookWindow(bar.hwnd);
            let _ = WTSUnRegisterSessionNotification(bar.hwnd);
            let _ = DestroyWindow(bar.hwnd);
            let _ = DestroyWindow(bar.cmd);
        }
        bar.scene = None;
        drop(bar.work.take());
    }
    TASKBAND.with(|q| q.borrow_mut().clear());
    BAR_HWND.with(|h| h.set(0));
}

/// `SetTaskmanWindow` (user32, undocumented, what explorer calls for its bar): Windows asks
/// that window for HSHELL_GETMINRECT when a window minimizes.
fn set_taskman(hwnd: HWND) -> bool {
    use windows::Win32::System::LibraryLoader::GetProcAddress;
    // SAFETY: resolves the user32 export and calls it with its documented-by-use signature.
    unsafe {
        let Ok(user32) = GetModuleHandleW(w!("user32.dll")) else { return false };
        let Some(f) = GetProcAddress(user32, windows_core::s!("SetTaskmanWindow")) else { return false };
        let set: unsafe extern "system" fn(HWND) -> windows_core::BOOL = std::mem::transmute(f);
        set(hwnd).as_bool()
    }
}

fn primary_monitor() -> RECT {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: monitor lookups into a local struct.
    unsafe {
        let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let _ = GetMonitorInfoW(m, &mut mi);
    }
    mi.rcMonitor
}

fn reg_dword(path: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut len = 4u32;
    // SAFETY: reads a DWORD into a local.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, path, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut len)) }
        .ok()
        .ok()
        .map(|_| v)
}

fn current_theme() -> Theme {
    let light = reg_dword(w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), w!("SystemUsesLightTheme")).unwrap_or(0) != 0;
    let accent = reg_dword(w!(r"Software\Microsoft\Windows\DWM"), w!("AccentColor")).unwrap_or(0xFFD47800);
    Theme::new(light, ((accent & 0xff) as u8, (accent >> 8 & 0xff) as u8, (accent >> 16 & 0xff) as u8))
}

fn style_bar(hwnd: HWND) {
    use windows::Win32::Graphics::Dwm::{DWMWA_COLOR_NONE, DWMWCP_DONOTROUND};
    style::bind(hwnd, Part::Taskbar, WindowStyle {
        // Transparent's tint follows the plan that picks the ink, in either theme.
        native: Native::Themed { dark: Theme::new(false, (0, 0, 0)).tint_abgr, light: Theme::new(true, (0, 0, 0)).tint_abgr },
        border: DWMWA_COLOR_NONE,
        corner: DWMWCP_DONOTROUND,
        popup: true,
    });
}

fn create(class: &HSTRING) -> windows_core::Result<()> {
    // SAFETY: window creation and hooks on this thread; handles stay owned by it.
    unsafe {
        let inst = GetModuleHandleW(None)?;
        let cursor = LoadCursorW(None, IDC_ARROW)?;
        for name in [w!("Shell_TrayWnd"), PCWSTR(class.as_ptr())] {
            let wc = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(wndproc), hInstance: inst.into(), lpszClassName: name, hCursor: cursor, ..Default::default() };
            RegisterClassW(&wc);
        }
        let monitor = primary_monitor();
        let width = monitor.right - monitor.left;
        let hwnd = CreateWindowExW(
            // Keep DWM redirection enabled so layered child windows can compose.
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("Shell_TrayWnd"),
            w!(""),
            WS_POPUP,
            monitor.left,
            monitor.bottom - G::BAR_H as i32,
            width,
            G::BAR_H as i32,
            None,
            None,
            Some(inst.into()),
            None,
        )?;
        super::peek::keep(hwnd);
        // Tray icons and AppBars arrive as WM_COPYDATA, also from lower-integrity processes.
        for m in [WM_COPYDATA, WM_COPYGLOBALDATA] {
            let _ = ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, None);
        }
        popup::register(Some(wndproc));
        let cmd = CreateWindowExW(WINDOW_EX_STYLE(0), PCWSTR(class.as_ptr()), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(inst.into()), None)?;
        bus::listen(cmd);
        BAR_HWND.with(|h| h.set(hwnd.0 as isize));
        let theme = current_theme();
        style_bar(hwnd);
        let settings = settings::read();
        let park = |h_px| S::slide_top(monitor.bottom, h_px, 0.0);
        let (h_px, scene) = place(hwnd, monitor, &theme, |h_px| if settings.autohide { park(h_px) } else { monitor.bottom - h_px })?;
        let (window, settled) = if settings.autohide {
            // Cloaked, then shown on its park out of sight, or hidden there ([`crate::presence`]).
            let next = presence::presence(true, false, 0.0, || super::presence::park_clear(monitor, h_px));
            let left = super::presence::bar_span(monitor, h_px).0;
            let (now, moved) = super::presence::move_to(hwnd, left, park(h_px), presence::HIDDEN, next);
            (now, presence::settled(now, next, moved))
        } else {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            (presence::SHOWN, true)
        };
        let work = WorkArea::reserve(monitor, settings.reserved_height(h_px));
        let shellhook = RegisterWindowMessageW(w!("SHELLHOOK"));
        let taskband = Taskband::publish(hwnd, hwnd, shellhook);
        let mut embedded = Embedded::new(hwnd, inst.into()).unwrap_or_else(|e| {
            log::line(&format!("TrayNotifyWnd unavailable: {e}"));
            Embedded::default()
        });
        let hooked = RegisterShellHookWindow(hwnd).as_bool();
        let taskman = set_taskman(hwnd);
        let mut task_lookup = task_lookup::Lookup::start(hwnd)
            .map_err(|e| windows_core::Error::new(E_FAIL, format!("task identity worker: {e}")))?;
        let mut hooks = Vec::new();
        // Own-process events are filtered in on_winevent: the Files frame and embedded
        // children need them, the shell's other windows do not.
        for (a, b) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_MINIMIZESTART, EVENT_MINIMIZEEND),
            (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            (EVENT_OBJECT_PARENTCHANGE, EVENT_OBJECT_PARENTCHANGE),
            (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
            let h = SetWinEventHook(a, b, None, Some(on_winevent), 0, 0, WINEVENT_OUTOFCONTEXT);
            if !h.is_invalid() {
                hooks.push(h);
            }
        }
        embedded.refresh(hwnd);
        let t0 = Instant::now();
        let mut model = Model::default();
        let mut all = tasks::top_level();
        all.reverse(); // bottom of the z-order first: roughly the oldest windows first
        let mut queued = 0;
        for window in all.into_iter().filter_map(tasks::candidate) {
            task_lookup.request(window);
            queued += 1;
        }
        let fg = GetForegroundWindow();
        model.set_active((!fg.is_invalid()).then_some(fg.0 as isize));
        let dpi = GetDpiForWindow(hwnd);
        log::line(&format!(
            "started: monitor {}x{} dpi {dpi} bar {h_px} px, shell hook {hooked}, taskman {taskman}, {} win hooks, {queued} window lookups queued in {} ms",
            width,
            monitor.bottom - monitor.top,
            hooks.len(),
            t0.elapsed().as_millis()
        ));
        let pin_inbox = pin_worker::Inbox::default();
        let sources = Sources::new(hwnd, WM_APP_STATUS, WM_APP_AUDIO_OUTPUT);
        let input_switch = InputSwitch::start(hwnd, WM_APP_INPUT_LANG);
        let side = Shared::new(Side::new(hwnd, sources.read()));
        SIDE.with(|s| s.set(Some(side.clone())));
        PROTO.with(|s| s.set(Some(side.get().proto.clone())));
        CMD_HWND.with(|c| c.set(cmd.0 as isize));
        SHELLHOOK.with(|c| c.set(shellhook));
        let pin_changes = pin_changes::start(hwnd);
        PIN_CHANGES.with(|p| *p.borrow_mut() = Some(pin_changes.clone()));
        let bar = Bar {
            hwnd,
            notification_session: notification_state::Session::default(),
            cmd,
            shellhook,
            monitor,
            h_px,
            theme,
            scene: Some(scene),
            model,
            pins: Vec::new(),
            pin_inbox: pin_inbox.clone(),
            native_pins: Vec::new(),
            pin_changes,
            pin_order: Default::default(),
            center_drag: Default::default(),
            tray_drag: None,
            last_tray_click: None,
            task_lookup,
            exes: HashMap::new(),
            win_icons: HashMap::new(),
            icon_wins: HashMap::new(),
            ids: HashMap::new(),
            groups: Vec::new(),
            hover: None,
            pressed: None,
            hover_v: Vec::new(),
            press_v: Vec::new(),
            last_step: Instant::now(),
            focus: None,
            clock: shelldata::clock::now(),
            work: Some(work),
            hooks,
            dirty_posted: false,
            effects: Vec::new(),
            side,
            sources,
            input_switch,
            embedded,
            thumbs: None,
            thumb_want: None,
            menu_up: false,
            menu_depth: 0,
            tray_focus: None,
            taskband,
            shown: if settings.autohide { 0.0 } else { 1.0 },
            want_shown: !settings.autohide,
            window: Cell::new(window),
            settled: Cell::new(settled),
            painted: false,
            slide_at: Instant::now(),
            progress_t0: Instant::now(),
            settings,
        };
        PLACE.with(|p| p.set(Some(bar.place())));
        BAR.with(|b| b.set(Some(bar)));
        if let Err(e) = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) {
            log::line(&format!("session notifications unavailable: {e}"));
        } else {
            // Read after registration so transitions after the snapshot are delivered to us.
            let session = notification_state::Session::registered();
            with_bar(|b| b.notification_session = session);
        }
        with_bar(|b| {
            b.fullscreen_changed(fg);
            b.sync_reveal_timer();
            b.rebuild();
            b.paint();
        });
        log::line("initial taskbar paint returned; starting pin resolution");
        pin_worker::start(hwnd, (G::ICON * dpi as f32 / 96.0).round() as i32, &pin_inbox);
        SetTimer(Some(hwnd), TIMER_CLOCK, shelldata::clock::ms_to_next_minute() as u32, None);
        // Running apps add their icons again.
        trayhost::broadcast_created();
        Ok(())
    }
}

/// Sizes the bar for its monitor's DPI, at the top `top_for` its height gives (where the slide
/// has it), and makes its scene: (height px, scene).
fn place(hwnd: HWND, monitor: RECT, theme: &Theme, top_for: impl FnOnce(i32) -> i32) -> windows_core::Result<(i32, Scene)> {
    // SAFETY: moves our own window.
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96);
        let h_px = G::bar_height_px(dpi);
        let (left, right) = super::presence::bar_span(monitor, h_px);
        let width = right - left;
        SetWindowPos(hwnd, Some(HWND_TOPMOST), left, top_for(h_px), width, h_px, SWP_NOACTIVATE)?;
        let scene = Scene::new(hwnd, width as u32, h_px as u32, dpi as f32 / 96.0, theme)?;
        Ok((h_px, scene))
    }
}

/// Runs `f` on the bar state, then the effects it queued, then the messages kept while it was
/// lent. None when there is no state or it is already lent (a message dispatched inside a
/// sent-message wait of the call holding it): `handle` keeps or logs those first.
fn with_bar<R>(f: impl FnOnce(&mut Bar) -> R) -> Option<R> {
    let (r, effects, place) = BAR
        .with(|b| {
            b.with(|bar| {
                let r = f(bar);
                // A capture lost while the bar was lent: cancel the drag that held it.
                if CAPTURES.with(|c| c.take_cancel()) && bar.cancel_drag() {
                    log::line("drag cancelled: its capture was lost while the bar was busy");
                }
                (r, std::mem::take(&mut bar.effects), bar.place())
            })
        })
        .ok()?;
    PLACE.with(|p| p.set(Some(place)));
    for e in effects {
        run_effect(e);
    }
    replay_kept();
    Some(r)
}

/// A `WM_SETTINGCHANGE` of `action` for area `name`; None when the bar was lent.
fn setting_change(action: usize, name: &str) -> Option<()> {
    with_bar(|b| {
        if name == "ImmersiveColorSet" {
            b.theme = current_theme();
            style_bar(b.hwnd);
            b.effects.push(Effect::Reposition);
        } else if action as u32 == SPI_SETWORKAREA.0 {
            b.effects.push(Effect::WorkArea);
        } else if b.reload_settings() {
            b.effects.push(Effect::Reposition);
        }
    })
}

/// Handles the messages kept while the bar was lent, once it is free, in their order.
/// One drainer at a time (`Kept::drain`): the `with_bar` of a replayed message returns here.
fn replay_kept() {
    KEPT.with(|k| k.drain(|| !BAR.with(|b| b.busy()), |(msg, wp, lp)| {
        let _ = handle(bar_hwnd(), msg, WPARAM(wp), LPARAM(lp));
    }));
}

/// What a message that arrives while the bar is lent becomes.
#[derive(PartialEq)]
enum WhenBusy {
    /// Needs no bar, or answers without it.
    Pass,
    /// A posted value: kept and replayed once the bar is free.
    Keep,
    /// Input, timers and pointer payloads: lost, and counted in the log.
    Lose,
}

fn when_busy(on_bar: bool, msg: u32, wp: WPARAM) -> WhenBusy {
    if msg == bus::MSG_COMMAND || msg == bus::MSG_TASKBAR_PINS_CHANGED {
        return WhenBusy::Keep;
    }
    if !on_bar {
        return match msg {
            WM_MOUSEMOVE | WM_MOUSELEAVE | WM_MOUSEWHEEL | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_MBUTTONDOWN
            | WM_MBUTTONDBLCLK | WM_MBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_CANCELMODE | WM_CAPTURECHANGED | WM_KEYDOWN => {
                WhenBusy::Lose
            }
            _ => WhenBusy::Pass,
        };
    }
    if msg == SHELLHOOK.with(|s| s.get()) {
        // These two answer with a result or read a pointer that lasts only for the call.
        return if matches!(wp.0 as u32, HSHELL_GETMINRECT | HSHELL_APPCOMMAND) { WhenBusy::Lose } else { WhenBusy::Keep };
    }
    match msg {
        WM_WTSSESSION_CHANGE | WM_APP_STATUS | WM_APP_AUDIO_OUTPUT | WM_POWERBROADCAST | WM_APP_CLOSE_FLYOUT | WM_APP_DIRTY
        | WM_APP_TASKBAND | WM_APP_EMBEDDED | WM_APP_SURFACE | WM_APP_EVENT | WM_APP_ASKS | WM_APP_SETTING | WM_APP_INPUT_LANG | WM_SIZE
        | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            WhenBusy::Keep
        }
        pin_worker::MESSAGE | task_lookup::MESSAGE => WhenBusy::Keep,
        WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => WhenBusy::Keep,
        // Queued by its handler with the copied area name (`deferred::SettingChanges`).
        WM_SETTINGCHANGE => WhenBusy::Pass,
        WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEMOVE | WM_MOUSELEAVE | WM_MOUSEWHEEL | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP
        | WM_MBUTTONUP | WM_KEYDOWN | WM_CANCELMODE | WM_CAPTURECHANGED | WM_TIMER => WhenBusy::Lose,
        _ => WhenBusy::Pass,
    }
}

/// A `Shell_NotifyIcon`, `SHAppBarMessage` or `Shell_NotifyIconGetRect` call: answered at once from
/// the right side's own cell, also while the bar is lent; the bar work it asks for is posted.
fn tray_call(hwnd: HWND, lp: LPARAM) -> LRESULT {
    // SAFETY: for WM_COPYDATA, lParam points to a COPYDATASTRUCT valid for this message.
    let cds = unsafe { &*(lp.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT) };
    let proto = PROTO.with(|s| s.read(Shared::clone));
    let place = PLACE.with(|p| p.get());
    let answered = match (proto, place) {
        (Ok(proto), Some(place)) => LATER.with(|later| lent::answer(&proto, later, |p| p.on_copydata(cds, &place))),
        (Err(e), _) => Err(e),
        (_, None) => Err(Refused::Empty),
    };
    match answered {
        Ok((r, post)) => {
            if post {
                // SAFETY: posts to our own window.
                let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_ASKS, WPARAM(0), LPARAM(0)) };
            }
            LRESULT(r)
        }
        Err(e) => {
            log::line(&format!("WM_COPYDATA dwData {}, {} bytes: refused, tray state {e:?}", cds.dwData, cds.cbData));
            LRESULT(0)
        }
    }
}

fn bar_hwnd() -> HWND {
    HWND(BAR_HWND.with(|h| h.get()) as _)
}

fn run_effect(e: Effect) {
    let hwnd = bar_hwnd();
    match e {
        Effect::Activate(h) => {
            let ok = actions::activate(h);
            // Over an elevated window the medium explorust may be refused (a UWP frame above all):
            // explorust-keys.exe, with UI access, activates it then.
            let keys = !ok && bus::post(bus::Command::Activate, h.0 as isize);
            log::line(&format!(
                "activate {:?}: {}",
                h.0,
                if ok { "foreground" } else if keys { "not foreground, asked explorust-keys" } else { "not foreground" }
            ));
        }
        Effect::Minimize(h) => {
            log::line(&format!("minimize {:?}", h.0));
            actions::minimize(h);
        }
        Effect::Launch(launch, click) => actions::launch_with_click(launch, click),
        Effect::Post(c) => {
            let ok = bus::post(c, 0);
            log::line(&format!("bus {c:?}: {}", if ok { "posted" } else { "no owner" }));
        }
        // SAFETY: capture of our own window.
        Effect::Capture(on) => unsafe {
            if on {
                CAPTURES.with(|c| c.taken());
                SetCapture(hwnd);
            } else {
                let _ = ReleaseCapture();
            }
        },
        Effect::CaptureWindow(hwnd) => unsafe {
            CAPTURES.with(|c| c.taken());
            SetCapture(hwnd);
        },
        Effect::FocusBar => {
            let ok = actions::activate(hwnd);
            log::line(&format!("focus the bar: {ok}"));
        }
        Effect::FocusFlyout(flyout, count) => popup::show_flyout(flyout, count, true),
        Effect::WorkArea => {
            let _ = with_bar(|b| {
                if b.work.is_some() {
                    let r = b.side().work_area(b.monitor, b.reserved_rect());
                    super::workarea::apply_rect(RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom });
                }
            });
        }
        // SAFETY: z-order of our own window.
        Effect::Topmost(on) => unsafe {
            let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            if !on {
                let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            log::line(&format!("bar topmost {on}"));
        },
        Effect::Reposition => {
            let _ = with_bar(|b| b.reposition());
        }
        Effect::WinX { keyboard } => {
            let at = with_bar(|b| {
                b.set_menu_up(true);
                let (l, _, _, _) = b.row().slot_rect(0);
                let wr = b.shown_rect();
                (b.hwnd, wr.left + (l * b.scale()).round() as i32, wr.top)
            });
            if let Some((owner, x, y)) = at {
                log::line(&format!("win+x menu at {x},{y}{}", if keyboard { " from the keyboard" } else { "" }));
                let picked = winx::show(owner, x, y, keyboard);
                let _ = with_bar(|b| b.set_menu_up(false));
                if let Some(c) = picked {
                    let ok = bus::post(c, 0);
                    log::line(&format!("bus {c:?}: {}", if ok { "posted" } else { "no owner" }));
                }
            }
        }
        Effect::JumpList(i) => {
            let Some(jump) = with_bar(|b| b.jump_list(i)).flatten() else { return };
            let _ = with_bar(|b| b.set_menu_up(true));
            let id = menu::track(jump.owner, jump.x, jump.y, &jump.nodes, true);
            let _ = with_bar(|b| b.set_menu_up(false));
            log::line(&format!("jump list {i}: picked {id}"));
            if let Some(p) = jump::pick(id) {
                let _ = with_bar(|b| b.jump_pick(jump, p));
            }
        }
        Effect::Context(kind, x, y) => {
            with_bar(|b| b.set_menu_up(true));
            context::show(hwnd, x, y, kind);
            with_bar(|b| b.set_menu_up(false));
        }
        Effect::Quit => {
            teardown();
            // SAFETY: ends this thread's loop.
            unsafe { PostQuitMessage(0) };
        }
    }
}

unsafe extern "system" fn on_winevent(_: HWINEVENTHOOK, event: u32, hwnd: HWND, id_object: i32, id_child: i32, _: u32, _: u32) {
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32
        || (hwnd.is_invalid() && event != EVENT_SYSTEM_FOREGROUND) {
        return;
    }
    let bar = bar_hwnd();
    if bar.0.is_null() || hwnd == bar {
        return;
    }
    let left_bar = matches!(event, EVENT_OBJECT_DESTROY | EVENT_OBJECT_PARENTCHANGE);
    if matches!(event, EVENT_OBJECT_CREATE..=EVENT_OBJECT_HIDE | EVENT_OBJECT_LOCATIONCHANGE | EVENT_OBJECT_PARENTCHANGE) {
        let was_leftmost = left_bar && BAR.with(|b| b.read(|b| b.embedded.tracks(hwnd))) == Ok(true);
        if was_leftmost || embedded::is_child(bar, hwnd) {
            // SAFETY: posts to this thread's bar window.
            let _ = unsafe { PostMessageW(Some(bar), WM_APP_EMBEDDED, WPARAM(0), LPARAM(0)) };
            return;
        }
        if left_bar || event == EVENT_OBJECT_CREATE {
            return;
        }
    }
    // A foreground window can enter or leave fullscreen without changing activation.
    if event == EVENT_OBJECT_LOCATIONCHANGE && hwnd != unsafe { GetForegroundWindow() } {
        return;
    }
    // The Files frame is in our process and needs the same lifecycle events as other apps.
    if tasks::is_internal(hwnd) {
        if event == EVENT_SYSTEM_FOREGROUND {
            // SAFETY: posts to our own window; Start must reveal an auto-hidden bar.
            let _ = unsafe { PostMessageW(Some(bar), WM_APP_SURFACE, WPARAM(0), LPARAM(0)) };
        }
        return;
    }
    // SAFETY: posts to our own window; handled in order with the shell hook messages.
    let _ = unsafe { PostMessageW(Some(bar), WM_APP_EVENT, WPARAM(hwnd.0 as usize), LPARAM(event as isize)) };
}

impl Bar {
    /// The taskbar's work-area reservation stays put during the slide.
    fn reserved_rect(&self) -> crate::appbar::Rect {
        let monitor = super::appbars::to_rect(self.monitor);
        let top = monitor.bottom - self.settings.reserved_height(self.h_px);
        crate::appbar::Rect { top, ..monitor }
    }

    fn row(&self) -> Row {
        let width = self.scene.as_ref().map_or(1280.0, |s| s.width);
        let limit = self.embedded.limit(self.tray_left(), self.scale());
        Row::new(width, self.groups.len() + 1, self.settings.align_left, limit)
    }

    fn scale(&self) -> f32 {
        self.scene.as_ref().map_or(1.0, |s| s.scale)
    }

    fn dirty(&mut self) {
        if !self.dirty_posted {
            self.dirty_posted = true;
            // SAFETY: posts to our own window.
            let _ = unsafe { PostMessageW(Some(self.hwnd), WM_APP_DIRTY, WPARAM(0), LPARAM(0)) };
        }
    }

    /// Queues an identity read for an eligible window and drops vanished windows immediately.
    fn refresh(&mut self, h: HWND) {
        if let Some(window) = tasks::candidate(h) {
            self.task_lookup.request(window);
        } else {
            self.remove_task(h.0 as isize);
        }
    }

    fn remove_task(&mut self, id: isize) {
        self.task_lookup.forget(id);
        self.exes.remove(&id);
        self.win_icons.remove(&id);
        TASKBAND.with(|q| q.borrow_mut().forget(id));
        let band_changed = self.taskband.forget(id);
        if self.model.remove(id) || band_changed {
            self.dirty();
        }
    }

    fn receive_tasks(&mut self) {
        while let Some(result) = self.task_lookup.receive() {
            let id = result.window.handle;
            let hwnd = HWND(id as _);
            if tasks::candidate(hwnd) != Some(result.window) {
                self.remove_task(id);
                self.refresh(hwnd);
                continue;
            }
            if let Some(task) = result.task {
                self.exes.insert(id, task.exe);
                self.ids.insert(task.key.clone(), task.id);
                let new = !self.model.contains(id);
                if self.model.upsert(id, &task.key) {
                    self.dirty();
                }
                if new {
                    log::line(&format!("window {id:#x} {} added", task.key));
                    self.taskband.button_created(id);
                    if result.flash && self.model.set_flash(id, true) {
                        self.dirty();
                    }
                }
            } else {
                self.remove_task(id);
            }
            if result.again {
                self.task_lookup.request(result.window);
            }
        }
    }

    fn set_active(&mut self, h: HWND) {
        if h == self.hwnd {
            return;
        }
        let a = (!h.is_invalid()).then_some(h.0 as isize);
        if a.is_some_and(|a| !self.model.contains(a)) {
            self.refresh(h);
            self.task_lookup.set_flash(h.0 as isize, false);
        }
        if self.model.set_active(a) {
            self.dirty();
        }
    }

    fn rebuild(&mut self) {
        self.center_rebuilt();
        if self.thumbs.as_ref().is_some_and(|flyout| {
            self.groups.get(flyout.slot - 1).is_none_or(|group| {
                group.wins.iter().copied().ne(flyout.wins.iter().map(|h| h.0 as isize))
            })
        }) {
            self.close_thumbs();
        }
        if let Some(scene) = &mut self.scene {
            scene.keep_window_icons(&self.groups);
        }
        let n = self.groups.len() + 1;
        self.hover_v.resize(n, 0.0);
        self.press_v.resize(n, 0.0);
        pins::Focus::reconcile(&mut self.focus, &self.groups, &self.pins, &self.native_pins);
        self.load_icons();
    }

    fn focus_slot(&self) -> Option<usize> {
        self.focus.as_ref()?.slot(&self.groups, &self.pins, &self.native_pins)
    }

    fn reload_native_pins(&mut self) {
        pin_worker::start(self.hwnd, (G::ICON * self.scale()).round() as i32, &self.pin_inbox);
    }

    fn receive_pins(&mut self) {
        let updates = self.pin_inbox.lock().unwrap().take();
        if updates.is_empty() {
            return;
        }
        let mut changed = false;
        let mut icons = Vec::new();
        for update in updates {
            match update {
                Update::Slots(pidls) => {
                    TASKBAR_PINS.lock().unwrap().replace(&pidls);
                    self.center_drag.forget_pins();
                    pins::replace_native(&mut self.pins, &mut self.focus, &self.native_pins, pidls.len());
                    self.pin_order = super::pin_order::PinOrder::new(pidls.clone());
                    self.native_pins = pidls;
                    changed = true;
                }
                Update::Resolved(slot, item) => {
                    if let Some(pidl) = self.native_pins.get(slot)
                        && let Some(identity) = item.as_ref().and_then(|(_, pin)| pin.identity.as_ref())
                    {
                        TASKBAR_PINS.lock().unwrap().resolved(pidl, identity.clone());
                    }
                    if let Some((key, pin)) = &item {
                        log::line(&format!("pin slot {slot}: {} = {key}", pin.name));
                    }
                    let item = item.map(|(key, pin)| {
                        let arguments = pin.identity.as_ref().and_then(|identity| identity.shortcut.as_ref())
                            .map_or("", |shortcut| shortcut.arguments.as_str());
                        (pins::group_key(key, pin.target.as_deref(), arguments), pin)
                    });
                    changed |= pins::resolve(&mut self.pins, slot, item);
                }
                Update::IdentityUnavailable(slot) => {
                    if let Some(pidl) = self.native_pins.get(slot) {
                        TASKBAR_PINS.lock().unwrap().unavailable(pidl);
                    }
                }
                Update::FileExplorer(slot) => {
                    if let Some(item) = self.pins.iter_mut().find(|pin| pin.source == Some(slot))
                        .and_then(|pin| pin.item.as_mut()) {
                        changed |= !item.file_explorer;
                        item.file_explorer = true;
                    }
                }
                Update::Icon(slot, icon) => {
                    if let Some(item) = self.pins.iter_mut().find(|pin| pin.source == Some(slot))
                        .and_then(|pin| pin.item.as_mut()) {
                        item.icon = Some(icon);
                        icons.push(slot);
                    }
                }
            }
        }
        if changed {
            self.model.pins = pins::model_keys(
                &mut self.pins,
                self.focus.as_mut(),
                |item| item.file_explorer,
                |item| item.target.clone(),
            );
            // The pointer may still be down over a slot that now shows a different app.
            self.pressed = None;
            self.rebuild();
            for (i, g) in self.groups.iter().enumerate() {
                log::line(&format!("button {} {} pin={:?} windows={}", i + 1, g.app_key(), g.pin, g.wins.len()));
            }
        }
        if let Some(scene) = self.scene.as_mut() {
            for pin in self.groups.iter().filter_map(|group| group.pin).map(|p| &self.pins[p]) {
                if (changed || pin.source.is_some_and(|slot| icons.contains(&slot)))
                    && let Some(icon) = pin.item.as_ref().and_then(|item| item.icon.clone()) {
                    scene.set_icon(&pin.key, Some(icon));
                }
            }
        }
        self.paint();
    }

    fn load_icons(&mut self) {
        // A button showing a window's own icon reads it again once another window leads it.
        let stale = icon_order::stale_window_icons(&self.icon_wins, |key| {
            self.groups.iter().find(|g| g.pin.is_none() && g.key == key).and_then(|g| g.wins.first().copied())
        });
        for key in stale {
            self.icon_wins.remove(&key);
            if let Some(scene) = self.scene.as_mut() {
                scene.forget_icon(&key);
            }
        }
        let Some(scene) = self.scene.as_ref() else { return };
        let px = scene.icon_px();
        let missing: Vec<Group> = self.groups.iter().filter(|g| !scene.has_icon(&g.key)).cloned().collect();
        for g in &missing {
            let t = Instant::now();
            let found = self.group_image_from(g, px);
            // Any result past the AppsFolder entry (the window's icon, the exe's, or none) depends
            // on which window leads the button.
            let by_window = !matches!(found, Some((_, icon_order::Source::Pin | icon_order::Source::AppsFolder)));
            match g.wins.first() {
                Some(&first) if g.pin.is_none() && by_window => {
                    self.icon_wins.insert(g.key.clone(), first);
                }
                _ => {
                    self.icon_wins.remove(&g.key);
                }
            }
            let img = found.map(|(image, _)| image);
            if g.pin.is_none() {
                log::line(&format!("icon {} {}: {} ms", g.app_key(), if img.is_some() { "loaded" } else { "missing" }, t.elapsed().as_millis()));
            }
            if let Some(scene) = self.scene.as_mut() {
                scene.set_icon(&g.key, img);
            }
        }
    }

    fn ctx(&self) -> (HWND, RECT, f32) {
        (self.hwnd, self.monitor, self.scale())
    }

    /// The right side for one statement (it is also `SIDE`, for calls that arrive while the bar
    /// is lent): never keep the guard across another `side()` or a wait on another thread.
    fn side(&self) -> std::cell::RefMut<'_, Side> {
        self.side.get()
    }

    fn place(&self) -> Place {
        Place { hwnd: self.hwnd, monitor: self.monitor, scale: self.scale(), reserved: self.reserved_rect() }
    }

    fn asks(&mut self, a: Asks) {
        if a.flyout {
            let (hwnd, monitor, scale) = self.ctx();
            self.side().refresh_flyout(&Ctx { hwnd, monitor, scale, theme: &self.theme });
        }
        if a.redraw {
            self.dirty();
        }
        if a.work_area {
            self.effects.push(Effect::WorkArea);
        }
        // TaskbarSd off: the far corner no longer shows the desktop.
        if let Some(c) = a.post.filter(|c| self.settings.show_desktop || !matches!(c, bus::Command::ShowDesktop)) {
            self.effects.push(Effect::Post(c));
        }
        if let Some(t) = a.topmost {
            self.effects.push(Effect::Topmost(t));
        }
        if let Some((kind, x, y)) = a.menu {
            self.effects.push(Effect::Context(kind, x, y));
        }
        if let Some((hwnd, count)) = a.focus_flyout {
            self.effects.push(Effect::FocusFlyout(hwnd, count));
        }
        if a.input_flyout {
            self.show_input_flyout();
        }
    }

    /// Opens Windows' input flyout above the input indicator, as a click on explorer's does.
    fn show_input_flyout(&mut self) {
        let Some((a, z)) = self.side().layout.lang else { return };
        let (hwnd, monitor, scale) = self.ctx();
        let cx = Ctx { hwnd, monitor, scale, theme: &self.theme };
        let r = cx.bar_rect();
        let top = cx.popup_top();
        let x = |d: f32| r.left + (d * scale).round() as i32;
        let anchor = windows::Win32::Foundation::RECT { left: x(a), top, right: x(z), bottom: top + (G::BAR_H * scale).round() as i32 };
        self.input_switch.show(anchor);
    }

    /// Lays the right side out for the current clock and icons, and loads new tray icon images.
    fn layout_right(&mut self) {
        let dragged_icon = self.tray_drag_handle();
        let Some(scene) = self.scene.as_mut() else { return };
        let cw = scene.clock_width(&self.clock);
        let lw = scene.lang_width(self.side.get().lang.as_ref());
        self.side.get().relayout(scene.width, scene.width - G::CLOCK_RIGHT, cw, lw);
        let left = self.tray_left();
        let Some(scene) = self.scene.as_mut() else { return };
        self.embedded.place_tray(self.hwnd, left, scene.scale);
        let all = self.side.get().all_hicons();
        let px = scene.tray_px();
        let visible = self.side.get().visible_hicons();
        for h in visible {
            if !scene.has_tray_icon(h) {
                scene.set_tray_icon(h, trayhost::icon_image(h, px));
            }
        }
        if let Some(h) = dragged_icon && !scene.has_tray_icon(h) {
            scene.set_tray_icon(h, trayhost::icon_image(h, px));
        }
        scene.keep_tray_icons(&all);
    }

    /// DIP point of a mouse lParam, and the right side's hit there.
    fn right_hit(&self, lp: LPARAM) -> Option<crate::right::Hit> {
        let k = self.scale();
        let x = (lp.0 & 0xffff) as i16 as f32 / k;
        let y = (lp.0 >> 16 & 0xffff) as i16 as f32 / k;
        (0.0..G::BAR_H).contains(&y).then(|| self.side().layout.hit(x, y)).flatten()
    }

    fn closed_pin_name(&self, slot: usize) -> Option<&str> {
        let group = self.groups.get(slot.checked_sub(1)?)?;
        let pin = self.pins.get(group.pin?)?.item.as_ref()?;
        (group.wins.is_empty() && !pin.name.is_empty()).then_some(pin.name.as_str())
    }

    fn task_tip(&self) -> Option<(String, f32)> {
        let slot = self.hover?;
        let row = self.row();
        if slot >= row.buttons {
            return None;
        }
        let name = match slot {
            0 if menu::french() => "Démarrer",
            0 => "Start",
            _ => self.closed_pin_name(slot)?,
        };
        Some((name.to_owned(), row.cx(slot)))
    }

    fn paint(&mut self) {
        self.layout_right();
        let Some(scene) = self.scene.as_ref() else { return };
        let row = self.row();
        let mut slots = Vec::with_capacity(self.groups.len() + 1);
        let focus = self.focus_slot();
        slots.push(Slot { key: None, pinned: false, running: false, active: false, flashing: false, hover: self.hover_v[0], press: self.press_v[0], focused: focus == Some(0), progress: None, overlay: None, x_offset: 0.0, dragged: false });
        let phase = self.progress_t0.elapsed().as_secs_f32();
        for (i, g) in self.groups.iter().enumerate() {
            let (x_offset, dragged) = self.center_drag.drawing(i + 1);
            let progress = g.wins.iter().find_map(|w| self.taskband.progress.get(w).filter(|p| p.shown()).copied());
            let overlay = g.wins.iter().rev().find(|w| self.settings.badges && self.taskband.overlays.contains_key(w)).copied();
            slots.push(Slot {
                progress: progress.map(|p| (p, phase)),
                overlay,
                key: Some(&g.key),
                pinned: g.pin.is_some(),
                running: !g.wins.is_empty(),
                active: self.model.is_active(g),
                flashing: g.flashing && self.settings.flashing,
                hover: self.hover_v[i + 1],
                press: self.press_v[i + 1],
                focused: focus == Some(i + 1),
                x_offset,
                dragged,
            });
        }
        let focus = self.tray_focus.and_then(|i| self.tray_hits().get(i).copied());
        let drag = self.tray_visual();
        let side = self.side();
        let (hicons, glyphs) = (side.visible_hicons(), side.glyphs());
        let right = RightView {
            layout: &side.layout,
            icons: &hicons,
            glyphs: &glyphs,
            lang: side.lang.as_ref(),
            hover: side.hover,
            pressed: side.pressed,
            focus,
            drag,
        };
        let indeterminate = slots.iter().any(|s| s.progress.is_some_and(|(p, _)| p.state == crate::taskband::ProgressState::Indeterminate));
        // The foreground's recipe comes from this bar's own settled plan, the one `Scene::draw`
        // clears its fill with, never from the desired material a pending apply has not reached.
        let plan = style::settled(self.hwnd, Part::Taskbar).1;
        let dark_theme = self.theme.for_plan(plan.dark);
        let theme = dark_theme.as_ref().unwrap_or(&self.theme);
        let drawn = scene.draw(theme, &slots, &self.clock, &right, row);
        drop(right);
        drop(side);
        match drawn {
            Err(e) => log::line(&format!("draw failed: {e}")),
            // Tells the shell's start check the bar is up, also when auto-hide keeps it hidden.
            // SAFETY: a property on our own window.
            Ok(()) if !self.painted => self.painted = unsafe { SetPropW(self.hwnd, &HSTRING::from(bus::PAINTED_PROP), Some(HANDLE(1 as _))) }.is_ok(),
            Ok(()) => {}
        }
        // SAFETY: timers on our own window.
        unsafe {
            if indeterminate {
                SetTimer(Some(self.hwnd), TIMER_PROGRESS, 33, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), TIMER_PROGRESS);
            }
        }
    }

    /// Applies the taskband messages read so far, in their order.
    fn drain_taskband(&mut self) {
        while let Some(m) = TASKBAND.with(|q| q.borrow_mut().pop()) {
            self.on_taskband(m);
        }
    }

    /// One taskband message (`crate::taskband`), read by `band::read`.
    fn on_taskband(&mut self, m: band::Incoming) {
        match self.taskband.apply(m) {
            band::Change::None => {}
            band::Change::Redraw => self.dirty(),
            band::Change::Overlay(h, img) => {
                if let Some(s) = self.scene.as_mut() {
                    s.set_overlay(h, img);
                }
                self.dirty();
            }
            band::Change::Active(h) => self.set_active(HWND(h as _)),
            band::Change::ThumbBar(h) => {
                let bar = self.taskband.thumbbars.get(&h);
                if let Some(f) = self.thumbs.as_mut()
                    && !f.set_bar(h, bar, &self.theme)
                {
                    let slot = f.slot;
                    self.open_thumbs(slot);
                }
            }
        }
    }

    /// Auto-hide: starts sliding the bar in or out.
    fn slide_to(&mut self, show: bool) {
        if !presence::rearms(self.settings.autohide, self.want_shown, show, self.settled.get()) {
            return;
        }
        self.want_shown = show;
        self.slide_at = Instant::now();
        log::line(&format!("autohide: {}", if show { "show" } else { "hide" }));
        if show {
            self.window.set(super::presence::uncloak(self.hwnd, self.window.get()));
        }
        // SAFETY: timers on our own window.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_HIDE);
            SetTimer(Some(self.hwnd), TIMER_SLIDE, 8, None);
        }
        self.sync_reveal_timer();
    }

    fn sync_reveal_timer(&self) {
        // SAFETY: these timers belong to the bar on this thread.
        unsafe {
            if self.settings.autohide && presence::reveal_due(self.want_shown, self.settled.get()) {
                SetTimer(Some(self.hwnd), TIMER_REVEAL, REVEAL_CHECK_MS, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), TIMER_REVEAL);
            }
        }
    }

    fn fullscreen_changed(&mut self, foreground: HWND) {
        let (hwnd, monitor, scale) = self.ctx();
        let cx = Ctx { hwnd, monitor, scale, theme: &self.theme };
        let asks = self.side().on_foreground(foreground, &cx);
        self.asks(asks);
        if self.side().proto.get().appbars.fullscreen {
            self.slide_to(false);
        }
    }

    fn maybe_reveal(&mut self) {
        if !self.settings.autohide || !presence::reveal_due(self.want_shown, self.settled.get()) {
            return;
        }
        let mut pt = POINT::default();
        // SAFETY: takes a screen-coordinate snapshot, independent of window hit testing.
        if unsafe { GetCursorPos(&mut pt) }.is_err()
            || !S::at_reveal_edge(super::appbars::to_rect(self.monitor), pt.x, pt.y)
        {
            return;
        }
        // The foreground can enter or leave borderless mode without changing windows.
        self.fullscreen_changed(unsafe { GetForegroundWindow() });
        if !self.side().proto.get().appbars.fullscreen {
            self.effects.push(Effect::Topmost(true));
            self.slide_to(true);
        }
    }

    /// Auto-hide: Start, search, quick settings or the notification center came to the front, so
    /// the bar slides in and stays while it is there, as on Windows 11.
    /// `event` is the window a foreground event named: quick settings can take the foreground
    /// while `GetForegroundWindow` still reads null, so that window counts too. A null foreground
    /// gets one more look shortly after.
    fn surface_reveal(&mut self, event: Option<HWND>) {
        // SAFETY: a plain query.
        let current = unsafe { GetForegroundWindow() };
        let shown = !presence::reveal_due(self.want_shown, self.settled.get());
        let (autohide, cached) = (self.settings.autohide, self.side().proto.get().appbars.fullscreen);
        if !autohide || shown {
            return;
        }
        // Only a foreground event arms the second look, so a lasting null foreground polls once.
        let from_event = event.is_some();
        // SAFETY: a visibility read on a window handle (a stale one reads false).
        let event = event.filter(|h| !h.is_invalid() && unsafe { IsWindowVisible(*h) }.as_bool());
        let surface = crate::surfaces::surface_window(event, (!current.is_invalid()).then_some(current), tasks::holds_bar);
        let (fg, holds) = (surface.unwrap_or(current), surface.is_some());
        if !holds && from_event && current.is_invalid() {
            log::line(&format!("autohide: foreground reads null (event {:?}), looking again", event.map(|h| h.0)));
            // SAFETY: a timer on our own window.
            unsafe { SetTimer(Some(self.hwnd), TIMER_SURFACE, 150, None) };
        }
        // Start over a fullscreen app: the cached state is the app's, so read the surface's own.
        let refresh = || {
            self.fullscreen_changed(fg);
            self.side().proto.get().appbars.fullscreen
        };
        if !crate::surfaces::reveal(autohide, shown, holds, cached, refresh) {
            return;
        }
        log::line("autohide: a shell surface holds the bar");
        self.effects.push(Effect::Topmost(true));
        self.slide_to(true);
    }

    /// One slide frame; false once it arrived.
    fn slide_step(&mut self) -> bool {
        let dt = self.slide_at.elapsed().as_secs_f32() * 1000.0;
        self.slide_at = Instant::now();
        let (target, ms) = if self.want_shown { (1.0, S::SHOW_MS) } else { (0.0, S::HIDE_MS) };
        // Linear progress through the slide, eased on placement.
        let step = dt / ms;
        self.shown = if target > self.shown { (self.shown + step).min(1.0) } else { (self.shown - step).max(0.0) };
        self.place_slide();
        if self.shown != target {
            return true;
        }
        if self.settled.get() {
            log::line(&format!("autohide: {} at {:?}", if self.want_shown { "shown" } else { "hidden" }, self.window_rect()));
        }
        // The edge stays watched while the bar is out of sight or its reveal did not settle.
        self.sync_reveal_timer();
        false
    }

    /// Where the slide has the bar, `h_px` tall: right under its monitor out of sight, on the
    /// slide or in place.
    fn slide_top(&self, h_px: i32) -> i32 {
        // Auto-hide just turned off still slides the bar back in.
        if !self.settings.autohide && self.shown >= 1.0 {
            return self.monitor.bottom - h_px;
        }
        let k = if self.want_shown { S::ease_out(self.shown) } else { 1.0 - S::ease_out(1.0 - self.shown) };
        S::slide_top(self.monitor.bottom, h_px, k)
    }

    /// The window state the slide wants now; out of sight, cloaked only on a park clear of every
    /// monitor at this moment.
    fn wanted(&self) -> Presence {
        presence::presence(self.settings.autohide, self.want_shown, self.shown, || super::presence::park_clear(self.monitor, self.h_px))
    }

    /// Moves the bar to its slide spot, noting whether the window is now as the slide wants it.
    fn place_slide(&self) {
        let next = self.wanted();
        // The left `place` gave it, 1 px in from a neighbour monitor's edge (`geom::bar_span`).
        let left = self.window_rect().left;
        let (now, moved) = super::presence::move_to(self.hwnd, left, self.slide_top(self.h_px), self.window.get(), next);
        self.window.set(now);
        self.settled.set(presence::settled(now, next, moved));
    }

    /// Auto-hide: the pointer left; hide unless a flyout or the keyboard keeps the bar.
    fn maybe_hide(&mut self) {
        if !self.settings.autohide {
            return;
        }
        let mut pt = POINT::default();
        // SAFETY: reads the cursor position.
        let cursor_read = unsafe { GetCursorPos(&mut pt) }.is_ok();
        // SAFETY: reads the foreground window.
        let fg = unsafe { GetForegroundWindow() };
        let held_open = self.thumbs.is_some() || self.side().flyout.is_some() || fg == self.hwnd || tasks::holds_bar(fg);
        let bar = S::hold_rect(super::appbars::to_rect(self.monitor), super::appbars::to_rect(self.window_rect()));
        if !cursor_read || !S::should_hide(bar, pt.x, pt.y, held_open) {
            // SAFETY: a timer on our own window.
            unsafe { SetTimer(Some(self.hwnd), TIMER_HIDE, S::HIDE_DELAY_MS, None) };
            return;
        }
        self.slide_to(false);
    }

    /// Settings changed in the registry: true when the layout must be redone.
    fn reload_settings(&mut self) -> bool {
        let s = settings::read();
        if s == self.settings {
            return false;
        }
        let autohide_changed = s.autohide != self.settings.autohide;
        self.settings = s;
        if autohide_changed {
            let switch = S::autohide_switched(s.autohide, self.shown);
            self.shown = switch.from;
            self.want_shown = switch.show;
            self.slide_at = Instant::now();
            log::line(&format!("autohide: switched {} ({switch:?})", if s.autohide { "on" } else { "off" }));
            // SAFETY: timers on our own window; the slide runs from where the bar is now.
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_HIDE);
                let _ = KillTimer(Some(self.hwnd), TIMER_SLIDE);
                if switch.slide {
                    SetTimer(Some(self.hwnd), TIMER_SLIDE, 8, None);
                }
            }
            self.sync_reveal_timer();
        }
        true
    }

    fn animate(&mut self) {
        self.last_step = Instant::now();
        // SAFETY: a timer on our own window.
        unsafe { SetTimer(Some(self.hwnd), TIMER_ANIM, 16, None) };
    }

    fn step(&mut self) -> bool {
        let dt = self.last_step.elapsed().as_secs_f32() * 1000.0;
        self.last_step = Instant::now();
        let mut moving = false;
        for i in 0..self.hover_v.len() {
            let h = if self.hover == Some(i) { 1.0 } else { 0.0 };
            let p = if self.pressed == Some(i) && self.hover == Some(i) { 1.0 } else { 0.0 };
            moving |= G::fade(&mut self.hover_v[i], h, dt);
            moving |= G::fade(&mut self.press_v[i], p, dt);
        }
        self.center_drag.animate(dt, self.hover_v.len()) || self.tray_drag.is_some() || moving
    }

    fn set_hover(&mut self, slot: Option<usize>) {
        if slot != self.hover {
            self.hover = slot;
            self.animate();
        }
    }

    /// What a pointer click on slot `i` does.
    fn activate_slot(&mut self, i: usize, new_instance: bool) {
        if i == 0 {
            self.effects.push(Effect::Post(bus::Command::StartToggle));
            return;
        }
        self.use_slot(i, |model, group| Some(model.click(group, new_instance)));
    }

    fn use_slot(&mut self, i: usize, action: impl FnOnce(&Model, &Group) -> Option<Action>) {
        let Some(g) = self.groups.get(i - 1).cloned() else { return };
        let pin = g.pin.and_then(|p| self.pins[p].item.as_ref());
        if g.pin.is_some() && pin.is_none() {
            return;
        }
        let Some(action) = action(&self.model, &g) else { return };
        if action != Action::Launch {
            log::line(&format!("click {i} {}: {action:?}", g.app_key()));
        }
        match action {
            Action::Activate(h) => self.effects.push(Effect::Activate(HWND(h as _))),
            Action::Minimize(h) => self.effects.push(Effect::Minimize(HWND(h as _))),
            Action::ChooseWindow => self.open_thumbs(i),
            Action::Launch => {
                let explorer = g.key == crate::task_windows::EXPLORER_KEY || g.key.ends_with("\\explorer.exe")
                    || pin.is_some_and(|pin| pin.file_explorer);
                if explorer {
                    // Starting explorer.exe would make it the shell: File Explorer is our Files part.
                    self.effects.push(Effect::Post(bus::Command::FilesOpen));
                } else {
                    let launch = if let Some(pin) = pin {
                        pin.launch.clone()
                    } else if !g.key.contains('\\') {
                        let id = self.ids.get(&g.key).cloned().unwrap_or_else(|| g.key.clone());
                        let exe = g.wins.iter().filter_map(|h| self.exes.get(h))
                            .find_map(|path| crate::model::relaunch_exe(path))
                            .map(str::to_owned);
                        Launch::Aumid { id, exe }
                    } else {
                        let Some(exe) = g.wins.first().and_then(|h| self.exes.get(h)) else { return };
                        Launch::Path(exe.clone())
                    };
                    let click = LaunchClick { slot: i, key: g.app_key().to_owned() };
                    self.effects.push(Effect::Launch(launch, Some(click)));
                }
                G::acknowledge_launch(&mut self.press_v[i]);
                self.animate();
            }
        }
    }

    fn slot_at(&self, lp: LPARAM) -> (Option<usize>, bool) {
        let x = (lp.0 & 0xffff) as i16 as f32 / self.scale();
        let row = self.row();
        (row.at(x), row.in_clock(x))
    }

    fn reposition(&mut self) {
        self.side().leave_tip();
        self.monitor = primary_monitor();
        self.scene = None;
        // Straight to its slide spot: a parked bar never passes through its shown rect.
        match place(self.hwnd, self.monitor, &self.theme, |h_px| self.slide_top(h_px)) {
            Ok((h, s)) => {
                self.h_px = h;
                self.scene = Some(s);
                self.place_slide();
                // SAFETY: refresh coverage against the new display layout.
                self.fullscreen_changed(unsafe { GetForegroundWindow() });
                if self.side().proto.get().appbars.fullscreen {
                    self.effects.push(Effect::Topmost(false));
                }
                if let Some(scene) = self.scene.as_mut() {
                    // Badges were drawn at the old scale: redraw them at the new one.
                    for (h, img) in &self.taskband.images {
                        scene.set_overlay(*h, Some(img.clone()));
                    }
                }
                let m = self.monitor;
                // SAFETY: reads our own window's DPI.
                let dpi = unsafe { GetDpiForWindow(self.hwnd) };
                log::line(&format!("reposition: monitor {},{} {}x{} dpi {dpi} bar {h} px at {:?}", m.left, m.top, m.right - m.left, m.bottom - m.top, self.window_rect()));
                self.effects.push(Effect::WorkArea);
                self.rebuild();
                self.paint();
            }
            Err(e) => log::line(&format!("reposition failed: {e}")),
        }
    }

    fn on_shellhook(&mut self, code: usize, lp: LPARAM) -> LRESULT {
        let h = HWND(lp.0 as _);
        if code as u32 != HSHELL_REDRAW {
            log::line(&format!("shell hook {code:#x} {:#x}", lp.0));
        }
        if bus::shell_hook_sink::taskman_only(code)
            && let Some(sink) = bus::shell_hook_sink::get()
        {
            // SAFETY: a posted copy of this message to twinui's window in this process; lParam is
            // a window handle or a plain value for these codes, never a pointer.
            unsafe {
                let _ = PostMessageW(Some(HWND(sink as _)), self.shellhook, WPARAM(code), lp);
            }
        }
        match code as u32 {
            HSHELL_REDRAW => {
                self.window_icon_changed(h);
                self.refresh(h);
            }
            HSHELL_WINDOWCREATED | HSHELL_WINDOWREPLACED => self.refresh(h),
            HSHELL_WINDOWDESTROYED => {
                let (hwnd, monitor, scale) = self.ctx();
                let a = self.side().prune(&Ctx { hwnd, monitor, scale, theme: &self.theme });
                self.asks(a);
                self.remove_task(lp.0);
                // SAFETY: recheck even when the last foreground window closes without a successor.
                self.fullscreen_changed(unsafe { GetForegroundWindow() });
            }
            HSHELL_WINDOWACTIVATED => {
                self.set_active(h);
                self.surface_reveal(None);
            }
            HSHELL_GETMINRECT => return self.min_rect(lp),
            HSHELL_APPCOMMAND => return self.app_command(lp),
            _ => match code {
                HSHELL_RUDEAPPACTIVATED => {
                    self.set_active(h);
                    self.surface_reveal(None);
                }
                HSHELL_FLASH => {
                    if !self.model.contains(lp.0) {
                        self.refresh(h);
                        self.task_lookup.set_flash(lp.0, true);
                    }
                    if self.model.set_flash(lp.0, true) {
                        self.dirty();
                    }
                }
                _ => {}
            },
        }
        LRESULT(0)
    }

    /// HSHELL_APPCOMMAND: media and volume keys the foreground app left unhandled. TRUE when taken.
    fn app_command(&mut self, lp: LPARAM) -> LRESULT {
        use crate::appcommand::{Action, action};
        let taken = match action(lp.0) {
            Some(Action::Media(key)) => {
                super::media_keys::send(key);
                true
            }
            Some(Action::Volume(key)) => self.sources.volume_key(key),
            None => false,
        };
        LRESULT(taken as isize)
    }

    /// HSHELL_GETMINRECT: the button's screen rect, where the minimize animation lands.
    fn min_rect(&mut self, lp: LPARAM) -> LRESULT {
        if lp.0 == 0 {
            return LRESULT(0);
        }
        // SAFETY: for HSHELL_GETMINRECT, lParam points to a SHELLHOOKINFO for this call.
        let info = unsafe { &mut *(lp.0 as *mut SHELLHOOKINFO) };
        let id = info.hwnd.0 as isize;
        let Some(gi) = self.groups.iter().position(|g| g.wins.contains(&id)) else {
            log::line(&format!("getminrect {id:#x}: no button"));
            return LRESULT(0);
        };
        let row = self.row();
        if gi + 1 >= row.buttons {
            return LRESULT(0);
        }
        let (l, t, r, b) = row.slot_rect(gi + 1);
        let k = self.scale();
        let mut wr = RECT::default();
        // SAFETY: reads our own window's rect.
        let _ = unsafe { GetWindowRect(self.hwnd, &mut wr) };
        info.rc = RECT {
            left: wr.left + (l * k).round() as i32,
            top: wr.top + (t * k).round() as i32,
            right: wr.left + (r * k).round() as i32,
            bottom: wr.top + (b * k).round() as i32,
        };
        log::line(&format!("getminrect {id:#x}: button {} at {},{} {}x{}", gi + 1, info.rc.left, info.rc.top, info.rc.right - info.rc.left, info.rc.bottom - info.rc.top));
        LRESULT(1)
    }

    fn window_rect(&self) -> RECT {
        let mut wr = RECT::default();
        // SAFETY: reads our own window's rect.
        let _ = unsafe { GetWindowRect(self.hwnd, &mut wr) };
        wr
    }

    /// The bar's rect once shown: popups anchor on it, even while the auto-hide slide moves it.
    fn shown_rect(&self) -> RECT {
        let wr = self.window_rect();
        let top = crate::anchor::shown_top(self.monitor.bottom, wr.top, wr.bottom);
        RECT { top, bottom: top + (wr.bottom - wr.top), ..wr }
    }

    /// The icon of a group in Windows' order (`icon_order`): its pin; its AppsFolder entry when
    /// it has an AppUserModelID; its first window's own icon; then its exe.
    fn group_image(&self, g: &Group, px: i32) -> Option<shelldata::Image> {
        self.group_image_from(g, px).map(|(image, _)| image)
    }

    /// `group_image` and the source that gave it.
    fn group_image_from(&self, g: &Group, px: i32) -> Option<(shelldata::Image, icon_order::Source)> {
        if let Some(p) = g.pin {
            return self.pins[p].item.as_ref()?.icon.clone().map(|image| (image, icon_order::Source::Pin));
        }
        let aumid = !g.key.contains('\\');
        icon_order::sources(false, aumid).iter().find_map(|&source| match source {
            icon_order::Source::Pin => None,
            icon_order::Source::AppsFolder => {
                let id = self.ids.get(&g.key).cloned().unwrap_or_else(|| g.key.clone());
                items::apps_folder_item(&id).and_then(|i| shelldata::icons::icon_for_item(&i, px))
            }
            icon_order::Source::Window => g
                .wins
                .first()
                .and_then(|h| window_icon::handle(HWND(*h as _)))
                .and_then(|icon| trayhost::icon_image(icon, px)),
            icon_order::Source::Exe => {
                let exe = g.wins.first().and_then(|h| self.exes.get(h)).cloned().unwrap_or_else(|| g.key.clone());
                shelldata::icons::icon_for_path(&exe, px)
            }
        }.map(|image| (image, source)))
    }

    /// HSHELL_REDRAW: a window of an unpinned button that now answers another icon handle
    /// (WM_SETICON) gets its button's icon loaded again.
    fn window_icon_changed(&mut self, h: HWND) {
        let id = h.0 as isize;
        let Some(g) = self.groups.iter().find(|g| g.pin.is_none() && g.wins.first() == Some(&id)) else { return };
        let icon = window_icon::handle(h).unwrap_or(0);
        if self.win_icons.insert(id, icon) == Some(icon) {
            return;
        }
        let key = g.key.clone();
        if let Some(scene) = self.scene.as_mut()
            && scene.forget_icon(&key)
        {
            log::line(&format!("icon {key}: window {id:#x} set icon {icon:#x}, reloading"));
            self.load_icons();
            self.dirty();
        }
    }

    fn close_thumbs(&mut self) {
        self.thumbs = None;
        self.thumb_want = None;
        // SAFETY: our own timers.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_OPEN);
            let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_CLOSE);
            let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_PEEK);
        }
    }

    fn finish_thumb_close(&mut self) {
        // SAFETY: stops our timer and checks the current pointer after queued leave messages.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_THUMB_CLOSE) };
        let Some(flyout) = &self.thumbs else { return };
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
            let window = unsafe { WindowFromPoint(cursor) };
            let button_x = (cursor.x - self.window_rect().left) as f32 / self.scale();
            if window == flyout.hwnd || (window == self.hwnd && self.row().at(button_x) == Some(flyout.slot)) {
                return;
            }
        }
        log::line("thumbnails closed");
        self.close_thumbs();
    }

    /// The pointer is over `slot` (None: elsewhere): starts, switches or ends the thumbnails.
    fn thumb_hover(&mut self, slot: Option<usize>) {
        use crate::thumbs::{HoverStep, hover_step};
        let slot = slot.filter(|&i| i > 0 && self.groups.get(i - 1).is_some_and(|g| !g.wins.is_empty()));
        let open = self.thumbs.as_ref().map(|f| f.slot);
        // SAFETY: timers on our own window.
        unsafe {
            match hover_step(open, self.thumb_want, slot, self.menu_up) {
                HoverStep::Keep => {}
                HoverStep::Stay => {
                    let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_CLOSE);
                }
                HoverStep::Switch(i) => self.open_thumbs(i),
                HoverStep::CloseSoon => {
                    SetTimer(Some(self.hwnd), TIMER_THUMB_CLOSE, THUMB_CLOSE_MS, None);
                }
                HoverStep::Arm(i) => {
                    self.thumb_want = Some(i);
                    let mut ms = 400u32;
                    let _ = SystemParametersInfoW(SPI_GETMOUSEHOVERTIME, 0, Some(&mut ms as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
                    SetTimer(Some(self.hwnd), TIMER_THUMB_OPEN, ms.max(1), None);
                }
                HoverStep::Disarm => {
                    self.thumb_want = None;
                    let _ = KillTimer(Some(self.hwnd), TIMER_THUMB_OPEN);
                }
                HoverStep::Close => self.close_thumbs(),
            }
        }
    }

    /// A menu of the bar opens (true) or closes: no thumbnail flyout while it shows.
    fn set_menu_up(&mut self, up: bool) {
        self.menu_depth = if up { self.menu_depth + 1 } else { self.menu_depth.saturating_sub(1) };
        self.menu_up = self.menu_depth > 0;
        if up {
            self.close_thumbs();
            self.side().leave_tip();
        }
    }

    fn open_thumbs(&mut self, i: usize) {
        self.close_thumbs();
        self.side().leave_tip();
        let row = self.row();
        if i >= row.buttons {
            return;
        }
        let Some(g) = self.groups.get(i - 1).cloned() else { return };
        let wins: Vec<HWND> = g.wins.iter().map(|h| HWND(*h as _)).collect();
        let k = self.scale();
        let icon = self.group_image(&g, (16.0 * k).round() as i32);
        let wr = self.shown_rect();
        let anchor = wr.left + (row.cx(i) * k).round() as i32;
        let t = Instant::now();
        let bars = g.wins.iter().map(|h| self.taskband.thumbbars.get(h).cloned()).collect();
        match ThumbFlyout::open(i, wins, bars, icon, anchor, wr.top, k, &self.theme) {
            Ok(f) => {
                let mut r = RECT::default();
                // SAFETY: reads the flyout's rect.
                let _ = unsafe { GetWindowRect(f.hwnd, &mut r) };
                log::line(&format!("thumbnails open: button {i} {}, {} windows at {},{} {}x{} in {} ms", g.app_key(), g.wins.len(), r.left, r.top, r.right - r.left, r.bottom - r.top, t.elapsed().as_millis()));
                self.thumbs = Some(f);
            }
            Err(e) => log::line(&format!("thumbnails: {e}")),
        }
    }

    /// A mouse message on the thumbnail flyout.
    fn thumbs_mouse(&mut self, msg: u32, x: i32, y: i32) {
        let Some(f) = self.thumbs.as_mut() else { return };
        let hwnd = self.hwnd;
        if matches!(msg, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONDBLCLK) {
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: f.hwnd, dwHoverTime: 0 };
            // SAFETY: tracks the pointer leaving our flyout; stops its close timer.
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
                let _ = KillTimer(Some(hwnd), TIMER_THUMB_CLOSE);
            }
        }
        match f.button_mouse(msg, x, y, &self.theme) {
            ButtonEvent::NotMine => {}
            ButtonEvent::Handled => return,
            ButtonEvent::Clicked { window, id, dismiss } => {
                let wp = crate::thumbbar::click_wparam(id);
                // SAFETY: tells the app its thumbnail button was clicked, as Explorer does; a stale handle only fails.
                let ok = unsafe { PostMessageW(Some(window), WM_COMMAND, WPARAM(wp), LPARAM(0)) }.is_ok();
                log::line(&format!("thumbnail button click {:?}: id {id}, WM_COMMAND {wp:#x} posted {ok}, dismiss {dismiss}", window.0));
                if dismiss {
                    self.close_thumbs();
                }
                return;
            }
        }
        match msg {
            WM_MOUSEMOVE => {
                let h = f.hit(x, y);
                if h != f.hover {
                    if h.map(|(i, _)| i) != f.hover.map(|(i, _)| i) {
                        f.end_peek();
                        // SAFETY: restart the dwell timer for the new thumbnail, if any.
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_THUMB_PEEK);
                            if h.is_some() {
                                SetTimer(Some(hwnd), TIMER_THUMB_PEEK, THUMB_PEEK_MS, None);
                            }
                        }
                    }
                    f.hover = h;
                    f.draw(&self.theme);
                }
            }
            WM_MOUSELEAVE => {
                f.presses.cancel();
                f.end_peek();
                f.hover = None;
                f.draw(&self.theme);
                // SAFETY: timers on our own window.
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_THUMB_PEEK);
                    SetTimer(Some(hwnd), TIMER_THUMB_CLOSE, THUMB_CLOSE_MS, None);
                }
            }
            WM_CANCELMODE | WM_CAPTURECHANGED => f.presses.cancel(),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => {
                let middle = matches!(msg, WM_MBUTTONDOWN | WM_MBUTTONDBLCLK);
                if !middle && let Some(step) = f.scroll_at(x, y) {
                    f.presses.down_scroll(step);
                } else {
                    f.presses.down(f.hit(x, y), middle, f.hover);
                }
            }
            WM_LBUTTONUP | WM_MBUTTONUP => {
                use crate::thumbs::Release;
                let middle = msg == WM_MBUTTONUP;
                if !middle && let Some(step) = f.scroll_at(x, y) {
                    if f.presses.release_scroll(step) && f.scroll(step, &self.theme) {
                        // SAFETY: the previous row's dwell timer belongs to our bar.
                        let _ = unsafe { KillTimer(Some(hwnd), TIMER_THUMB_PEEK) };
                    }
                    return;
                }
                match f.presses.release(f.hit(x, y), middle) {
                    Some(Release::Close(i)) => {
                        let w = f.wins[i];
                        log::line(&format!("thumbnail close {:?}", w.0));
                        // SAFETY: asks the window to close, like its own close button.
                        let _ = unsafe { PostMessageW(Some(w), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
                    }
                    Some(Release::Activate(i)) => {
                        let w = f.wins[i];
                        log::line(&format!("thumbnail click {:?}", w.0));
                        self.effects.push(Effect::Activate(w));
                    }
                    None => return,
                }
                self.close_thumbs();
            }
            _ => {}
        }
    }

    fn jump_list(&mut self, i: usize) -> Option<JumpMenu> {
        self.close_thumbs();
        let g = self.groups.get(i - 1)?.clone();
        let pinned = match g.pin {
            Some(p) => Some(self.pins[p].item.as_ref()?),
            None => None,
        };
        let id = self.ids.get(g.app_key()).cloned().unwrap_or_else(|| g.app_key().to_owned());
        let exe = g.wins.first().and_then(|h| self.exes.get(h)).cloned().unwrap_or_else(|| g.app_key().to_owned());
        let t = Instant::now();
        // Start_TrackDocs off (Settings > Start) also empties the jump lists' recent items.
        let track_docs = reg_dword(w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"), w!("Start_TrackDocs")).unwrap_or(1) != 0;
        let recent = if g.key.contains('\\') || !track_docs { Vec::new() } else { jumplist::recent(&id, 10) };
        let app = match pinned {
            Some(pin) if !pin.name.is_empty() => pin.name.clone(),
            _ => jumplist::app_name(&id, &exe),
        };
        let input = jump::Input {
            app,
            recent: recent.iter().map(|r| r.0.clone()).collect(),
            pinned_to_bar: g.pin.is_some(),
            windows: g.wins.len(),
            end_task: reg_dword(w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings"), w!("TaskbarEndTask")).unwrap_or(0) != 0,
            ..Default::default()
        };
        let fr = menu::french();
        let nodes = jump::build(&input, fr)
            .into_iter()
            .map(|e| match e {
                jump::Entry::Header(h) => menu::Node::Header(h.to_string()),
                jump::Entry::Item(id, l) => {
                    let glyph = match id {
                        jump::ID_LAUNCH => '\u{E8A7}',
                        jump::ID_UNPIN => '\u{E77A}',
                        jump::ID_PIN => '\u{E718}',
                        jump::ID_CLOSE => '\u{E711}',
                        jump::ID_END_TASK => '\u{E71A}',
                        jump::ID_PINNED..jump::ID_RECENT => '\u{E718}',
                        jump::ID_RECENT..jump::ID_TASK => '\u{E81C}',
                        _ => '\u{E8A7}',
                    };
                    menu::Node::Item(id, l, glyph)
                }
                jump::Entry::Separator => menu::Node::Separator,
            })
            .collect::<Vec<_>>();
        log::line(&format!("jump list {i} {} (app id {id}): {} recent, {} entries in {} ms", g.app_key(), recent.len(), nodes.len(), t.elapsed().as_millis()));
        let k = self.scale();
        let wr = self.shown_rect();
        let x = wr.left + (self.row().cx(i) * k).round() as i32;
        let pin_request = if let Some(pin) = g.pin {
            let pidl = self.pins[pin].source.and_then(|slot| self.native_pins.get(slot))?;
            PinRequest::RemoveButton { key: g.app_key().to_owned(), pidl: pidl.clone() }
        } else {
            PinRequest::App { id, exe: g.wins.first().and_then(|h| self.exes.get(h)).cloned(), pin: true }
        };
        Some(JumpMenu {
            owner: self.hwnd,
            x,
            y: wr.top,
            key: g.key,
            nodes,
            recent: recent.into_iter().map(|r| r.1).collect(),
            pin_request,
        })
    }

    fn jump_pick(&mut self, menu: JumpMenu, p: jump::Pick) {
        let JumpMenu { key, recent, pin_request, .. } = menu;
        if matches!(p, jump::Pick::Pin | jump::Pick::Unpin) {
            log::line(&jump::pin_action_log(&key, p));
            if self.pin_changes.send(pin_request).is_err() {
                log::line("Taskband pin worker unavailable");
            }
            return;
        }
        let Some(index) = self.groups.iter().position(|g| g.key == key) else { return };
        let g = self.groups[index].clone();
        let i = index + 1;
        log::line(&format!("jump list {} {}: {p:?}", i, g.app_key()));
        match p {
            jump::Pick::Launch => self.activate_slot(i, true),
            jump::Pick::Close => {
                for h in &g.wins {
                    // SAFETY: asks each window to close, like its own close button.
                    let _ = unsafe { PostMessageW(Some(HWND(*h as _)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
                }
            }
            jump::Pick::EndTask => {
                let others: Vec<isize> = self.groups.iter().filter(|o| o.key != g.key).flat_map(|o| o.wins.iter().copied()).collect();
                actions::end_task(&g.wins, &others);
            }
            jump::Pick::Recent(n) => {
                if let Some(path) = recent.get(n) {
                    self.effects.push(Effect::Launch(Launch::Path(path.clone()), None));
                }
            }
            jump::Pick::Pin | jump::Pick::Unpin | jump::Pick::Pinned(_) | jump::Pick::Task(_) => {}
        }
    }

    /// What Win+B moves over, left to right.
    fn tray_hits(&self) -> Vec<Hit> {
        let l = &self.side().layout;
        let mut v = Vec::new();
        if l.chevron.is_some() {
            v.push(Hit::Chevron);
        }
        v.extend((0..l.icons.len()).map(Hit::Icon));
        if l.lang.is_some() {
            v.push(Hit::Lang);
        }
        v.push(Hit::QuickSettings);
        v.push(Hit::Clock);
        v
    }

    fn on_command(&mut self, cmd: bus::Command, arg: isize) {
        log::line(&format!("command {cmd:?} {arg}"));
        match cmd {
            bus::Command::TaskbarNth | bus::Command::TaskbarNthNew if arg > 0 => {
                self.use_slot(arg as usize, |model, group| {
                    Some(model.shortcut(group, cmd == bus::Command::TaskbarNthNew))
                });
            }
            bus::Command::TaskbarNthRecent if arg > 0 => {
                self.use_slot(arg as usize, Model::last_active);
            }
            bus::Command::WinX => self.effects.push(Effect::WinX { keyboard: true }),
            bus::Command::TrayFocus | bus::Command::TaskbarFocus => {
                self.slide_to(true);
                if cmd == bus::Command::TrayFocus {
                    self.on_command_focus(true);
                } else {
                    self.on_command_focus(false);
                }
            }
            bus::Command::Shutdown => self.effects.push(Effect::Quit),
            _ => {}
        }
    }

    fn on_command_focus(&mut self, tray: bool) {
        match tray {
            true => {
                self.focus = None;
                self.tray_focus = Some(0);
                self.effects.push(Effect::FocusBar);
                self.paint();
            }
            false => {
                self.tray_focus = None;
                // Start even when an embedded window hides every button, so
                // Escape still hands the keyboard back.
                let n = self.row().buttons;
                self.focus = Some(pins::Focus::at(usize::from(n > 1), &self.groups, &self.pins));
                self.effects.push(Effect::FocusBar);
                self.paint();
            }
        }
    }

    fn on_tray_key(&mut self, f: usize, vk: u16) -> bool {
        let hits = self.tray_hits();
        let n = hits.len();
        match vk {
            v if v == VK_LEFT.0 => self.tray_focus = Some((f + n - 1) % n),
            v if v == VK_RIGHT.0 => self.tray_focus = Some((f + 1) % n),
            v if v == VK_RETURN.0 || v == VK_SPACE.0 => {
                let hit = hits.get(f).copied();
                log::line(&format!("tray key select {hit:?}"));
                let (hw, m, k) = self.ctx();
                let cx = Ctx { hwnd: hw, monitor: m, scale: k, theme: &self.theme };
                self.side().on_down(hit, TrayEvent::LeftDown);
                let a = self.side().on_up(hit, false, &cx);
                self.asks(a);
            }
            v if v == VK_ESCAPE.0 => {
                self.tray_focus = None;
                if let Some(a) = self.model.active {
                    self.effects.push(Effect::Activate(HWND(a as _)));
                }
            }
            _ => return false,
        }
        self.paint();
        true
    }

    fn on_key(&mut self, vk: u16) -> bool {
        if let Some(f) = self.tray_focus {
            return self.on_tray_key(f, vk);
        }
        if self.focus.is_some() && vk == VK_ESCAPE.0 {
            self.focus = None;
            if let Some(a) = self.model.active {
                self.effects.push(Effect::Activate(HWND(a as _)));
            }
            self.paint();
            return true;
        }
        self.keep_focus_shown();
        let n = self.row().buttons;
        let slot = self.focus_slot().filter(|&f| f < n);
        match (vk, slot) {
            (v, Some(f)) if v == VK_APPS.0 => {
                self.effects.push(if f == 0 { Effect::WinX { keyboard: true } } else { Effect::JumpList(f) });
                return true;
            }
            (v, f) if v == VK_LEFT.0 && n > 0 && self.focus.is_some() => {
                let next = f.map_or(n - 1, |f| (f + n - 1) % n);
                self.focus = Some(pins::Focus::at(next, &self.groups, &self.pins));
            }
            (v, f) if v == VK_RIGHT.0 && n > 0 && self.focus.is_some() => {
                let next = f.map_or(0, |f| (f + 1) % n);
                self.focus = Some(pins::Focus::at(next, &self.groups, &self.pins));
            }
            (v, Some(f)) if v == VK_RETURN.0 || v == VK_SPACE.0 => {
                self.focus = None;
                if f == 0 {
                    self.activate_slot(f, false);
                } else {
                    self.use_slot(f, |model, group| Some(model.shortcut(group, false)));
                }
            }
            _ => return false,
        }
        self.paint();
        true
    }

    /// Move keyboard focus off a button an embedded window now hides, onto
    /// the last one still shown. With none shown the focus stays where it
    /// was, so Escape still hands the keyboard back to the active window.
    fn keep_focus_shown(&mut self) {
        let Some(slot) = self.focus_slot() else { return };
        if let Some(shown) = G::shown_focus(slot, self.row().buttons).filter(|&s| s != slot) {
            self.focus = Some(pins::Focus::at(shown, &self.groups, &self.pins));
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match std::panic::catch_unwind(|| handle(hwnd, msg, wp, lp)) {
        Ok(Some(r)) => r,
        // SAFETY: default handling for messages we do not take.
        Ok(None) => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        Err(_) => {
            PANICKED.with(|p| p.set(true));
            // SAFETY: ends this thread's loop; run() tears down and panics again for the shell.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
    }
}

fn handle(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if BAR.with(|b| b.busy()) {
        match when_busy(hwnd == bar_hwnd(), msg, wp) {
            WhenBusy::Keep => {
                KEPT.with(|k| k.keep((msg, wp.0, lp.0)));
                return Some(LRESULT(0));
            }
            WhenBusy::Lose => {
                if matches!(msg, WM_CANCELMODE | WM_CAPTURECHANGED) {
                    // The drag that held the capture is cancelled once the bar is free.
                    CAPTURES.with(|c| c.lost_while_busy());
                }
                if let Some(n) = DROPPED.with(|d| d.count(msg)) {
                    log::line(&format!("message {msg:#x} ({:#x}) lost: the bar was busy ({n} so far)", wp.0));
                }
            }
            WhenBusy::Pass => {}
        }
    }
    if msg == bus::MSG_TASKBAR_PINS_CHANGED {
        with_bar(|b| b.reload_native_pins())?;
        return Some(LRESULT(0));
    }
    if msg == bus::MSG_COMMAND {
        let (cmd, arg) = bus::decode(wp, lp)?;
        with_bar(|b| b.on_command(cmd, arg))?;
        return Some(LRESULT(0));
    }
    if msg == WM_COPYDATA && hwnd != bar_hwnd() {
        // Answered without the bar: the pin worker has its own channel.
        if hwnd.0 as isize != CMD_HWND.with(|c| c.get()) {
            return Some(LRESULT(0));
        }
        // SAFETY: this is the synchronous WM_COPYDATA payload supplied by Windows.
        let Some((id, pin)) = (unsafe { bus::taskbar_pin::receive(lp) }) else {
            return Some(LRESULT(0));
        };
        let accepted = PIN_CHANGES.with(|p| p.borrow().as_ref().is_some_and(|s| s.send(PinRequest::App { id, exe: None, pin }).is_ok()));
        return Some(LRESULT(isize::from(accepted)));
    }
    if hwnd != bar_hwnd() {
        return popup_message(hwnd, msg, wp, lp);
    }
    if msg == WM_COPYDATA {
        return Some(tray_call(hwnd, lp));
    }
    if SHELLHOOK.with(|s| s.get()) == msg {
        return with_bar(|b| b.on_shellhook(wp.0, lp));
    }
    if (crate::taskband::MSG_ACTIVE_ALT..=crate::taskband::MSG_TAB_PROPERTIES).contains(&msg) {
        // Read now: the sender's shared block and icon copy last only until this returns.
        // SAFETY: a DPI read on our own window.
        let px = (band::OVERLAY * unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0).round() as i32;
        if let Some(m) = band::read(msg, wp, lp, px) {
            TASKBAND.with(|q| q.borrow_mut().push(m.window(), m));
            if with_bar(|b| b.drain_taskband()).is_none() {
                log::line(&format!("taskband {msg:#x}: bar busy, applied once free"));
                // SAFETY: posts to our own window.
                let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_TASKBAND, WPARAM(0), LPARAM(0)) };
            }
            return Some(LRESULT(0));
        }
    }
    match msg {
        notification_state::QUERY => {
            let state = BAR.with(|bar| bar.read(|bar| (bar.notification_session, bar.monitor)).ok());
            let (session, bounds) = state.unwrap_or_else(|| (Default::default(), primary_monitor()));
            let notification = notification_state::query(session.inactive(), || {
                // SAFETY: a foreground snapshot also handles a closed app with no successor.
                let fg = unsafe { GetForegroundWindow() };
                fullscreen::covered_monitors(fg).contains(&fullscreen::monitor_at(&bounds))
            });
            Some(LRESULT(notification.0 as isize))
        }
        WM_WTSSESSION_CHANGE => with_bar(|b| {
            b.notification_session.changed(wp.0 as u32);
            LRESULT(0)
        }),
        WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
        WM_APP_ASKS => with_bar(|b| {
            if let Some(a) = LATER.with(|l| l.take()) {
                b.asks(a);
            }
            LRESULT(0)
        }),
        WM_APP_STATUS | WM_APP_AUDIO_OUTPUT | WM_POWERBROADCAST => with_bar(|b| {
            if msg == WM_APP_AUDIO_OUTPUT {
                b.sources.output_changed();
            }
            // The status read waits on COM with the side free: a tray call nested in it is answered.
            let sources = &b.sources;
            let changed = lent::refresh(&b.side, || sources.read(), |s, v| s.set_status(v));
            if changed {
                b.paint();
                let (hwnd, monitor, scale) = b.ctx();
                b.side().refresh_status_tip(&Ctx { hwnd, monitor, scale, theme: &b.theme });
            }
            LRESULT(1)
        }),
        WM_APP_INPUT_LANG => with_bar(|b| {
            let badge = b.input_switch.badge();
            let (hwnd, monitor, scale) = b.ctx();
            if b.side().set_lang(badge, &Ctx { hwnd, monitor, scale, theme: &b.theme }) {
                b.paint();
            }
            LRESULT(0)
        }),
        WM_APP_CLOSE_FLYOUT => with_bar(|b| {
            if b.tray_drag.is_none() {
                b.side().close_flyout_of(wp.0 as u32);
            }
            LRESULT(0)
        }),
        WM_APP_SETTING => {
            while let Some((action, name)) = SETTINGS_KEPT.with(|s| s.next()) {
                log::line(&format!("setting change {action:#x} [{name}] applied after the bar was busy"));
                setting_change(action, &name);
            }
            Some(LRESULT(0))
        }
        WM_RBUTTONDOWN => with_bar(|b| {
            let h = b.right_hit(lp);
            if b.side().on_down(h, TrayEvent::RightDown) {
                b.effects.push(Effect::Capture(true));
                b.paint();
            }
            LRESULT(0)
        }),
        WM_RBUTTONUP => with_bar(|b| {
            let h = b.right_hit(lp);
            if h.is_none() && b.side().pressed.is_none() {
                if let (Some(i), _) = b.slot_at(lp) {
                    log::line(&format!("right click on button {i}"));
                    b.effects.push(if i == 0 { Effect::WinX { keyboard: false } } else { Effect::JumpList(i) });
                    return LRESULT(0);
                }
                let wr = b.window_rect();
                let x = wr.left + (lp.0 & 0xffff) as i16 as i32;
                if (wr.left..wr.right).contains(&x) && (0..wr.bottom - wr.top).contains(&((lp.0 >> 16) as i16 as i32)) {
                    b.effects.push(Effect::Context(context::Kind::Taskbar, x, b.shown_rect().top));
                }
            }
            let (hw, m, k) = b.ctx();
            let cx = Ctx { hwnd: hw, monitor: m, scale: k, theme: &b.theme };
            let a = b.side().on_up(h, true, &cx);
            b.effects.push(Effect::Capture(false));
            b.asks(a);
            b.paint();
            LRESULT(0)
        }),
        WM_APP_DIRTY => with_bar(|b| {
            b.dirty_posted = false;
            b.rebuild();
            b.paint();
            LRESULT(0)
        }),
        WM_APP_TASKBAND => with_bar(|b| {
            b.drain_taskband();
            LRESULT(0)
        }),
        WM_APP_EMBEDDED => with_bar(|b| {
            let left = b.tray_left();
            let scale = b.scale();
            let before = b.embedded.limit(left, scale);
            b.embedded.refresh(hwnd);
            if b.embedded.limit(left, scale) != before {
                b.keep_focus_shown();
                b.paint();
            }
            LRESULT(0)
        }),
        pin_worker::MESSAGE => with_bar(|b| {
            b.receive_pins();
            LRESULT(0)
        }),
        task_lookup::MESSAGE => with_bar(|b| {
            b.receive_tasks();
            LRESULT(0)
        }),
        WM_APP_SURFACE => with_bar(|b| {
            b.surface_reveal(None);
            LRESULT(0)
        }),
        WM_APP_EVENT => with_bar(|b| {
            let h = HWND(wp.0 as _);
            match lp.0 as u32 {
                EVENT_SYSTEM_FOREGROUND => {
                    b.set_active(h);
                    // SAFETY: the queued event may describe a window that has already lost focus.
                    b.fullscreen_changed(unsafe { GetForegroundWindow() });
                    b.surface_reveal(Some(h));
                }
                EVENT_OBJECT_LOCATIONCHANGE => {
                    // SAFETY: a queued event can outlive the window's foreground activation.
                    b.fullscreen_changed(unsafe { GetForegroundWindow() });
                }
                EVENT_MINIMIZEEND => b.set_active(h),
                EVENT_MINIMIZESTART => {
                    // SAFETY: a plain query.
                    let fg = unsafe { GetForegroundWindow() };
                    b.set_active(fg);
                }
                _ => b.refresh(h),
            }
            LRESULT(0)
        }),
        WM_MOUSEMOVE => with_bar(|b| {
            if b.tray_move(hwnd, lp) {
                return LRESULT(0);
            }
            if b.center_move(lp) {
                b.paint();
                return LRESULT(0);
            }
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            // SAFETY: tracks the pointer leaving our own window.
            let _ = unsafe { TrackMouseEvent(&mut tme) };
            if b.settings.autohide && !b.side().proto.get().appbars.fullscreen {
                // SAFETY: a timer on our own window.
                let _ = unsafe { KillTimer(Some(hwnd), TIMER_HIDE) };
                b.slide_to(true);
            }
            let rh = b.right_hit(lp);
            let (slot, _) = b.slot_at(lp);
            let task_slot = if rh.is_some() { None } else { slot };
            b.set_hover(task_slot);
            b.thumb_hover(task_slot);
            let closed = task_slot.and_then(|i| b.closed_pin_name(i)).is_some();
            let tip = if b.menu_up || b.pressed.is_some() || b.side().pressed.is_some() {
                None
            } else {
                crate::right::tip(rh, task_slot, closed)
            };
            if b.side().on_move(rh, tip, hwnd) {
                b.paint();
            }
            LRESULT(0)
        }),
        WM_MOUSELEAVE => with_bar(|b| {
            b.center_cancel();
            if b.settings.autohide {
                // SAFETY: a timer on our own window.
                unsafe { SetTimer(Some(hwnd), TIMER_HIDE, S::HIDE_DELAY_MS, None) };
            }
            b.set_hover(None);
            b.thumb_hover(None);
            let still_over = {
                let mut p = windows::Win32::Foundation::POINT::default();
                let r = b.window_rect();
                // SAFETY: reads the cursor position.
                unsafe { GetCursorPos(&mut p) }.is_ok() && p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
            };
            if b.side().on_leave(still_over) {
                b.paint();
            }
            LRESULT(0)
        }),
        WM_MOUSEWHEEL => with_bar(|b| {
            let rect = b.window_rect();
            let x = ((lp.0 as i16 as i32 - rect.left) as f32) / b.scale();
            let y = (((lp.0 >> 16) as i16 as i32 - rect.top) as f32) / b.scale();
            let over_speaker = b.side().layout.speaker_at(x, y);
            over_speaker.then(|| {
                b.sources.volume_wheel((wp.0 >> 16) as i16);
                LRESULT(0)
            })
        }).flatten(),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => with_bar(|b| {
            if b.tray_down(hwnd, lp, msg == WM_LBUTTONDBLCLK) {
                return LRESULT(0);
            }
            let rh = b.right_hit(lp);
            if b.side().on_down(rh, TrayEvent::LeftDown) {
                b.effects.push(Effect::Capture(true));
                b.paint();
                return LRESULT(0);
            }
            let (slot, _) = b.slot_at(lp);
            b.side().leave_tip();
            b.close_thumbs();
            b.pressed = slot;
            if let Some(slot) = slot {
                b.center_down(slot, lp);
            }
            b.effects.push(Effect::Capture(true));
            b.animate();
            LRESULT(0)
        }),
        WM_LBUTTONUP | WM_MBUTTONUP => with_bar(|b| {
            if msg == WM_LBUTTONUP && b.tray_up(hwnd, lp) {
                return LRESULT(0);
            }
            if msg == WM_LBUTTONUP && b.center_up(lp) {
                return LRESULT(0);
            }
            if msg == WM_LBUTTONUP && b.side().pressed.is_some() {
                let rh = b.right_hit(lp);
                let (hw, m, k) = b.ctx();
                let cx = Ctx { hwnd: hw, monitor: m, scale: k, theme: &b.theme };
                let a = b.side().on_up(rh, false, &cx);
                b.effects.push(Effect::Capture(false));
                b.asks(a);
                b.paint();
                return LRESULT(0);
            }
            let (slot, clock) = b.slot_at(lp);
            let pressed = b.pressed.take();
            b.effects.push(Effect::Capture(false));
            b.animate();
            // SAFETY: reads the key state of this thread's input.
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            if msg == WM_MBUTTONUP {
                if let Some(i) = slot.filter(|i| *i > 0) {
                    b.activate_slot(i, true);
                }
            } else if slot.is_some() && slot == pressed {
                b.activate_slot(slot.unwrap(), shift);
            } else if pressed.is_some() && slot.is_none() && clock {
                b.effects.push(Effect::Post(bus::Command::NotificationCenter));
            }
            LRESULT(0)
        }),
        WM_KEYDOWN => with_bar(|b| {
            (wp.0 as u16 == VK_ESCAPE.0 && b.cancel_drag()) || b.on_key(wp.0 as u16)
        }).filter(|h| *h).map(|_| LRESULT(0)),
        WM_CANCELMODE | WM_CAPTURECHANGED => with_bar(|b| b.cancel_drag()).filter(|h| *h).map(|_| LRESULT(0)),
        WM_ACTIVATE => {
            if (wp.0 & 0xffff) as u32 == WA_INACTIVE {
                with_bar(|b| {
                    if b.focus.take().is_some() | b.tray_focus.take().is_some() {
                        b.paint();
                    }
                });
            }
            None
        }
        WM_TIMER => with_bar(|b| {
            match wp.0 {
                TIMER_ANIM => {
                    b.drag_tick();
                    if !b.step() {
                        // SAFETY: our own timer.
                        let _ = unsafe { KillTimer(Some(hwnd), TIMER_ANIM) };
                    }
                    b.paint();
                }
                TIMER_SURFACE => {
                    // SAFETY: our own timer.
                    let _ = unsafe { KillTimer(Some(hwnd), TIMER_SURFACE) };
                    b.surface_reveal(None);
                }
                TIMER_SLIDE => {
                    if !b.slide_step() {
                        // SAFETY: our own timer.
                        let _ = unsafe { KillTimer(Some(hwnd), TIMER_SLIDE) };
                        if b.want_shown {
                            // SAFETY: a timer on our own window.
                            unsafe { SetTimer(Some(hwnd), TIMER_HIDE, S::HIDE_DELAY_MS, None) };
                        }
                    }
                }
                TIMER_HIDE => {
                    // SAFETY: our own timer.
                    let _ = unsafe { KillTimer(Some(hwnd), TIMER_HIDE) };
                    b.maybe_hide();
                }
                TIMER_REVEAL => b.maybe_reveal(),
                TIMER_PROGRESS => b.paint(),
                TIMER_THUMB_OPEN => {
                    // SAFETY: our own timer.
                    let _ = unsafe { KillTimer(Some(hwnd), TIMER_THUMB_OPEN) };
                    if let Some(i) = b.thumb_want.take().filter(|i| b.hover == Some(*i) && !b.menu_up) {
                        b.open_thumbs(i);
                    }
                }
                TIMER_THUMB_CLOSE => b.finish_thumb_close(),
                TIMER_THUMB_PEEK => {
                    // SAFETY: a one-shot timer on our own window.
                    let _ = unsafe { KillTimer(Some(hwnd), TIMER_THUMB_PEEK) };
                    if let Some(f) = &mut b.thumbs {
                        f.peek();
                    }
                }
                side::TIMER_TIP => {
                    let task_tip = b.task_tip();
                    let (hw, m, k) = b.ctx();
                    let cx = Ctx { hwnd: hw, monitor: m, scale: k, theme: &b.theme };
                    b.side().on_tip_timer(&cx, task_tip);
                }
                TIMER_CLOCK => {
                    let (hwnd, monitor, scale) = b.ctx();
                    let a = b.side().prune(&Ctx { hwnd, monitor, scale, theme: &b.theme });
                    b.asks(a);
                    b.clock = shelldata::clock::now();
                    b.paint();
                    // SAFETY: our own timer.
                    unsafe { SetTimer(Some(hwnd), TIMER_CLOCK, shelldata::clock::ms_to_next_minute() as u32, None) };
                }
                _ => {}
            }
            LRESULT(0)
        }),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: validates our own window's update region.
            unsafe {
                BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
            }
            if with_bar(|b| b.paint()).is_none() && BAR.with(|b| b.busy()) {
                // Validated above, so Windows sends no second WM_PAINT: repaint once the bar is free.
                KEPT.with(|k| k.keep((WM_APP_DIRTY, 0, 0)));
            }
            Some(LRESULT(0))
        }
        WM_SETTINGCHANGE => {
            let area = PCWSTR(lp.0 as *const u16);
            // SAFETY: lParam of WM_SETTINGCHANGE is null or a NUL-terminated string.
            let name = if area.is_null() { String::new() } else { unsafe { area.to_string() }.unwrap_or_default() };
            if setting_change(wp.0, &name).is_none() && BAR.with(|b| b.busy()) && SETTINGS_KEPT.with(|s| s.keep(wp.0, name)) {
                // Replayed once the bar is free, in order: a live Settings change is one broadcast.
                KEPT.with(|k| k.keep((WM_APP_SETTING, 0, 0)));
            }
            Some(LRESULT(0))
        }
        WM_SIZE => with_bar(|b| {
            let (width, height) = (lp.0 as u32 & 0xffff, lp.0 as u32 >> 16);
            if width != 0 && height != 0 && let Some(scene) = b.scene.as_mut() {
                if let Err(e) = scene.resize(width, height) {
                    log::line(&format!("resize failed: {e}"));
                }
                b.paint();
            }
            LRESULT(0)
        }),
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            log::line(&format!("{} {:#x} {:#x}", if msg == WM_DPICHANGED { "WM_DPICHANGED" } else { "WM_DISPLAYCHANGE" }, wp.0, lp.0));
            with_bar(|b| b.effects.push(Effect::Reposition));
            Some(LRESULT(0))
        }
        WM_CLOSE => Some(LRESULT(0)),
        _ => None,
    }
}

/// Messages of the bar's popups (the flyout); None leaves them to DefWindowProc.
fn popup_message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let is_thumbs = BAR.with(|b| b.read(|b| b.thumbs.as_ref().is_some_and(|f| f.hwnd == hwnd))) == Ok(true);
    if is_thumbs {
        return match msg {
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONDBLCLK | WM_MBUTTONUP
            | WM_CANCELMODE | WM_CAPTURECHANGED => {
                let (x, y) = ((lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
                with_bar(|b| {
                    b.thumbs_mouse(msg, x, y);
                    LRESULT(0)
                })
            }
            WM_MOUSEWHEEL => with_bar(|b| {
                if let Some(f) = b.thumbs.as_mut() && f.scroll_wheel((wp.0 >> 16) as i16, &b.theme) {
                    // SAFETY: the previous row's dwell timer belongs to our bar.
                    let _ = unsafe { KillTimer(Some(b.hwnd), TIMER_THUMB_PEEK) };
                }
                LRESULT(0)
            }),
            _ => None,
        };
    }
    match msg {
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP => {
            let (x, y) = ((lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
            with_bar(|b| {
                if b.side().is_flyout(hwnd) {
                    let handled = match msg {
                        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => b.tray_down(hwnd, lp, msg == WM_LBUTTONDBLCLK),
                        WM_MOUSEMOVE => b.tray_move(hwnd, lp),
                        WM_LBUTTONUP => { b.tray_up(hwnd, lp); true }
                        _ => false,
                    };
                    let picked = if handled { None } else { b.side().flyout_mouse(msg, x, y, &b.theme) };
                    if let Some((sx, _)) = picked {
                        let y = b.shown_rect().top;
                        b.effects.push(Effect::Context(context::Kind::Explorust, sx, y));
                    }
                }
                LRESULT(0)
            })
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => with_bar(|b| b.cancel_drag()).filter(|h| *h).map(|_| LRESULT(0)),
        WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => with_bar(|b| b.cancel_drag()).filter(|h| *h).map(|_| LRESULT(0)),
        WM_ACTIVATE => {
            // SAFETY: a plain post to the bar.
            // Read from the side's own cell, also while the bar is lent; the close names this flyout.
            let generation = SIDE.with(|s| s.read(Shared::clone)).ok().and_then(|side| side.try_get().ok().and_then(|s| s.flyout_generation(hwnd)));
            if (wp.0 & 0xffff) as u32 == WA_INACTIVE && let Some(g) = generation {
                let _ = unsafe { PostMessageW(Some(bar_hwnd()), WM_APP_CLOSE_FLYOUT, WPARAM(g as usize), LPARAM(0)) };
            }
            None
        }
        _ => None,
    }
}
