//! The window: one popup that stays alive, cloaked, between two uses. The state lives in a
//! `RefCell`; what can re-enter the window procedure (the foreground) is called outside of it.
//!
//! The clipboard page takes the foreground: Windows gives its history to the app in front only. The
//! emoji page types in the app in front and leaves it there, as Windows' own does: the hook lends it
//! the keys (`keys::lend`), and it looks for what closes it itself.

mod draw;
mod emojis;
mod input;
mod worker;

use crate::model::{Effect, History, Key, Model, Page};
use crate::place::{self, Rect};
use crate::strings::{self, Strings};
use crate::{clip, log, recents, table};
use bus::LentKey;
use draw::Painter;
use render::kit;
use render::style::{self, Part, WindowStyle};
use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmFlush, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{HSTRING, PCWSTR, w};
use worker::{Job, Jobs, WATCHING};

/// The emojis the font draws: lParam owns a `Vec<table::Entry>`.
const MSG_TABLE: u32 = WM_APP + 1;
/// Windows' history: lParam owns a `(History, Vec<clip::Entry>)`.
const MSG_HISTORY: u32 = WM_APP + 2;
const CLASS: PCWSTR = w!("explorust.panels.window");
/// Start's acrylic tint and border, ABGR.
const TINT: u32 = 0xC020_2020;
const BORDER: u32 = 0x003A_3A3A;
const LONG_PRESS: usize = 1;
const LONG_PRESS_MS: u32 = 500;
/// The timer that looks whether the user went elsewhere, while the panel is not in front.
const AWAY: usize = 2;
const AWAY_MS: u32 = 30;
/// The timer that gives the foreground back once the panel closed. Windows hands a timer out after
/// the keys: those typed right behind Escape are read by then.
const LEAVE: usize = 3;
const LEAVE_MS: u32 = 10;

struct Panel {
    hwnd: HWND,
    model: Model,
    painter: Painter,
    strings: &'static Strings,
    jobs: Jobs,
    shown: bool,
    /// The page the keyboard is set up for (see `follow`).
    keys_for: Option<Page>,
    /// The window in front, or in front before the panel took its place: where a pick goes.
    previous: HWND,
    leaving: Option<Leaving>,
    dirty: bool,
    last_frame: Option<Instant>,
    /// Where the left button went down, until it comes up or becomes a long press.
    pressed: Option<(f32, f32)>,
    /// A button went down on the panel and is still held.
    button: bool,
}

/// The panel closed and the foreground is about to go back to `previous`.
#[derive(Default)]
struct Leaving {
    /// The clipboard entry to paste there.
    paste: Option<String>,
    /// The keys the panel got since: they are meant for that window.
    missed: Vec<INPUT>,
}

thread_local! {
    /// A window procedure or a frame panicked: `run` cleans up, then panics again for the shell.
    static PANICKED: Cell<bool> = const { Cell::new(false) };
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
    /// The panel moves to another screen itself: that is not a change of scale under it.
    static MOVING: Cell<bool> = const { Cell::new(false) };
}

fn with<R>(f: impl FnOnce(&mut Panel) -> R) -> Option<R> {
    PANEL.with(|c| c.try_borrow_mut().ok()?.as_mut().map(f))
}

pub fn run() {
    // SAFETY: the DPI context and COM of this thread only.
    let (dpi, com) = unsafe {
        (SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2), CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok())
    };
    match create() {
        Ok(()) => {
            // The window and the worker go too when a frame panics.
            if std::panic::catch_unwind(message_loop).is_err() {
                PANICKED.set(true);
            }
        }
        Err(e) => log::line(&format!("panels: windows not created: {e}")),
    }
    WATCHING.store(false, Ordering::Relaxed);
    if let Some(p) = PANEL.with(|c| c.borrow_mut().take()) {
        p.jobs.send(Job::Stop);
        let hwnd = p.hwnd;
        drop(p);
        // SAFETY: our own window, on its thread.
        let _ = unsafe { DestroyWindow(hwnd) };
    }
    log::line("panels: stopped");
    // SAFETY: puts back what was set above.
    unsafe {
        if !dpi.0.is_null() {
            SetThreadDpiAwarenessContext(dpi);
        }
        if com {
            CoUninitialize();
        }
    }
    if PANICKED.take() {
        panic!("panels: a window procedure or a frame panicked");
    }
}

