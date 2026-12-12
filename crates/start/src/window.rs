//! Start's windows and message loop: a message-only command window on the bus, and the resident
//! menu window, cloaked until a command shows it. Handlers compute what to do under a short borrow
//! of the state and act after it, since SetForegroundWindow and menus re-enter the window procedure.

use crate::apps;
use crate::layout::{self as L, Hit};
use crate::power::{self, Power};
use crate::scene::{RecKind, Start, View};
use crate::{index, log, menu, model, shortcuts, strings};
use shortcuts::{Key, Shortcut};
use render::style::{self, Part, WindowStyle};
use std::cell::{Cell, RefCell};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAK, DwmFlush, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, INPUT, INPUT_MOUSE, ReleaseCapture, SendInput, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_APPS, VK_DOWN, VK_ESCAPE, VK_F10, VK_LEFT,
    VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{HSTRING, PCWSTR, PWSTR, w};

mod data;
mod app_menu;
mod field;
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
    menu::dark();
    if let Err(e) = create() {
        log::line(&format!("start: windows not created: {e}"));
    } else {
        let mut msg = MSG::default();
        // SAFETY: a plain message loop on this thread.
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            unsafe {
                // Space on a focused control invokes it, so it must not also queue search text.
                if !(msg.hwnd == menu_hwnd() && msg.message == WM_KEYDOWN
                    && msg.wParam.0 as u16 == VK_SPACE.0 && space_activates())
                {
                    let _ = TranslateMessage(&msg);
                }
                DispatchMessageW(&msg);
            }
        }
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
            L::W as i32,
            L::H as i32,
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
        let mut start = Start::new(hwnd, scale, s, user_name())?;
        if let Some(placement) = position::initial(hwnd, scale) {
            let (x, y, w, h) = placement.pixels;
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            start.scale = placement.scale;
            start.geometry = placement.geometry;
        }
        let pills = start.buttons;
        ST.with(|c| *c.borrow_mut() = Some(start));
        log::line(&format!(
            "start: resident window ready, cloaked, scale {scale}, {}, pills all {} back {}",
            if s.french { "fr" } else { "en" },
            pills.all,
            pills.back
        ));
        data::initialize();
        search::start(hwnd, (L::LIST_ICON * scale).round() as i32);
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

fn toggle(search: bool, msg_time: i32) {
    let shown = with(|s| (s.shown, s.search_focus)).unwrap_or((false, false));
    match shown {
        (true, focus) if search && !focus => {
            with(|s| s.focus_search());
            redraw();
        }
        (true, _) => hide(true, "toggled"),
        (false, _) => open(search, msg_time),
    }
}

