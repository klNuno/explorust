//! Start's windows and message loop: a message-only command window on the bus, and the resident
//! menu window, cloaked until a command shows it. Handlers compute what to do under a short borrow
//! of the state and act after it, since SetForegroundWindow re-enters the window procedure.
//! While something moves, the message loop draws a frame per refresh between messages ([`frame`]);
//! at rest it waits for the next message and draws nothing.

use crate::apps;
use crate::layout::{self as L, Hit};
use crate::power::{self, Power};
use crate::layout::flyout::At;
use crate::scene::{Choice, Start, TIP_TIMER, View};
use crate::{index, log, model, shortcuts, sources, strings};
use shortcuts::{Key, Shortcut};
use render::style::{self, Part, WindowStyle};
use std::cell::{Cell, RefCell};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAK, DwmFlush, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, INPUT, INPUT_MOUSE, ReleaseCapture, SendInput, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_APPS, VK_DOWN, VK_END, VK_ESCAPE, VK_F10, VK_HOME, VK_LEFT,
    VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{HSTRING, PCWSTR, PWSTR, w};

mod data;
mod app_menu;
mod field;
mod flyout;
mod pointer;
mod position;
mod search;
mod taskband_watch;

const WM_SETTINGS: u32 = WM_APP + 3;
const WM_MOUSELEAVE: u32 = 0x02A3;
const MENU_CLASS: PCWSTR = w!("explorust.start.menu");
/// Acrylic tint, ABGR: Windows 11's dark Start base (#202020) at about 75%.
const TINT: u32 = 0xC020_2020;

thread_local! {
    static ST: RefCell<Option<Start>> = const { RefCell::new(None) };
    static MENU: Cell<isize> = const { Cell::new(0) };
    static TRACKING: Cell<bool> = const { Cell::new(false) };
    /// The screen point of the last pointer message, packed as `GetMessagePos` does. Windows also
    /// sends a move when the window appears or slides under a pointer that rests.
    static POINTER: Cell<u32> = const { Cell::new(0) };
    static OPENING: RefCell<Option<Opening>> = const { RefCell::new(None) };
}

/// The slide up of the window as it opens. Keys typed meanwhile are answered between two steps.
struct Opening {
    since: Instant,
    /// Where it ends, and from how far below, in pixels.
    at: (i32, i32),
    slide: f32,
    frames: u32,
}

fn with<R>(f: impl FnOnce(&mut Start) -> R) -> Option<R> {
    ST.with(|c| {
        let mut b = c.try_borrow_mut().ok()?;
        b.as_mut().map(f)
    })
}

fn menu_hwnd() -> HWND {
    HWND(MENU.with(|m| m.get()) as _)
}

pub fn run() {
    let previous_dpi = position::enter_dpi_context();
    // SAFETY: COM for this thread only (STA, the UI thread).
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    log::line("start: run");
    if let Err(e) = create() {
        log::line(&format!("start: windows not created: {e}"));
    } else {
        pump();
    }
    ST.with(|c| c.borrow_mut().take());
    // SAFETY: destroys our own window if the loop ended without Shutdown.
    unsafe {
        let h = menu_hwnd();
        if !h.is_invalid() && IsWindow(Some(h)).as_bool() {
            let _ = DestroyWindow(h);
        }
    }
    MENU.with(|m| m.set(0));
    data::reset();
    position::restore_dpi_context(previous_dpi);
    log::line("start: stopped");
    if com {
        // SAFETY: balances the CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
}

/// The message loop, until WM_QUIT.
fn pump() {
    let mut msg = MSG::default();
    let mut last = None;
    loop {
        if moving() {
            // SAFETY: a plain message loop on this thread.
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                if msg.message == WM_QUIT {
                    return;
                }
                dispatch(&msg);
            }
            frame(&mut last);
        } else {
            last = None;
            // SAFETY: as above.
            if unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 <= 0 {
                return;
            }
            dispatch(&msg);
        }
    }
}

fn dispatch(msg: &MSG) {
    // SAFETY: the message just taken from this thread's queue.
    unsafe {
        // Space on a highlighted item opens it, so it must not also queue search text.
        if !(msg.hwnd == menu_hwnd() && msg.message == WM_KEYDOWN && msg.wParam.0 as u16 == VK_SPACE.0 && space_activates()) {
            let _ = TranslateMessage(msg);
        }
        DispatchMessageW(msg);
    }
}