/// Runs a window procedure's work; a panic must not cross into Windows, which ends the process.
fn guarded(work: impl FnOnce() -> LRESULT) -> LRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| {
        PANICKED.set(true);
        // SAFETY: ends this thread's message loop.
        unsafe { PostQuitMessage(0) };
        LRESULT(0)
    })
}

fn create() -> windows_core::Result<()> {
    // SAFETY: window classes and windows owned by this thread.
    unsafe {
        let inst = GetModuleHandleW(None)?;
        let command = HSTRING::from(bus::class_of(bus::Owner::Panels));
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(command_proc), hInstance: inst.into(), lpszClassName: PCWSTR(command.as_ptr()), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(panel_proc), hInstance: inst.into(), lpszClassName: CLASS, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, CLASS, w!("explorust panels"), WS_POPUP,
            0, 0, 1, 1, None, None, Some(inst.into()), None,
        )?;
        cloak(hwnd, true);
        style::bind_with_repaint(hwnd, Part::Start, WindowStyle::popup(TINT, BORDER), Some(|_| {
            guarded(|| {
                with(|p| p.shown && p.draw());
                LRESULT(0)
            });
        }));
        let mut model = Model::new();
        model.recents = std::fs::read_to_string(recents_file()).map(|t| recents::parse(&t)).unwrap_or_default();
        let panel = Panel {
            hwnd,
            model,
            painter: Painter::new(hwnd)?,
            strings: strings::for_langid(render::lang::ui_language()),
            jobs: worker::spawn(hwnd),
            shown: false,
            keys_for: None,
            previous: HWND::default(),
            leaving: None,
            dirty: false,
            last_frame: None,
            pressed: None,
            button: false,
        };
        PANEL.with(|c| *c.borrow_mut() = Some(panel));
        // Last: a command that finds this window finds the panel ready.
        let command = CreateWindowExW(Default::default(), &command, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(inst.into()), None)?;
        bus::listen(command);
        log::line("panels: ready");
        Ok(())
    }
}

/// Waits for messages at rest; while something moves, empties the queue then draws one frame per
/// refresh of the screen.
fn message_loop() {
    let mut msg = MSG::default();
    loop {
        let moving = with(|p| p.shown && p.last_frame.is_some()).unwrap_or(false);
        // SAFETY: a plain message loop on this thread.
        unsafe {
            if !moving {
                if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                    return;
                }
                dispatch(&msg);
            }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return;
                }
                dispatch(&msg);
            }
            if with(Panel::frame).unwrap_or(false) {
                let _ = DwmFlush();
            }
        }
    }
}

fn dispatch(msg: &MSG) {
    // SAFETY: a message this thread's queue just gave.
    unsafe {
        let _ = TranslateMessage(msg);
        DispatchMessageW(msg);
    }
}

fn cloak(hwnd: HWND, on: bool) {
    let v = i32::from(on);
    // SAFETY: DWMWA_CLOAK takes a BOOL.
    let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, (&raw const v).cast(), 4) };
}

fn recents_file() -> std::path::PathBuf {
    log::dir().join("emoji-recents.txt")
}

impl Panel {
    /// Draws a frame if one is due. True while something still moves.
    fn frame(&mut self) -> bool {
        if !self.shown || !(self.dirty || self.last_frame.is_some()) {
            return false;
        }
        let now = Instant::now();
        // The first frame after a rest has no frame before it.
        let dt = self.last_frame.map_or(0.008, |t| (now - t).as_secs_f32());
        let moving = self.model.tick(dt);
        self.last_frame = moving.then_some(now);
        self.draw();
        self.last_frame.is_some()
    }

    fn draw(&mut self) -> bool {
        self.dirty = false;
        // A lost device is the shell's to handle: it hears of it and reloads (`Device::on_device_lost`).
        let drawn = self.painter.draw(&self.model, self.strings);
        if let Err(e) = &drawn {
            log::line(&format!("panels: draw: {e}"));
        }
        if self.painter.unfinished {
            self.last_frame.get_or_insert_with(Instant::now);
        }
        drawn.is_ok()
    }

