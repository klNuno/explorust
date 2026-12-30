//! The window in use: where its caret is, giving it the foreground back, typing in it, and the keys
//! the panel gets while that window stays in front.

use crate::place::Rect;
use bus::LentKey;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The text caret of the focused control of `window`, in screen pixels. None for the many apps
/// that draw their own and tell Windows nothing.
pub fn caret(window: HWND) -> Option<Rect> {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: queries into sized locals.
    unsafe {
        let thread = GetWindowThreadProcessId(window, None);
        GetGUIThreadInfo(thread, &mut info).ok()?;
        let r = info.rcCaret;
        if info.hwndCaret.is_invalid() || r.bottom <= r.top {
            return None;
        }
        let (mut a, mut b) = (POINT { x: r.left, y: r.top }, POINT { x: r.right, y: r.bottom });
        if !ClientToScreen(info.hwndCaret, &mut a).as_bool() || !ClientToScreen(info.hwndCaret, &mut b).as_bool() {
            return None;
        }
        Some(Rect { left: a.x, top: a.y, right: b.x, bottom: b.y })
    }
}

pub fn pointer() -> Rect {
    let mut p = POINT::default();
    // SAFETY: writes a local.
    let _ = unsafe { GetCursorPos(&mut p) };
    Rect { left: p.x, top: p.y, right: p.x, bottom: p.y }
}

/// Takes the foreground for the panel, as Start does: an empty mouse input lifts the foreground
/// lock, the attach covers the rest.
pub fn take_foreground(h: HWND) -> bool {
    // SAFETY: plain window manager calls on our own window.
    unsafe {
        let input = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
        SendInput(&[input], size_of::<INPUT>() as i32);
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h {
            return true;
        }
        let fg = GetForegroundWindow();
        if !fg.is_invalid() && !IsHungAppWindow(fg).as_bool() {
            let (other, me) = (GetWindowThreadProcessId(fg, None), GetCurrentThreadId());
            if other != 0 && other != me {
                let _ = AttachThreadInput(me, other, true);
                let _ = SetForegroundWindow(h);
                let _ = SetFocus(Some(h));
                let _ = AttachThreadInput(me, other, false);
            }
        }
        GetForegroundWindow() == h
    }
}

/// Gives the foreground back to `window`, or to the desktop when that one is gone, hidden or
/// minimized: the panel, out of sight, would keep the keys. The keys host does it for a window
/// above our integrity level. True when it was asked for `window` itself. On a thread of its own:
/// the call can block as long as the window's own thread does.
pub fn restore(window: HWND) -> bool {
    let to = bus::or_desktop(window);
    let (kept, to) = (!window.is_invalid() && to == window, to.0 as isize);
    let asked = std::thread::Builder::new().name("panels-restore".into()).spawn(move || {
        let to = HWND(to as _);
        // SAFETY: a call on a window that may be gone (then it fails).
        if bus::above_me(to) || !unsafe { SetForegroundWindow(to) }.as_bool() {
            bus::post(bus::Command::Activate, to.0 as isize);
        }
    });
    kept && asked.is_ok()
}

/// `restore`, then waits until `window` is in front, 400 ms at most.
pub fn give_back(window: HWND) -> bool {
    let start = Instant::now();
    // SAFETY: a query.
    let front = || unsafe { GetForegroundWindow() } == window;
    if !front() && !restore(window) {
        return false;
    }
    while !front() {
        if start.elapsed() > Duration::from_millis(400) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    true
}

/// Holds back what the user types from now, or sends it on: while the foreground goes from the
/// panel to the app before it, nobody would get it.
pub fn hold(on: bool) {
    bus::post(bus::Command::HoldKeys, isize::from(on));
}

/// Gets the keys the user types without the foreground, or no more. `bus::MSG_LENT_KEY` brings
/// them.
pub fn lend(panel: Option<HWND>) {
    bus::post(bus::Command::LendKeys, panel.map_or(0, |h| h.0 as isize));
}

/// The mouse buttons: whether one is down, and whether one is or went down since the last call.
pub fn buttons() -> (bool, bool) {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].into_iter().fold((false, false), |(down, pressed), vk| {
        // SAFETY: reads the state of a button.
        let state = unsafe { GetAsyncKeyState(vk.0 as i32) };
        (down || state < 0, pressed || state != 0)
    })
}