fn moving() -> bool {
    OPENING.with_borrow(Option::is_some) || with(|s| s.moving()) == Some(true)
}

fn input_queued() -> bool {
    let mut msg = MSG::default();
    // SAFETY: inspects this thread's queue without removing messages.
    unsafe {
        PeekMessageW(&mut msg, None, WM_KEYFIRST, WM_KEYLAST, PM_NOREMOVE | PM_NOYIELD).as_bool()
            || PeekMessageW(&mut msg, None, index::WM_FILES, index::WM_FILES, PM_NOREMOVE | PM_NOYIELD).as_bool()
            || PeekMessageW(&mut msg, None, bus::MSG_COMMAND, bus::MSG_COMMAND, PM_NOREMOVE | PM_NOYIELD).as_bool()
    }
}

/// One frame of everything that moves, then the wait for the screen to show it.
fn frame(last: &mut Option<Instant>) {
    /// The first step of a movement, which has no frame before it.
    const FIRST: f32 = 1.0 / 144.0;
    let now = Instant::now();
    let dt = last.replace(now).map_or(FIRST, |last| (now - last).as_secs_f32());
    slide();
    with(|s| {
        if !s.moving() {
            return;
        }
        s.tick(dt);
        if let Err(e) = s.draw() {
            log::line(&format!("start frame: {e}"));
            s.settle();
        }
    });
    if !input_queued() {
        // SAFETY: waits for DWM's next composition.
        let _ = unsafe { DwmFlush() };
    }
}

/// Moves the opening window one step up.
fn slide() {
    let Some((x, y, done)) = OPENING.with_borrow_mut(|opening| {
        let o = opening.as_mut()?;
        o.frames += 1;
        let p = model::open_progress(o.since.elapsed().as_secs_f32() * 1000.0, L::OPEN_MS);
        Some((o.at.0, o.at.1 + ((1.0 - p) * o.slide).round() as i32, p >= 1.0))
    }) else {
        return;
    };
    // SAFETY: moves our own window; no state is borrowed, since this re-enters the procedure.
    let _ = unsafe { SetWindowPos(menu_hwnd(), None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
    if done && let Some(o) = OPENING.take() {
        log::line(&format!("open: slide {} frames in {:.0} ms", o.frames, o.since.elapsed().as_secs_f32() * 1000.0));
    }
}

/// The window goes somewhere else, or away: it no longer slides to where it was opening.
fn end_opening() {
    OPENING.take();
}

/// Snaps an in-progress opening slide to its resting position so typing is never delayed by it.
pub(super) fn snap_opening() {
    let Some(o) = OPENING.take() else { return };
    // SAFETY: moves our own window to its target position; no state is borrowed.
    let _ = unsafe { SetWindowPos(menu_hwnd(), None, o.at.0, o.at.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
}

fn create() -> windows_core::Result<()> {
    // SAFETY: window classes and windows owned by this thread.
    unsafe {
        let inst = GetModuleHandleW(None)?;
        let cmd_class = HSTRING::from(bus::class_of(bus::Owner::Start));
        let cursor = LoadCursorW(None, IDC_ARROW)?;
        let wc = WNDCLASSW { lpfnWndProc: Some(cmd_proc), hInstance: inst.into(), lpszClassName: PCWSTR(cmd_class.as_ptr()), ..Default::default() };
        RegisterClassW(&wc);
        let wc = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(menu_proc), hInstance: inst.into(), lpszClassName: MENU_CLASS, hCursor: cursor, ..Default::default() };
        RegisterClassW(&wc);
        let cmd = CreateWindowExW(WINDOW_EX_STYLE(0), &cmd_class, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(inst.into()), None)?;
        bus::listen(cmd);
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            MENU_CLASS,
            w!("Start"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(inst.into()),
            None,
        )?;
        MENU.with(|m| m.set(hwnd.0 as isize));
        cloak(hwnd, true);
        style::bind_with_repaint(hwnd, Part::Start, WindowStyle::popup(TINT, 0x003A_3A3A), Some(|_| {
            with(|s| {
                s.dirty = true;
                if s.shown {
                    let _ = s.draw();
                }
            });
        }));
        let scale = position::window_scale(hwnd, 1.0);
        let s = strings::for_langid(render::lang::ui_language());
        let placement = position::initial(hwnd, scale);
        if let Some(L::Placement { pixels: (x, y, w, h), .. }) = placement {
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        let (scale, geometry) = placement.as_ref().map_or((scale, L::Geometry { rows: L::rows_for(0) }), |p| (p.scale, p.geometry));
        let mut start = Start::new(hwnd, scale, geometry, s, user_name())?;
        start.animate = render::kit::animations();
        // The surface gets its size later: see `data::draw_ahead`.
        ST.set(Some(start));
        log::line(&format!("start: resident window ready, cloaked, scale {scale}, {}", if s.french { "fr" } else { "en" }));
        data::request();
        search::start(hwnd, (L::TILE_ICON * scale).round() as i32);
    }
    Ok(())
}

fn user_name() -> String {
    let mut buf = [0u16; 256];
    let mut n = buf.len() as u32;
    // SAFETY: the buffer and its length live through the call.
    if unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(buf.as_mut_ptr())), &mut n) } && n > 0 {
        return String::from_utf16_lossy(&buf[..n as usize]);
    }
    std::env::var("USERNAME").unwrap_or_default()
}

/// Class and process of a window, for the deactivation log.
fn describe_window(h: HWND) -> String {
    if h.is_invalid() {
        // SAFETY: plain window queries.
        let fg = unsafe { GetForegroundWindow() };
        return if fg.is_invalid() { "no window".into() } else { format!("foreground {}", describe_window(fg)) };
    }
    let mut class = [0u16; 128];
    let mut pid = 0u32;
    // SAFETY: plain window queries into local buffers.
    let n = unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        GetClassNameW(h, &mut class)
    };
    format!("{} (pid {pid})", String::from_utf16_lossy(&class[..n.max(0) as usize]))
}