    /// What an open clipboard page needs from Windows.
    fn watch(&mut self) {
        let clipboard = self.shown && self.model.page == Page::Clipboard;
        if WATCHING.swap(clipboard, Ordering::Relaxed) != clipboard && clipboard {
            self.jobs.send(Job::Refresh);
        }
    }
}

/// The monitor of a point: its work area and its scale.
fn monitor(anchor: Rect) -> (Rect, f32) {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut x, mut y) = (96, 96);
    // SAFETY: queries into sized locals.
    unsafe {
        let m = MonitorFromPoint(POINT { x: anchor.left, y: anchor.top }, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(m, &mut info);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    let r = info.rcWork;
    (Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }, x as f32 / 96.0)
}

/// Win+V, Win+. or Win+;: opens the page, goes to it from the other one, closes it when it shows.
fn toggle(page: Page) {
    match with(|p| (p.shown, p.model.page)) {
        Some((true, now)) if now == page => hide(true, "same chord"),
        Some((true, _)) => {
            with(|p| p.model.open(page));
            follow();
        }
        Some((false, _)) => open(page),
        None => {}
    }
}

fn open(page: Page) {
    let start = Instant::now();
    let Some(hwnd) = with(|p| p.hwnd) else { return };
    if with(|p| p.leaving.take()).flatten().is_some() {
        // Asked for again before the foreground went: it stays.
        // SAFETY: as in `leave`.
        let _ = unsafe { KillTimer(Some(hwnd), LEAVE) };
        input::hold(false);
    }
    if page == Page::Emoji {
        // Before the first frame: what is typed meanwhile is a search already.
        input::lend(Some(hwnd));
    }
    let previous = window_for(page, hwnd);
    let caret = input::caret(previous);
    let anchor = caret.unwrap_or_else(input::pointer);
    let (work, scale) = monitor(anchor);
    let (w, h) = place::size(draw::SIZE.0, draw::SIZE.1, scale, work);
    let (x, y) = place::place(anchor, work, (w, h), (8.0 * scale).round() as i32);
    let Some((animate, true)) = with(|p| {
        p.model.animate = kit::animations();
        p.model.history = History::Unknown;
        p.model.open(page);
        p.model.glide.settle();
        // A small screen shows the whole panel, smaller.
        p.painter.scale = scale.min(w as f32 / draw::SIZE.0).min(h as f32 / draw::SIZE.1);
        let drawn = p.painter.resize(w, h).is_ok() && p.draw();
        (p.model.animate, drawn)
    }) else {
        return input::lend(None);
    };
    // SAFETY: moves our own window while it is out of sight.
    unsafe {
        MOVING.set(true);
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        MOVING.set(false);
    }
    if animate {
        with(|p| p.painter.slide_in());
    }
    cloak(hwnd, false);
    log::line(&format!(
        "panels: {page:?} open, first frame {:.1} ms after the command, at the {}, scale {scale}",
        start.elapsed().as_secs_f32() * 1000.0,
        if caret.is_some() { "caret" } else { "pointer" }
    ));
    with(|p| {
        p.shown = true;
        p.previous = previous;
    });
    follow();
}

/// The window a pick of `page` goes to. A popup of the shell in front (Start, to search an emoji)
/// closes when the clipboard page takes its place.
fn window_for(page: Page, hwnd: HWND) -> HWND {
    // SAFETY: a query.
    let front = unsafe { GetForegroundWindow() };
    // Just closed, the panel can still be in front itself.
    if page == Page::Emoji && front != hwnd { front } else { bus::behind(hwnd) }
}

/// Sets the keyboard up for the page shown, when it changed.
fn follow() {
    let Some((hwnd, page, before)) = with(|p| {
        p.dirty = true;
        (p.hwnd, p.model.page, p.keys_for.replace(p.model.page))
    }) else {
        return;
    };
    if before != Some(page) {
        match page {
            Page::Clipboard => {
                if before.is_some() {
                    with(|p| p.previous = window_for(page, hwnd));
                }
                // SAFETY: the timer set below.
                let _ = unsafe { KillTimer(Some(hwnd), AWAY) };
                let front = input::take_foreground(hwnd);
                if before.is_some() {
                    input::lend(None);
                }
                if !front {
                    // Without the foreground nothing would close it.
                    return hide(false, "no foreground");
                }
            }
            Page::Emoji => {
                if before.is_some() {
                    input::lend(Some(hwnd));
                }
                // SAFETY: a query.
                if unsafe { GetForegroundWindow() } == hwnd {
                    with(|p| input::restore(p.previous));
                }
                input::buttons();
                // SAFETY: a timer of our own window, killed when the page or the panel closes.
                unsafe { SetTimer(Some(hwnd), AWAY, AWAY_MS, None) };
            }
        }
    }
    // Windows gives its history to the foreground app only: asked for now, not before.
    with(Panel::watch);
}