/// Whether the pointer is over `window`.
pub fn over(window: HWND) -> bool {
    let mut r = RECT::default();
    // SAFETY: writes a local.
    let known = unsafe { GetWindowRect(window, &mut r) }.is_ok();
    let p = pointer();
    known && (r.left..r.right).contains(&p.left) && (r.top..r.bottom).contains(&p.top)
}

/// The UTF-16 units a key types in the window in front, whose keyboard layout can be its own. None
/// for a dead key, which changes the next one.
pub fn characters(key: LentKey) -> Vec<u16> {
    let mut state = [0u8; 256];
    for (vk, on) in [(VK_SHIFT, key.shift), (VK_CONTROL, key.ctrl), (VK_MENU, key.alt)] {
        state[usize::from(vk.0)] = if on { 0x80 } else { 0 };
    }
    let mut units = [0u16; 8];
    // SAFETY: queries into sized locals.
    let n = unsafe {
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let focus = GetGUIThreadInfo(0, &mut info).ok().map_or(HWND::default(), |()| info.hwndFocus);
        let window = if focus.is_invalid() { GetForegroundWindow() } else { focus };
        let layout = GetKeyboardLayout(GetWindowThreadProcessId(window, None));
        ToUnicodeEx(key.vk.into(), key.scan.into(), &state, &mut units, 0, Some(layout))
    };
    units[..usize::try_from(n).unwrap_or(0).min(units.len())].to_vec()
}

/// Marks the keys we send: the hook of explorust-keys.exe lets them pass
/// (`keys::chords::OWN_INPUT`).
const OWN_INPUT: usize = 0x6578_706C;

fn key(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: OWN_INPUT } } }
}

/// The releases of the modifiers held now, so that they do not change what is typed.
fn release_modifiers() -> Vec<INPUT> {
    [VK_LSHIFT, VK_RSHIFT, VK_LCONTROL, VK_RCONTROL, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN]
        .into_iter()
        // SAFETY: reads the state of a key.
        .filter(|vk| unsafe { GetAsyncKeyState(vk.0 as i32) } < 0)
        .map(|vk| key(vk, 0, KEYEVENTF_KEYUP))
        .collect()
}

pub fn send(keys: &[INPUT]) -> bool {
    // SAFETY: a slice of initialised inputs.
    unsafe { SendInput(keys, size_of::<INPUT>() as i32) == keys.len() as u32 }
}

/// Types a lent key in the window in front, down and up: its own release is lost.
pub fn again(k: LentKey) -> bool {
    if k.vk == VK_PACKET.0 {
        return send(&unit(k.scan));
    }
    let extended = if k.extended { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
    send(&[extended, extended | KEYEVENTF_KEYUP].map(|flags| key(VIRTUAL_KEY(k.vk), k.scan, flags)))
}

/// The key of a `WM_KEYDOWN` or `WM_KEYUP` the panel got, to send it on.
pub fn read(vk: VIRTUAL_KEY, lparam: LPARAM, up: bool) -> INPUT {
    let extended = if lparam.0 & (1 << 24) != 0 { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
    key(vk, (lparam.0 >> 16) as u16 & 0xFF, if up { extended | KEYEVENTF_KEYUP } else { extended })
}

/// A character a program typed, which has no key.
pub fn unit(unit: u16) -> [INPUT; 2] {
    [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP].map(|flags| key(VIRTUAL_KEY(0), unit, flags))
}

/// Types `text` in the foreground window, whatever the keyboard layout.
pub fn type_text(text: &str) -> bool {
    let mut keys = release_modifiers();
    keys.extend(text.encode_utf16().flat_map(unit));
    send(&keys)
}

/// Ctrl+V.
pub fn paste() -> bool {
    let mut keys = release_modifiers();
    // SAFETY: a lookup in the current layout.
    let scan = |vk: VIRTUAL_KEY| unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    let none = KEYBD_EVENT_FLAGS(0);
    let (ctrl, v) = (VK_LCONTROL, VK_V);
    keys.extend([key(ctrl, scan(ctrl), none), key(v, scan(v), none), key(v, scan(v), KEYEVENTF_KEYUP), key(ctrl, scan(ctrl), KEYEVENTF_KEYUP)]);
    send(&keys)
}