fn cloak(hwnd: HWND, on: bool) {
    let v: i32 = on as i32;
    // SAFETY: DWMWA_CLOAK takes a BOOL.
    let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, &v as *const _ as _, 4) };
}

/// Takes the foreground for the menu; the thread-input attach covers a foreground lock.
fn foreground(h: HWND) -> bool {
    // SAFETY: plain window manager calls on our own window.
    unsafe {
        // An empty mouse input makes this process the last to send input, which lifts the
        // foreground lock (what PowerToys Run does).
        let input = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
        SendInput(&[input], size_of::<INPUT>() as i32);
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h {
            return true;
        }
        let fg = GetForegroundWindow();
        let ft = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        if ft != 0 && ft != me {
            let _ = AttachThreadInput(me, ft, true);
            let _ = SetForegroundWindow(h);
            let _ = SetFocus(Some(h));
            let _ = AttachThreadInput(me, ft, false);
        }
        GetForegroundWindow() == h
    }
}

/// `monitor` is that of the clicked Start button, 0 from the keyboard.
fn toggle(search: bool, monitor: isize, msg_time: i32) {
    match with(|s| (s.shown, s.by_search)).unwrap_or((false, false)) {
        (true, false) if search => {
            with(|s| {
                s.by_search = true;
                s.focus_search();
            });
            redraw();
            bus::post(bus::Command::HoldKeys, 0);
        }
        (true, _) => {
            hide(true, "toggled");
            bus::post(bus::Command::HoldKeys, 0);
        }
        (false, _) => open(search, monitor, msg_time),
    }
}