/// Whether the user went elsewhere under the emoji page: another window is in front, or a button
/// went down outside of the panel.
fn away() -> bool {
    let (down, pressed) = input::buttons();
    with(|p| {
        let on_panel = p.button;
        p.button &= down;
        // SAFETY: queries into a sized local.
        let front = unsafe { GetForegroundWindow() };
        if p.previous.is_invalid() {
            p.previous = front;
        }
        let window_changed = !front.is_invalid() && front != p.previous && front != p.hwnd;
        window_changed || (pressed && !on_panel && !input::over(p.hwnd))
    }) == Some(true)
}

/// `restore`: gives the foreground back to the window that had it, if the panel still has it.
fn hide(restore: bool, why: &str) {
    // SAFETY: a query.
    let front = with(|p| p.shown && unsafe { GetForegroundWindow() } == p.hwnd) == Some(true);
    if restore && front {
        leave(None);
    }
    close(why);
}

/// Prepares to give the foreground back, with an entry to paste: see `LEAVE`.
fn leave(paste: Option<String>) {
    input::hold(true);
    with(|p| {
        p.leaving = Some(Leaving { paste, missed: Vec::new() });
        // SAFETY: a timer of our own window, killed by `left`.
        unsafe { SetTimer(Some(p.hwnd), LEAVE, LEAVE_MS, None) };
    });
}

/// The keys behind the one that closed the panel are read: the worker does the rest.
fn left() {
    with(|p| {
        // SAFETY: as in `leave`.
        let _ = unsafe { KillTimer(Some(p.hwnd), LEAVE) };
        let Some(leaving) = p.leaving.take() else { return };
        let window = p.previous.0 as isize;
        if let Some(id) = leaving.paste {
            p.jobs.send(Job::Paste(id, window));
        }
        p.jobs.send(Job::Back(leaving.missed, window));
        p.jobs.send(Job::Forget);
    });
}

fn close(why: &str) {
    with(|p| {
        if !p.shown {
            return;
        }
        p.shown = false;
        p.last_frame = None;
        p.pressed = None;
        p.button = false;
        cloak(p.hwnd, true);
        if p.keys_for.take() == Some(Page::Emoji) {
            // SAFETY: the timer set in `follow`.
            let _ = unsafe { KillTimer(Some(p.hwnd), AWAY) };
            input::lend(None);
        }
        p.model.close();
        // The history lives in Windows: no copy of it stays here.
        p.model.entries = Vec::new();
        p.painter.clear();
        p.watch();
        if p.leaving.is_none() {
            p.jobs.send(Job::Forget);
        }
        log::line(&format!("panels: closed ({why})"));
    });
}

fn apply(effect: Effect) {
    match effect {
        Effect::None => {}
        Effect::Close => return hide(true, "Escape"),
        Effect::Paste(id) => {
            leave(Some(id));
            return close("pasted");
        }
        Effect::Insert(text) => {
            if away() {
                return hide(false, "another window took the foreground");
            }
            // It is in front, except just after the clipboard page.
            let typed = with(|p| p.previous).is_some_and(input::give_back) && input::type_text(&text);
            if !typed {
                log::line("panels: the window took no key");
            }
            with(|p| {
                recents::push(&mut p.model.recents, &text);
                p.jobs.send(Job::SaveRecents(recents_file(), p.model.recents.join("\n")));
            });
        }
        Effect::Delete(id) => {
            with(|p| p.jobs.send(Job::Delete(id)));
        }
        Effect::Clear => {
            with(|p| p.jobs.send(Job::Clear));
        }
        Effect::Enable => {
            with(|p| p.jobs.send(Job::Enable));
        }
    }
    follow();
}