fn open(search: bool, msg_time: i32) {
    let t0 = Instant::now();
    search::reset_input();
    // SAFETY: tick count and window queries.
    let (queued, prev) = unsafe { ((GetTickCount() as i32).wrapping_sub(msg_time), GetForegroundWindow()) };
    let hwnd = menu_hwnd();
    let Some(bounds) = position::prepare_open(hwnd) else { return };
    let (x, y, w, h) = bounds.pixels;
    // Rows loaded while recommended files were on must not reach the first frame.
    let tracked = crate::recent::tracked();
    if with(|s| {
        s.reset();
        s.gate_files(tracked);
        if let Err(e) = s.resize_surface(w as u32, h as u32) {
            log::line(&format!("start resize: {e}"));
            return false;
        }
        s.scale = bounds.scale;
        let old = s.geometry.per_page();
        s.geometry = bounds.geometry;
        s.reconcile_pages(old);
        if search {
            s.focus_search();
        }
        if let Err(e) = s.draw() {
            log::line(&format!("start draw: {e}"));
            return false;
        }
        s.shown = true;
        s.prev_fg = prev;
        true
    }) != Some(true) {
        return;
    }
    data::request();
    // SAFETY: positions, uncloaks and focuses our own window.
    unsafe {
        let slide = (L::SLIDE * bounds.scale).round();
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y + slide as i32, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        cloak(hwnd, false);
        let fg = foreground(hwnd);
        let _ = DwmFlush();
        let first = t0.elapsed().as_secs_f32() * 1000.0;
        let a = Instant::now();
        let mut frames = 0;
        loop {
            let p = model::open_progress(a.elapsed().as_secs_f32() * 1000.0, L::OPEN_MS);
            let dy = ((1.0 - p) * slide).round() as i32;
            let _ = SetWindowPos(hwnd, None, x, y + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            if p >= 1.0 {
                break;
            }
            let _ = DwmFlush();
            frames += 1;
        }
        log::line(&format!(
            "open{}: key to handler {queued} ms (message time), handler to first presented frame {first:.1} ms, foreground {fg}, slide {frames} frames in {:.0} ms",
            if search { " on search" } else { "" },
            a.elapsed().as_secs_f32() * 1000.0
        ));
    }
}

fn hide(restore: bool, why: &str) {
    let Some(Some(prev)) = with(|s| {
        if !s.shown {
            return None;
        }
        s.shown = false;
        s.menu_open = false;
        s.pending_search_keys = None;
        Some(s.prev_fg)
    }) else {
        return;
    };
    let hwnd = menu_hwnd();
    end_search_drag();
    pointer::cancel(hwnd);
    cloak(hwnd, true);
    // SAFETY: hands the foreground back to the window that had it, when we still hold it. On a
    // helper thread: in g1 the call never returned for a UWP frame (ApplicationFrameWindow) and
    // hung Start's UI thread.
    unsafe {
        if restore && GetForegroundWindow() == hwnd && !prev.is_invalid() && prev != hwnd && IsWindow(Some(prev)).as_bool() {
            let p = prev.0 as isize;
            let _ = std::thread::Builder::new().name("start-restore".into()).spawn(move || {
                let t = Instant::now();
                let ok = SetForegroundWindow(HWND(p as _)).as_bool();
                log::line(&format!("hide: foreground back to {} {ok} in {} ms", describe_window(HWND(p as _)), t.elapsed().as_millis()));
            });
        }
    }
    log::line(&format!("hide: {why}"));
    with(|s| {
        s.reset();
        if let Err(e) = s.resize_surface(1, 1) {
            log::line(&format!("hidden start resize: {e}"));
        }
    });
}

enum Target {
    App(String),
    File(String),
}

fn launch(t: Target, from: &'static str) {
    if let Target::App(a) = &t {
        if let Some(u) = with(|s| s.count_use(a)) {
            crate::sources::save_usage(&u);
        }
    }
    let _ = std::thread::Builder::new().name("start-launch".into()).spawn(move || {
        // SAFETY: COM for this worker thread.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let t0 = Instant::now();
        let (what, r) = match &t {
            Target::App(a) => (a.clone(), apps::launch(a)),
            Target::File(f) => (f.clone(), apps::open_path(f)),
        };
        let ms = t0.elapsed().as_millis();
        match r {
            Ok(pid) => log::line(&format!("launch from {from}: {what}: pid {pid} in {ms} ms")),
            Err(e) => log::line(&format!("launch from {from}: {what}: failed: {e}")),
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

fn screen_point(hwnd: HWND, x: f32, y: f32, scale: f32) -> (i32, i32) {
    let mut p = POINT { x: (x * scale) as i32, y: (y * scale) as i32 };
    // SAFETY: converts a point of our own window.
    let _ = unsafe { ClientToScreen(hwnd, &mut p) };
    (p.x, p.y)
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
        Launch(Target, &'static str),
        PowerMenu,
        UserMenu,
        Search(usize),
    }
    let act = with(|s| {
        match hit {
            Hit::Search => {
                s.focus_search();
                Act::None
            }
            Hit::AllApps => {
                s.view = View::AllApps;
                s.scroll = 0.0;
                s.focus = Hit::Back;
                s.search_focus = false;
                s.dirty = true;
                Act::None
            }
            Hit::Back => {
                if s.view == View::Letters {
                    s.close_letters();
                } else {
                    s.view = View::Main;
                    s.focus = Hit::AllApps;
                    s.search_focus = false;
                    s.dirty = true;
                }
                Act::None
            }
            Hit::Letter(letter) => {
                s.select_letter(letter);
                Act::None
            }
            Hit::PageDot(p) => {
                s.page = p;
                s.dirty = true;
                Act::None
            }
            Hit::Tile(i) => s.tile_app(i).map_or(Act::None, |a| Act::Launch(Target::App(s.apps[a].aumid.clone()), "grid")),
            Hit::Row(i) if s.view == View::Search => {
                s.found.sel = Some(i);
                Act::Search(0)
            }
            Hit::Action(i) => Act::Search(i),
            Hit::Row(i) => {
                let from = if s.view == View::AllApps { "all apps" } else { "search" };
                s.row_app(i).map_or(Act::None, |a| Act::Launch(Target::App(s.apps[a].aumid.clone()), from))
            }
            Hit::Rec(i) => match s.recs.get(i).map(|r| &r.kind) {
                Some(RecKind::File(f)) => Act::Launch(Target::File(f.link.clone()), "recommended"),
                Some(RecKind::App(a)) => Act::Launch(Target::App(a.clone()), "recommended"),
                None => Act::None,
            },
            Hit::Power => Act::PowerMenu,
            Hit::User => Act::UserMenu,
            Hit::None => Act::None,
        }
    });
    match act {
        Some(Act::Launch(t, from)) => launch(t, from),
        Some(Act::PowerMenu) => power_menu(),
        Some(Act::UserMenu) => user_menu(),
        Some(Act::Search(i)) => search::run_action(i),
        _ => redraw(),
    }
}

fn redraw() {
    with(|s| {
        if s.dirty {
            let _ = s.draw();
        }
    });
}

/// Runs a popup menu with the state released, marking it open so deactivation keeps Start up.
fn popup(x: f32, y: f32, items: &[(u32, &str)], up: bool) -> u32 {
    let Some((hwnd, scale)) = with(|s| {
        if !s.shown || s.menu_open {
            return None;
        }
        s.menu_open = true;
        Some((s.hwnd, s.scale))
    }).flatten() else {
        return 0;
    };
    let (sx, sy) = screen_point(hwnd, x, y, scale);
    let id = menu::pick(hwnd, sx, sy, items, up);
    with(|s| s.menu_open = false);
    data::apply_later(hwnd);
    id
}

fn power_menu() {
    let Some((st, p)) = with(|s| (s.s, s.geometry.power())) else { return };
    let id = popup(p.x, p.y - 4.0, &[(10, st.sleep), (11, st.shutdown), (12, st.restart)], true);
    let action = match id {
        10 => Power::Sleep,
        11 => Power::Shutdown,
        12 => Power::Restart,
        _ => return,
    };
    hide(false, "power");
    power::run(action);
}

fn user_menu() {
    let Some((st, u)) = with(|s| (s.s, s.geometry.user())) else { return };
    let id = popup(u.x, u.y - 4.0, &[(20, st.lock), (21, st.sign_out)], true);
    let action = match id {
        20 => Power::Lock,
        21 => Power::SignOut,
        _ => return,
    };
    hide(false, "session");
    power::run(action);
}

fn context(x: f32, y: f32) {
    if let Some(hit) = with(|s| s.hit(x, y)) {
        context_on(hit, x, y);
    }
}

fn context_on(hit: Hit, x: f32, y: f32) {
    if let Hit::Rec(i) = hit {
        if let Some((file, label)) = with(|s| match &s.recs.get(i)?.kind {
            RecKind::File(file) => Some((file.clone(), s.s.remove_from_list)),
            RecKind::App(_) => None,
        }).flatten()
            && popup(x, y, &[(31, label)], false) == 31
        {
            data::dismiss(file);
        }
        return;
    }
    if let Hit::Row(i) = hit {
        if with(|s| s.view == View::Search) == Some(true) {
            search::context(i, x, y);
            return;
        }
    }
    app_menu::show(hit, x, y);
}

fn space_activates() -> bool {
    with(|s| focused_shortcut(s, Key::Space, false)).flatten().is_some()
}

fn focused_shortcut(s: &Start, key: Key, shift: bool) -> Option<Shortcut> {
    if !s.shown {
        return None;
    }
    shortcuts::shortcut(key, shift, s.focus, s.view == View::Search, s.search_focus)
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
    if field::key(vk) {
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
        match vk {
            v if v == VK_ESCAPE.0 && s.view == View::Letters => Act::Activate(Hit::Back),
            v if v == VK_ESCAPE.0 => Act::Hide,
            v if v == VK_TAB.0 => {
                s.tab(shift_down());
                Act::None
            }
            v if (v == VK_LEFT.0 || v == VK_RIGHT.0 || v == VK_UP.0 || v == VK_DOWN.0) && s.view != View::Search => {
                let (dx, dy) = match v {
                    _ if v == VK_LEFT.0 => (-1, 0),
                    _ if v == VK_RIGHT.0 => (1, 0),
                    _ if v == VK_UP.0 => (0, -1),
                    _ => (0, 1),
                };
                s.arrow(dx, dy);
                Act::None
            }
            v if v == VK_RETURN.0 && s.view == View::Search => Act::Search(match s.focus {
                Hit::Action(i) => i,
                _ => 0,
            }),
            v if (v == VK_DOWN.0 || v == VK_UP.0) && s.view == View::Search => {
                s.focus = Hit::None;
                s.move_selection(if v == VK_DOWN.0 { 1 } else { -1 });
                Act::None
            }
            v if v == VK_NEXT.0 && s.view == View::Main => {
                s.page = (s.page + 1).min(s.pages() - 1);
                s.dirty = true;
                Act::None
            }
            v if v == VK_PRIOR.0 && s.view == View::Main => {
                s.page = s.page.saturating_sub(1);
                s.dirty = true;
                Act::None
            }
            _ => Act::None,
        }
    });
    match act {
        Some(Act::Hide) => hide(true, "esc"),
        Some(Act::Search(i)) => search::run_action(i),
        Some(Act::SearchContext) => {
            if let Some((i, b)) = with(|s| s.found.sel.and_then(|i| s.result_box(i).map(|b| (i, b)))).flatten() {
                search::context(i, b.x + 40.0, b.y + b.h / 2.0);
            }
        }
        Some(Act::Activate(h)) => activate(h),
        Some(Act::Context(h)) => {
            if let Some(b) = with(|s| s.box_of(h)).flatten() {
                context_on(h, b.x + b.w / 2.0, b.y + b.h / 2.0);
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

fn wheel(delta: i16) {
    with(|s| {
        match s.view {
            View::Main if s.pages() > 1 => {
                s.page = if delta < 0 { (s.page + 1).min(s.pages() - 1) } else { s.page.saturating_sub(1) };
            }
            View::Main => return,
            _ => s.scroll = (s.scroll - delta as f32 / 120.0 * 2.0 * L::ROW_H).clamp(0.0, s.max_scroll()),
        }
        s.dirty = true;
        let _ = s.draw();
    });
}

fn hover(x: Option<(f32, f32)>) {
    with(|s| {
        let h = x.map_or(Hit::None, |(x, y)| s.hit(x, y));
        if h != s.hover {
            s.hover = h;
            s.dirty = true;
            let _ = s.draw();
        }
    });
}

unsafe extern "system" fn cmd_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == bus::MSG_COMMAND {
        // SAFETY: the time of the message being handled.
        let mt = unsafe { GetMessageTime() };
        match bus::decode(wp, lp) {
            Some((bus::Command::StartToggle, _)) => toggle(false, mt),
            Some((bus::Command::Search, _)) => toggle(true, mt),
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
            data::loaded(*unsafe { Box::from_raw(lp.0 as *mut data::Snapshot) });
            return LRESULT(0);
        }
        data::WM_APPLY_DATA => {
            data::apply();
            return LRESULT(0);
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            if msg == WM_SETTINGCHANGE {
                // Settings > Start "Show recommended files..." may have changed.
                let tracked = crate::recent::tracked();
                if with(|s| s.gate_files(tracked) && s.shown) == Some(true) {
                    redraw();
                }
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
            if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE && with(|s| s.shown && !s.menu_open) == Some(true) {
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
            hover(Some((x, y)));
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
            wheel(((wp.0 >> 16) & 0xFFFF) as u16 as i16);
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: default handling.
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}