fn open(search: bool, monitor: isize, msg_time: i32) {
    let t0 = Instant::now();
    search::reset_input();
    // SAFETY: a tick count.
    let queued = unsafe { (GetTickCount() as i32).wrapping_sub(msg_time) };
    let hwnd = menu_hwnd();
    let prev = bus::behind(hwnd);
    let Some(bounds) = position::prepare_open(hwnd, monitor) else {
        bus::post(bus::Command::HoldKeys, 0);
        return;
    };
    let (x, y, w, h) = bounds.pixels;
    let Some((animate, drew)) = with(|s| {
        let size = (w.max(1) as u32, h.max(1) as u32);
        let size_changed = s.surface_size != size;
        if size_changed && let Err(e) = s.resize_surface(size.0, size.1) {
            log::line(&format!("start resize: {e}"));
            return None;
        }
        let geom_changed = s.scale != bounds.scale || s.geometry != bounds.geometry;
        if geom_changed {
            s.resized(bounds.scale, bounds.geometry);
        }
        s.by_search = search;
        let need_draw = s.dirty || size_changed || geom_changed;
        if need_draw && let Err(e) = s.draw() {
            log::line(&format!("start draw: {e}"));
            return None;
        }
        s.shown = true;
        s.prev_fg = prev;
        Some((s.animate, need_draw))
    })
    .flatten() else {
        bus::post(bus::Command::HoldKeys, 0);
        return;
    };
    let mut pointer = POINT::default();
    // SAFETY: writes a point into a local.
    if unsafe { GetCursorPos(&mut pointer) }.is_ok() {
        POINTER.set((pointer.x as u16 as u32) | (pointer.y as u16 as u32) << 16);
    }
    let slide = if animate { (L::SLIDE * bounds.scale).round() } else { 0.0 };
    // SAFETY: positions, uncloaks and focuses our own window.
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y + slide as i32, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        cloak(hwnd, false);
        let fg = foreground(hwnd);
        // Release any keys held by the hook between the Win tap and Start taking focus.
        bus::post(bus::Command::HoldKeys, 0);
        log::line(&format!(
            "open{}: key to handler {queued} ms (message time), handler to first frame {:.1} ms (redraw {drew}), foreground {fg}",
            if search { " on search" } else { "" },
            t0.elapsed().as_secs_f32() * 1000.0
        ));
    }
    data::request_if_stale();
    // Losing the foreground on the way already closed it again.
    if animate && with(|s| s.shown) == Some(true) {
        OPENING.set(Some(Opening { since: Instant::now(), at: (x, y), slide, frames: 0 }));
    }
}

fn hide(restore: bool, why: &str) {
    let Some(Some(prev)) = with(|s| {
        if !s.shown {
            return None;
        }
        s.shown = false;
        s.pending_search_keys = None;
        Some(s.prev_fg)
    }) else {
        return;
    };
    let hwnd = menu_hwnd();
    end_opening();
    end_search_drag();
    pointer::cancel(hwnd);
    flyout::cancel();
    cloak(hwnd, true);
    // SAFETY: a timer of our own window, on its thread; it may not run.
    let _ = unsafe { KillTimer(Some(hwnd), TIP_TIMER) };
    // SAFETY: hands the foreground back to the window that had it, or to the desktop: cloaked,
    // Start would keep the keys. On a helper thread: in g1 the call never returned for a UWP frame
    // (ApplicationFrameWindow) and hung Start's UI thread.
    unsafe {
        if restore && GetForegroundWindow() == hwnd {
            let p = bus::or_desktop(prev).0 as isize;
            let _ = std::thread::Builder::new().name("start-restore".into()).spawn(move || {
                let t = Instant::now();
                let ok = SetForegroundWindow(HWND(p as _)).as_bool();
                log::line(&format!("hide: foreground back to {} {ok} in {} ms", describe_window(HWND(p as _)), t.elapsed().as_millis()));
            });
        }
    }
    log::line(&format!("hide: {why}"));
    // Reset and redraw the clean resting frame while cloaked so the next Win key only uncloaks.
    with(|s| {
        s.reset();
        if s.surface_size.0 > 1 && s.surface_size.1 > 1 {
            let _ = s.draw();
        }
    });
}

enum Target {
    App(String),
    File(String),
}