fn down(vk: VIRTUAL_KEY) -> bool {
    // SAFETY: reads the key state of this thread.
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

fn key(vk: VIRTUAL_KEY, shift: bool, ctrl: bool) -> Option<Key> {
    Some(match vk {
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_TAB => if shift { Key::BackTab } else { Key::Tab },
        VK_RETURN => Key::Enter,
        VK_ESCAPE => Key::Escape,
        VK_DELETE => Key::Delete,
        VK_BACK => if ctrl { Key::BackWord } else { Key::Backspace },
        VK_APPS => Key::Menu,
        VK_F10 if shift => Key::Menu,
        _ => return None,
    })
}

/// A key does its work in the panel. False when it is not one of its keys.
fn press(vk: VIRTUAL_KEY, shift: bool, ctrl: bool, repeat: bool) -> bool {
    let Some(k) = key(vk, shift, ctrl) else { return false };
    // A held Enter picks once.
    if !(repeat && k == Key::Enter) {
        apply(with(|p| p.model.key(k)).unwrap_or(Effect::None));
    }
    true
}

/// A key the hook lent.
fn lent(key: LentKey) {
    let vk = VIRTUAL_KEY(key.vk);
    if with(|p| p.shown) == Some(true) && away() {
        hide(false, "another window took the foreground");
    }
    if with(|p| p.shown) != Some(true) {
        // Typed behind the one that closed the panel: the app gets it.
        input::again(key);
    } else if vk == VK_PACKET {
        typed(key.scan);
    } else if !press(vk, key.shift, key.ctrl, key.repeat) {
        input::characters(key).into_iter().for_each(typed);
    }
}

/// The point of a mouse message, in DIPs.
fn at(lparam: LPARAM, scale: f32) -> (f32, f32) {
    (f32::from(lparam.0 as i16) / scale, f32::from((lparam.0 >> 16) as i16) / scale)
}

unsafe extern "system" fn command_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    guarded(|| on_command(hwnd, msg, wparam, lparam))
}

fn on_command(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg != bus::MSG_COMMAND {
        // SAFETY: default handling.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    match bus::decode(wparam, lparam) {
        Some((bus::Command::ClipboardHistory, _)) => toggle(Page::Clipboard),
        Some((bus::Command::EmojiPanel, _)) => toggle(Page::Emoji),
        // SAFETY: ends this thread's message loop.
        Some((bus::Command::Shutdown, _)) => unsafe { PostQuitMessage(0) },
        _ => return LRESULT(0),
    }
    LRESULT(1)
}

unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    guarded(|| on_message(hwnd, msg, wparam, lparam))
}