fn launch(t: Target, from: &'static str) {
    let usage = if let Target::App(a) = &t { with(|s| s.count_use(a)) } else { None };
    let _ = std::thread::Builder::new().name("start-launch".into()).spawn(move || {
        // SAFETY: COM for this worker thread.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let t0 = Instant::now();
        let (what, r) = match &t {
            Target::App(a) => (a.clone(), apps::launch(a)),
            // A file by its kind only: the log never says which one.
            Target::File(f) => ("a file".into(), apps::open_path(f)),
        };
        let ms = t0.elapsed().as_millis();
        match r {
            Ok(pid) => log::line(&format!("launch from {from}: {what}: pid {pid} in {ms} ms")),
            Err(e) => log::line(&format!("launch from {from}: {what}: failed: {e}")),
        }
        if let Some(u) = usage {
            sources::save_usage(&u);
        }
        if com {
            // SAFETY: balances the call above.
            unsafe { CoUninitialize() };
        }
    });
    hide(false, "launched");
}

fn dips(lp: LPARAM, scale: f32) -> (f32, f32) {
    let x = (lp.0 & 0xFFFF) as i16 as f32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
    (x / scale, y / scale)
}

fn end_search_drag() -> bool {
    if with(|s| std::mem::take(&mut s.search_drag)) != Some(true) {
        return false;
    }
    // SAFETY: releases this thread's capture after dropping the state borrow.
    let _ = unsafe { ReleaseCapture() };
    data::apply();
    true
}

fn activate(hit: Hit) {
    enum Act {
        None,
        Launch(String, &'static str),
        Files,
        Settings,
        User,
        Power,
        Choice(usize),
        Search(usize),
    }
    let act = with(|s| {
        match hit {
            Hit::None => {}
            Hit::Search => s.focus_search(),
            Hit::Pinned => s.go(View::Main),
            Hit::AllApps => s.go(View::AllApps),
            Hit::Letter(letter) => s.select_letter(letter),
            Hit::PageDot(page) => s.set_page(page),
            Hit::Files => return Act::Files,
            Hit::Settings => return Act::Settings,
            Hit::User => return Act::User,
            Hit::Power => return Act::Power,
            Hit::Choice(i) => return Act::Choice(i),
            Hit::Action(i) => return Act::Search(i),
            Hit::Row(i) if s.view == View::Search => {
                s.found.sel = Some(i);
                return Act::Search(0);
            }
            Hit::Tile(i) => return s.tile_app(i).map_or(Act::None, |a| Act::Launch(s.apps[a].aumid.clone(), "grid")),
            Hit::Row(i) => return s.row_app(i).map_or(Act::None, |a| Act::Launch(s.apps[a].aumid.clone(), "all apps")),
        }
        Act::None
    });
    match act {
        Some(Act::Launch(app, from)) => launch(Target::App(app), from),
        Some(Act::Files) => {
            let sent = bus::post(bus::Command::FilesOpen, 0);
            log::line(&format!("start files: {}", if sent { "asked for" } else { "no component answers" }));
            hide(false, "files");
        }
        Some(Act::Settings) => {
            search::background("settings", || sources::shell_execute("ms-settings:", None, None));
            hide(false, "settings");
        }
        Some(Act::User) => user_menu(),
        Some(Act::Power) => power_menu(),
        Some(Act::Choice(i)) => flyout::choose(i),
        Some(Act::Search(i)) => search::run_action(i),
        Some(Act::None) | None => redraw(),
    }
}

/// Shows what changed: at once, or with the next frame of [`pump`] while something moves.
fn redraw() {
    with(|s| {
        s.aim();
        if s.dirty && !s.moving() {
            let _ = s.draw();
        }
    });
}

const GLYPH_SLEEP: &str = "\u{E708}";
const GLYPH_SHUTDOWN: &str = "\u{E7E8}";
const GLYPH_RESTART: &str = "\u{E777}";
const GLYPH_LOCK: &str = "\u{E72E}";
const GLYPH_SIGN_OUT: &str = "\u{F3B1}";

/// What a rail button offers, beside it and up from its bottom.
fn rail_menu(button: Hit, why: &'static str, choices: impl FnOnce(&strings::Strings) -> Vec<(Power, &'static str, &'static str)>) {
    let Some((list, Some(b), keyboard)) = with(|s| (choices(s.s), s.geometry.rail(button), !s.by_pointer)) else { return };
    let rows = list.iter().enumerate().map(|(i, &(_, glyph, name))| Choice::new(i as u32, glyph, name)).collect();
    flyout::open(At::Beside(b), rows, keyboard, move |i| {
        hide(false, why);
        power::run(list[i as usize].0);
    });
}

fn power_menu() {
    rail_menu(Hit::Power, "power", |s| {
        vec![(Power::Sleep, GLYPH_SLEEP, s.sleep), (Power::Shutdown, GLYPH_SHUTDOWN, s.shutdown), (Power::Restart, GLYPH_RESTART, s.restart)]
    });
}

fn user_menu() {
    rail_menu(Hit::User, "session", |s| vec![(Power::Lock, GLYPH_LOCK, s.lock), (Power::SignOut, GLYPH_SIGN_OUT, s.sign_out)]);
}

/// The right button on the page opens what the item under it can do. On an open choice it picks it.
fn context(x: f32, y: f32) {
    match with(|s| s.hit(x, y)) {
        Some(Hit::Choice(i)) => return flyout::choose(i),
        _ if flyout::is_open() => _ = flyout::close(),
        _ => {}
    }
    if let Some(hit) = with(|s| s.hit(x, y)) {
        context_on(hit, x, y, false);
    }
}

fn context_on(hit: Hit, x: f32, y: f32, keyboard: bool) {
    match hit {
        Hit::Row(i) if with(|s| s.view == View::Search) == Some(true) => search::context(i, x, y, keyboard),
        _ => app_menu::show(hit, x, y, keyboard),
    }
}

fn space_activates() -> bool {
    flyout::is_open() || with(|s| focused_shortcut(s, Key::Space, false)).flatten().is_some()
}

fn focused_shortcut(s: &Start, key: Key, shift: bool) -> Option<Shortcut> {
    if !s.shown {
        return None;
    }
    shortcuts::shortcut(key, shift, s.focus, s.view == View::Search, s.typing())
}

fn control_key(vk: u16) -> Option<Key> {
    match vk {
        v if v == VK_RETURN.0 => Some(Key::Enter),
        v if v == VK_SPACE.0 => Some(Key::Space),
        v if v == VK_APPS.0 => Some(Key::Menu),
        v if v == VK_F10.0 => Some(Key::F10),
        _ => None,
    }
}

fn shift_down() -> bool {
    // SAFETY: reads the Shift state of this key event.
    unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 }
}

fn key(vk: u16, repeat: bool) {
    if flyout::key(vk, repeat) || field::key(vk) {
        return;
    }
    enum Act {
        None,
        Hide,
        Activate(Hit),
        Context(Hit),
        Search(usize),
        SearchContext,
    }
    let act = with(|s| {
        if !s.shown {
            return Act::None;
        }
        if let Some(shortcut) = control_key(vk).and_then(|key| {
            focused_shortcut(s, key, matches!(key, Key::F10) && shift_down())
        }) {
            return match shortcut {
                Shortcut::Activate(_) if vk == VK_SPACE.0 && repeat => Act::None,
                Shortcut::Activate(hit) => Act::Activate(hit),
                Shortcut::Context(hit) => Act::Context(hit),
                Shortcut::SearchContext => Act::SearchContext,
            };
        }
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE if s.view == View::Letters => s.close_letters(),
            VK_ESCAPE => return Act::Hide,
            VK_RETURN if s.view == View::Search => return Act::Search(0),
            VK_TAB => s.tab(shift_down()),
            VK_LEFT => s.arrow(-1, 0),
            VK_RIGHT => s.arrow(1, 0),
            VK_UP => s.arrow(0, -1),
            VK_DOWN => s.arrow(0, 1),
            VK_PRIOR => s.page_key(-1),
            VK_NEXT => s.page_key(1),
            VK_HOME => s.edge(false),
            VK_END => s.edge(true),
            _ => {}
        }
        Act::None
    });
    match act {
        Some(Act::Hide) => hide(true, "esc"),
        Some(Act::Search(i)) => search::run_action(i),
        Some(Act::SearchContext) => {
            if let Some((i, b)) = with(|s| s.found.sel.and_then(|i| s.result_box(i).map(|b| (i, b)))).flatten() {
                search::context(i, b.x + 40.0, b.middle(), true);
            }
        }
        Some(Act::Activate(h)) => activate(h),
        Some(Act::Context(h)) => {
            if let Some(b) = with(|s| s.box_of(h)).flatten() {
                context_on(h, b.x + b.w / 2.0, b.middle(), true);
            }
        }
        // A key whose character TranslateMessage already queued draws with that character
        // (WM_CHAR), so a frame left dirty by a coalesced answer is not shown first.
        _ if char_follows() => {}
        _ => redraw(),
    }
}