fn on_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        MSG_TABLE => {
            // SAFETY: the worker boxed this table for us and gave up its ownership.
            let table = unsafe { Box::from_raw(lparam.0 as *mut Vec<table::Entry>) };
            with(|p| {
                p.model.set_table(*table);
                p.dirty = true;
            });
        }
        MSG_HISTORY => {
            // SAFETY: as above.
            let (state, entries) = *unsafe { Box::from_raw(lparam.0 as *mut (History, Vec<clip::Entry>)) };
            with(|p| {
                if p.shown {
                    p.painter.keep_images(&entries);
                    p.model.set_history(state, entries);
                    p.dirty = true;
                }
            });
        }
        bus::MSG_LENT_KEY => lent(LentKey::unpack(wparam.0, lparam.0)),
        // Every lent key was read: those held back since go on.
        bus::MSG_LENT_END => input::hold(false),
        WM_MOUSEACTIVATE if with(|p| p.keys_for) == Some(Some(Page::Emoji)) => return LRESULT(MA_NOACTIVATE as isize),
        WM_ACTIVATE => {
            if wparam.0 as u32 & 0xFFFF == WA_INACTIVE && with(|p| p.keys_for) == Some(Some(Page::Clipboard)) {
                hide(false, "foreground lost");
            }
        }
        // Out of sight, a key left in the queue picks nothing.
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP | WM_CHAR if with(|p| p.shown) == Some(false) => missed(msg, wparam, lparam),
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let ours = press(VIRTUAL_KEY(wparam.0 as u16), down(VK_SHIFT), down(VK_CONTROL), lparam.0 & (1 << 30) != 0);
            if !ours && msg == WM_SYSKEYDOWN {
                // SAFETY: Alt+F4 and the like keep their meaning.
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
        }
        WM_CHAR => {
            typed(wparam.0 as u16);
        }
        WM_MOUSEMOVE => {
            with(|p| {
                let (x, y) = at(lparam, p.painter.scale);
                p.dirty |= p.model.hover(x, y);
            });
        }
        WM_LBUTTONDOWN => {
            on_button();
            with(|p| p.pressed = Some(at(lparam, p.painter.scale)));
            // SAFETY: a timer of our own window, killed when the button comes up.
            unsafe { SetTimer(Some(hwnd), LONG_PRESS, LONG_PRESS_MS, None) };
        }
        WM_TIMER if wparam.0 == LONG_PRESS => {
            // SAFETY: as above.
            let _ = unsafe { KillTimer(Some(hwnd), LONG_PRESS) };
            with(|p| {
                if let Some((x, y)) = p.pressed
                    && p.model.choose_tone_at(x, y)
                {
                    p.pressed = None;
                    p.dirty = true;
                }
            });
        }
        WM_TIMER if wparam.0 == AWAY => {
            if away() {
                hide(false, "the user went elsewhere");
            }
        }
        WM_TIMER if wparam.0 == LEAVE => left(),
        WM_LBUTTONUP => {
            // SAFETY: as above.
            let _ = unsafe { KillTimer(Some(hwnd), LONG_PRESS) };
            let effect = with(|p| {
                let (x, y) = at(lparam, p.painter.scale);
                p.pressed.take().map(|_| p.model.click(x, y))
            });
            if let Some(Some(effect)) = effect {
                apply(effect);
            }
        }
        WM_RBUTTONDOWN | WM_MBUTTONDOWN => on_button(),
        WM_RBUTTONUP => {
            with(|p| {
                let (x, y) = at(lparam, p.painter.scale);
                p.model.choose_tone_at(x, y);
                p.dirty = true;
            });
        }
        WM_MOUSEWHEEL => {
            let notches = f32::from((wparam.0 >> 16) as i16) / WHEEL_DELTA as f32;
            with(|p| {
                p.model.wheel(-notches * 96.0);
                p.dirty = true;
            });
        }
        // The size and the scale are set when it opens; a change under an open panel closes it.
        WM_SETTINGCHANGE if render::lang::is_change(lparam) => {
            with(|p| {
                p.strings = strings::for_langid(render::lang::ui_language());
                p.dirty = true;
            });
        }
        WM_DPICHANGED if !MOVING.get() => hide(true, "scale changed"),
        WM_DPICHANGED => {}
        WM_CLOSE => hide(true, "closed"),
        // SAFETY: default handling.
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

/// A button went down on the panel: it is no click elsewhere.
fn on_button() {
    input::buttons();
    with(|p| p.button = true);
}

/// A key behind the one that closed the clipboard page.
fn missed(msg: u32, wparam: WPARAM, lparam: LPARAM) {
    thread_local!(static NO_KEY: Cell<bool> = const { Cell::new(false) });
    let vk = VIRTUAL_KEY(wparam.0 as u16);
    let keys = &mut Vec::new();
    match msg {
        // The character of a key comes again with it; one a program typed has only that.
        WM_CHAR if NO_KEY.take() => keys.extend(input::unit(wparam.0 as u16)),
        WM_CHAR => {}
        _ if vk == VK_PACKET => NO_KEY.set(matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN)),
        _ => keys.push(input::read(vk, lparam, matches!(msg, WM_KEYUP | WM_SYSKEYUP))),
    }
    with(|p| p.leaving.as_mut().map(|l| l.missed.append(keys)));
}

/// One UTF-16 unit typed; an emoji from another keyboard comes in two.
fn typed(unit: u16) {
    thread_local!(static HIGH: Cell<Option<u16>> = const { Cell::new(None) });
    if (0xD800..0xDC00).contains(&unit) {
        return HIGH.set(Some(unit));
    }
    let units = HIGH.take().into_iter().chain([unit]);
    for c in char::decode_utf16(units).flatten() {
        with(|p| {
            p.model.type_char(c);
            p.dirty = true;
        });
    }
}