/// A WM_CHAR from the key being handled waits in this thread's queue.
fn char_follows() -> bool {
    let Some(hwnd) = with(|s| s.hwnd) else { return false };
    let mut msg = MSG::default();
    // SAFETY: looks at the first queued character without removing it.
    unsafe { PeekMessageW(&mut msg, Some(hwnd), WM_CHAR, WM_CHAR, PM_NOREMOVE | PM_NOYIELD) }.as_bool()
}

fn wheel(delta: i16, at: (f32, f32)) {
    with(|s| {
        s.pointer = Some(at);
        s.wheel(f32::from(delta) / WHEEL_DELTA as f32);
    });
    redraw();
}

fn hover(at: Option<(f32, f32)>) {
    with(|s| s.point(at));
    redraw();
}

/// The pointer in the window, in DIPs, from a screen point packed as in a message.
fn pointer_at(hwnd: HWND, packed: u32, scale: f32) -> (f32, f32) {
    let mut p = POINT { x: i32::from(packed as i16), y: i32::from((packed >> 16) as i16) };
    // SAFETY: converts a point for our own window.
    let _ = unsafe { ScreenToClient(hwnd, &mut p) };
    (p.x as f32 / scale, p.y as f32 / scale)
}

unsafe extern "system" fn cmd_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == bus::MSG_COMMAND {
        // SAFETY: the time of the message being handled.
        let mt = unsafe { GetMessageTime() };
        match bus::decode(wp, lp) {
            Some((bus::Command::StartToggle, monitor)) => toggle(false, monitor, mt),
            Some((bus::Command::Search, _)) => toggle(true, 0, mt),
            Some((bus::Command::Shutdown, _)) => {
                log::line("start: shutdown asked");
                ST.with(|c| {
                    if let Ok(mut b) = c.try_borrow_mut() {
                        b.take();
                    }
                });
                // SAFETY: our own windows; the loop ends on WM_QUIT.
                unsafe {
                    let _ = DestroyWindow(menu_hwnd());
                    let _ = DestroyWindow(h);
                    PostQuitMessage(0);
                }
            }
            _ => {}
        }
        return LRESULT(0);
    }
    // SAFETY: default handling.
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

#[test]
fn closing_start_keeps_the_resident_window_alive() {
    // SAFETY: a private, never shown window on this test thread. SC_CLOSE is Alt+F4.
    unsafe {
        let instance = GetModuleHandleW(None).unwrap();
        let name = w!("explorust.test.start.close");
        let class = WNDCLASSW {
            lpfnWndProc: Some(menu_proc),
            hInstance: instance.into(),
            lpszClassName: name,
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&class), 0);
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW, name, w!(""), WS_POPUP, 0, 0, 1, 1,
            None, None, Some(instance.into()), None,
        ).unwrap();
        SendMessageW(h, WM_SYSCOMMAND, Some(WPARAM(SC_CLOSE as usize)), None);
        let alive = IsWindow(Some(h)).as_bool();
        if alive {
            DestroyWindow(h).unwrap();
        }
        UnregisterClassW(name, Some(instance.into())).unwrap();
        assert!(alive, "Alt+F4 destroyed the resident Start window");
    }
}

unsafe extern "system" fn menu_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let scale = with(|s| s.scale).unwrap_or(1.0);
    match msg {
        WM_CLOSE => {
            // Alt+F4 dismisses the menu. Only Shutdown destroys the resident window.
            hide(true, "close");
            return LRESULT(0);
        }
        index::WM_FILES => {
            // SAFETY: made by Box::into_raw in the index worker and posted once.
            let b = unsafe { Box::from_raw(lp.0 as *mut index::Batch) };
            search::files(*b);
            return LRESULT(0);
        }
        WM_SETTINGS => {
            // SAFETY: made by Box::into_raw in the settings loader and posted once.
            let b = unsafe { Box::from_raw(lp.0 as *mut Vec<crate::sources::Setting>) };
            search::settings_loaded(*b);
            return LRESULT(0);
        }
        data::WM_LOADED => {
            // SAFETY: the pointer was made by Box::into_raw and posted once by the loader.
            data::loaded(*unsafe { Box::from_raw(lp.0 as *mut data::Loaded) });
            return LRESULT(0);
        }
        data::WM_APPLY_DATA => {
            data::apply();
            return LRESULT(0);
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            if msg == WM_SETTINGCHANGE {
                let animate = render::kit::animations();
                let changed = render::lang::is_change(lp);
                with(|s| {
                    s.animate = animate;
                    if changed {
                        s.s = strings::for_langid(render::lang::ui_language());
                        s.dirty = true;
                        if s.shown {
                            let _ = s.draw();
                        }
                    }
                });
            }
            if with(|s| s.shown) == Some(true) {
                position::queue_rescale(h);
            }
            return LRESULT(0);
        }
        position::WM_RESCALE => {
            position::rescale(h);
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE && with(|s| s.shown) == Some(true) {
                hide(false, &format!("deactivated, to {}", describe_window(HWND(lp.0 as _))));
            }
        }
        WM_KEYDOWN => {
            key(wp.0 as u16, lp.0 & (1 << 30) != 0);
            return LRESULT(0);
        }
        WM_SYSKEYDOWN | WM_SYSKEYUP if wp.0 as u16 == VK_F10.0 && shift_down() => {
            if msg == WM_SYSKEYDOWN {
                key(VK_F10.0, lp.0 & (1 << 30) != 0);
            }
            return LRESULT(0);
        }
        WM_CHAR => {
            search::ch(wp.0 as u16);
            return LRESULT(0);
        }
        WM_DWMCOLORIZATIONCOLORCHANGED => {
            with(|s| s.refresh_accent());
            if with(|s| s.shown) == Some(true) {
                redraw();
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = dips(lp, scale);
            if flyout::dismissed_by_press(x, y) {
                return LRESULT(0);
            }
            if field::press(x, y, msg == WM_LBUTTONDBLCLK) {
                if msg == WM_LBUTTONDOWN {
                    // SAFETY: capture our own window to follow a selection outside the field.
                    unsafe { SetCapture(h) };
                }
            } else {
                pointer::press(h, x, y);
            }
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => {
            with(|s| s.search_drag = false);
            pointer::lost_capture();
            data::apply_later(h);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let (x, y) = dips(lp, scale);
            if field::drag(x) {
                return LRESULT(0);
            }
            if !TRACKING.with(|t| t.replace(true)) {
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                // SAFETY: asks for WM_MOUSELEAVE on our window.
                let _ = unsafe { TrackMouseEvent(&mut tme) };
            }
            // SAFETY: the pointer's place when this message was posted.
            let at = unsafe { GetMessagePos() };
            if POINTER.replace(at) != at {
                hover(Some((x, y)));
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            TRACKING.with(|t| t.set(false));
            hover(None);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (x, y) = dips(lp, scale);
            field::drag(x);
            if end_search_drag() {
                return LRESULT(0);
            }
            pointer::release(x, y);
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            let (x, y) = dips(lp, scale);
            context(x, y);
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            wheel(((wp.0 >> 16) & 0xFFFF) as u16 as i16, pointer_at(h, lp.0 as u32, scale));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == data::AHEAD_TIMER => {
            data::draw_ahead();
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIP_TIMER => {
            // SAFETY: our own timer, which runs once.
            let _ = unsafe { KillTimer(Some(h), TIP_TIMER) };
            with(|s| s.show_tip());
            redraw();
            return LRESULT(0);
        }
        WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
            // SAFETY: the pointer's place, and a cursor shared by the system.
            unsafe {
                let (x, y) = pointer_at(h, GetMessagePos(), scale);
                if with(|s| s.hit(x, y)) == Some(Hit::Search) && let Ok(beam) = LoadCursorW(None, IDC_IBEAM) {
                    SetCursor(Some(beam));
                    return LRESULT(1);
                }
            }
        }
        _ => {}
    }
    // SAFETY: default handling.
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}
