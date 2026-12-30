//! The hook itself. A chord is swallowed only when a part answers it, so Win+A (answered by
//! Windows' own quick settings host) and anything unowned pass through untouched. While Alt+Tab is
//! open, the arrows, Enter and Delete drive it as in Windows. Win+L and Ctrl+Alt+Del never reach a
//! hook.

use crate::chords::*;
use crate::lend::Held;
use crate::{hold, lend};
use bus::{Command, yielded};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use windows::Win32::Foundation::{CloseHandle, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    EVENT_MODIFY_STATE, GetCurrentThread, GetCurrentThreadId, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, SetEvent,
    SetThreadPriority, THREAD_PRIORITY_HIGHEST, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, MSG,
    PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN, WM_TIMER,
};
use windows::core::w;

static LOG: OnceLock<fn(&str)> = OnceLock::new();
static WIN: AtomicBool = AtomicBool::new(false);
/// Another key went down while Win was held, so releasing Win does not open Start.
static WIN_USED: AtomicBool = AtomicBool::new(false);
static SHIFT: AtomicBool = AtomicBool::new(false);
static CTRL: AtomicBool = AtomicBool::new(false);
/// Alt as the hook saw it: LLKHF_ALTDOWN is not set on a key pressed with Ctrl and Alt both held.
static ALT: AtomicBool = AtomicBool::new(false);
/// Win+comma shows the desktop until Win goes up.
static PEEKING: AtomicBool = AtomicBool::new(false);
/// The hook owns switcher navigation until Alt is released.
static SWITCHING: AtomicBool = AtomicBool::new(false);
/// Alt+Tab took a Tab, or a Win+Alt chord its key, since Alt went down: the app in front saw Alt down alone, so its Alt up is
/// masked or the app would show its menu or its key tips (Windows' own Alt+Tab leaves none).
static ALT_MASK: AtomicBool = AtomicBool::new(false);
/// A line `altmask` in `%LOCALAPPDATA%\explorust\parts-off.txt` leaves Alt up unmasked after
/// Alt+Tab (the before case of the key tips check).
static ALT_MASK_OFF: AtomicBool = AtomicBool::new(false);
/// The key whose down was swallowed, so its up is swallowed too.
static SWALLOWED: AtomicU32 = AtomicU32::new(0);
/// A part answered a chord (or the tap) since Win went down: Win up is masked.
static WIN_ANSWERED: AtomicBool = AtomicBool::new(false);
/// Win was tapped alone: Start is told once the masked Win up has gone through (see `regrant`).
static TAP_PENDING: AtomicBool = AtomicBool::new(false);
/// The hook thread, for the foreground grant made after the hook returns.
static THREAD: AtomicU32 = AtomicU32::new(0);
/// Thread message: grant the foreground again, now that the injected keys are processed.
const MSG_REGRANT: u32 = 0x8000 + 0x101;
/// Thread message: hold the keys back (wParam 1) or send them on (`crate::hold`).
const MSG_HOLD: u32 = 0x8000 + 0x102;
/// Thread message: give the keys to a window (wParam its HWND) or stop (`crate::lend`).
const MSG_LEND: u32 = 0x8000 + 0x103;

/// Unassigned virtual key, sent before a swallowed Win up so Windows never sees a bare Win tap.
const VK_MASK: u16 = 0xE8;

pub(crate) fn log_line(msg: &str) {
    log(msg);
}

fn log(msg: &str) {
    if let Some(f) = LOG.get() {
        f(msg);
    }
}

/// The hook's thread.
pub struct Hook(std::sync::mpsc::Receiver<()>);

impl Hook {
    /// Takes the hook out before the process ends, after the keys held back went on: one of them
    /// can be the release of a key that would stay down.
    pub fn end(self) {
        // SAFETY: ends the message loop of the hook thread.
        let _ = unsafe { PostThreadMessageW(THREAD.load(Relaxed), WM_QUIT, WPARAM(0), LPARAM(0)) };
        let _ = self.0.recv_timeout(std::time::Duration::from_millis(500));
    }
}

/// Installs the hook on a thread of its own, which then pumps messages for it, and the activation
/// pipe on another. Returns once the hook is in place, or the reason it is not.
/// `log` writes one line to the host's log.
pub fn spawn(log_line: fn(&str)) -> Result<Hook, String> {
    spawn_for_shell(std::process::id(), log_line)
}

/// Installs the hook in the external keys host for the shell that launched it.
pub fn spawn_for_shell(shell: u32, log_line: fn(&str)) -> Result<Hook, String> {
    let _ = LOG.set(log_line);
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    if std::fs::read_to_string(base.join("explorust").join("parts-off.txt")).is_ok_and(|s| s.lines().any(|l| l.trim() == "altmask")) {
        ALT_MASK_OFF.store(true, Relaxed);
        log("altmask: off (parts-off.txt), Alt up after Alt+Tab reaches the app");
    }
    if let Err(e) = crate::pipe::spawn(shell) {
        log(&e);
    }
    if let Err(e) = crate::activate::spawn_refusal_window() {
        log(&e);
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let (alive, ended) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("hotkeys".into())
        .spawn(move || {
            // Dropped when the thread ends (`Hook::end`).
            let _alive = alive;
            // WH_KEYBOARD_LL sits on every keystroke in every program; keep the pump above normal
            // background work so CPU load never adds typing latency or trips LowLevelHooksTimeout.
            // SAFETY: adjusts this thread's own priority.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
            // SAFETY: installs a hook on this thread, which then pumps messages for it.
            let hook = match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0) } {
                Ok(h) => h,
                Err(e) => {
                    let _ = tx.send(Err(format!("hook not installed: {e}")));
                    return;
                }
            };
            // SAFETY: plain query of this thread's id.
            THREAD.store(unsafe { GetCurrentThreadId() }, Relaxed);
            let _ = tx.send(Ok(()));
            let mut msg = MSG::default();
            // SAFETY: a plain message loop on this thread.
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                if msg.hwnd.is_invalid() && msg.message == MSG_REGRANT {
                    if TAP_PENDING.swap(false, Relaxed) {
                        hold::start();
                        if !post(Command::StartToggle, 0) {
                            hold::end();
                        }
                    } else {
                        grant();
                    }
                    continue;
                }
                if msg.hwnd.is_invalid() && msg.message == MSG_HOLD {
                    if msg.wParam.0 == 1 { hold::start() } else { hold::end() }
                    continue;
                }
                if msg.hwnd.is_invalid() && msg.message == MSG_LEND {
                    lend::to(msg.wParam.0 as isize);
                    continue;
                }
                if msg.hwnd.is_invalid() && msg.message == WM_TIMER && hold::over(msg.wParam.0) {
                    log("held keys: no end after a second");
                    hold::end();
                    continue;
                }
                unsafe { DispatchMessageW(&msg) };
            }
            // SAFETY: removes the hook installed by this thread before replaying held keys.
            let _ = unsafe { UnhookWindowsHookEx(hook) };
            hold::end();
        })
        .map_err(|e| format!("hook thread: {e}"))?;
    rx.recv().map_err(|_| "hook thread ended".to_string())??;
    Ok(Hook(ended))
}

unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_KEYBOARD_LL, lParam points to a KBDLLHOOKSTRUCT for this call.
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        if kb.dwExtraInfo == OWN_INPUT {
            if !down && matches!(kb.vkCode, VK_LWIN | VK_RWIN | VK_LALT | VK_RALT | VK_ALT) {
                // Input resets who may take the foreground, and a masked Win or Alt up is input:
                // grant it again once this event is through (the Run dialog, Start and the window
                // Alt+Tab picked often come later).
                // SAFETY: posts to the hook thread, which pumps messages.
                let _ = unsafe { PostThreadMessageW(THREAD.load(Relaxed), MSG_REGRANT, WPARAM(0), LPARAM(0)) };
            }
            // SAFETY: our own mask key and Win up go on untouched.
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }
        let held = Held { win: WIN.load(Relaxed), shift: SHIFT.load(Relaxed), ctrl: CTRL.load(Relaxed), alt: ALT.load(Relaxed) };
        if hold::take(kb) || lend::take(kb, down, held) {
            return LRESULT(1);
        }
        if let Some(r) = key(kb.vkCode, down, kb.flags.0 & LLKHF_ALTDOWN.0 != 0) {
            return r;
        }
    }
    // SAFETY: passes the event on, as every hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn swallow(vk: u32) -> LRESULT {
    SWALLOWED.store(vk, Relaxed);
    LRESULT(1)
}

/// Some(result) swallows the key.
fn key(vk: u32, down: bool, alt: bool) -> Option<LRESULT> {
    if !down && SWALLOWED.load(Relaxed) == vk {
        SWALLOWED.store(0, Relaxed);
        return Some(LRESULT(1));
    }
    match vk {
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => SHIFT.store(down, Relaxed),
        VK_CTRL | VK_LCTRL | VK_RCTRL => CTRL.store(down, Relaxed),
        VK_ALT | VK_LALT | VK_RALT => {
            ALT.store(down, Relaxed);
            if down {
                ALT_MASK.store(false, Relaxed);
            }
        }
        VK_LWIN | VK_RWIN => {
            if down {
                if !WIN.swap(true, Relaxed) {
                    WIN_USED.store(false, Relaxed);
                    WIN_ANSWERED.store(false, Relaxed);
                }
            } else {
                WIN.store(false, Relaxed);
                if PEEKING.swap(false, Relaxed) {
                    post(Command::DesktopPeek, 0);
                }
                let answered = if WIN_USED.swap(true, Relaxed) {
                    WIN_ANSWERED.swap(false, Relaxed)
                } else {
                    // Start is told after the mask keys, so their input does not undo its grant.
                    let start = bus::target(Command::StartToggle.owner()).is_some() && !yielded::wants(yielded::WIN_TAP);
                    TAP_PENDING.store(start, Relaxed);
                    start
                };
                // Windows opens its own Start or search when it sees Win go down and up alone,
                // which is what a swallowed chord leaves. When explorust answered, this Win up is
                // swallowed and sent again after an unassigned key, as AutoHotkey does.
                if answered && release_masked(vk, true) {
                    return Some(LRESULT(1));
                }
            }
            return None;
        }
        _ => {}
    }
    match vk {
        VK_ALT | VK_LALT | VK_RALT if !down => {
            // Sent first, so the commit's foreground grant comes after this input (see `hook`).
            let mask = ALT_MASK.swap(false, Relaxed) && release_masked(vk, vk == VK_RALT);
            if SWITCHING.swap(false, Relaxed) {
                post(Command::SwitcherAltUp, 0);
            }
            return mask.then_some(LRESULT(1));
        }
        _ => {}
    }
    if !down {
        if vk == VK_F12 {
            ESCAPE_HELD.store(0, Relaxed);
        }
        return None;
    }
    if is_escape(vk, CTRL.load(Relaxed), alt || ALT.load(Relaxed), SHIFT.load(Relaxed)) && escape() {
        return Some(swallow(vk));
    }
    let (ctrl, shift, alt_down) = (CTRL.load(Relaxed), SHIFT.load(Relaxed), alt || ALT.load(Relaxed));
    // A key held down repeats: these two would open and close, or ask again.
    let held = SWALLOWED.load(Relaxed) == vk;
    if !WIN.load(Relaxed) && opens_start(vk, ctrl, shift, alt_down) {
        if held {
            return Some(swallow(vk));
        }
        if !yielded::wants(yielded::WIN_CHORDS) {
            hold::start();
            if post(Command::StartToggle, 0) {
                return Some(swallow(vk));
            }
            hold::end();
        }
    }
    if WIN.load(Relaxed) {
        WIN_USED.store(true, Relaxed);
        let kind = yielded_chord(vk, ctrl, shift, alt_down);
        if kind != 0 && !held && yielded::wants(kind) {
            return None;
        }
        let (cmd, arg) = win_chord(vk, ctrl, shift, alt_down)?;
        let hold_start = !held && holds_for_start(cmd);
        if hold_start {
            hold::start();
        }
        let handled = held && cmd == Command::TaskbarNthAdmin || post(cmd, arg);
        if handled {
            WIN_ANSWERED.store(true, Relaxed);
            if cmd == Command::DesktopPeek {
                PEEKING.store(true, Relaxed);
            }
            if alt_down {
                ALT_MASK.store(!ALT_MASK_OFF.load(Relaxed), Relaxed);
            }
        } else {
            if hold_start {
                hold::end();
            }
            crate::activate::log_no_owner(cmd, vk);
        }
        return handled.then(|| swallow(vk));
    }
    if let Some(arg) = switcher_tab(vk, alt, ALT.load(Relaxed), CTRL.load(Relaxed), SHIFT.load(Relaxed))
        && (SWITCHING.load(Relaxed) || !yielded::wants(yielded::ALT_TAB))
        && post(Command::SwitcherNext, arg)
    {
        SWITCHING.store(true, Relaxed);
        ALT_MASK.store(!ALT_MASK_OFF.load(Relaxed), Relaxed);
        return Some(swallow(vk));
    }
    if !SWITCHING.load(Relaxed) {
        return None;
    }
    let (cmd, arg) = switcher_key(vk)?;
    if matches!(cmd, Command::SwitcherCancel | Command::SwitcherCommit) {
        SWITCHING.store(false, Relaxed);
    }
    post(cmd, arg);
    Some(swallow(vk))
}

/// See `left_to_guard`.
static ESCAPE_LEFT: AtomicU64 = AtomicU64::new(0);
static ESCAPE_HELD: AtomicU64 = AtomicU64::new(0);

/// True when this press may be the welcome's rehearsal, for the guard to tell.
fn rehearsal() -> bool {
    // SAFETY: opens, reads and closes an event the guard created; plain query of the clock.
    let (asked, now) = unsafe {
        let asked = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, w!(r"Local\explorust-practice")).is_ok_and(|h| {
            let set = WaitForSingleObject(h, 0) == WAIT_OBJECT_0;
            let _ = CloseHandle(h);
            set
        });
        (asked, GetTickCount64())
    };
    let asked = asked && !combination_free();
    let held = ESCAPE_HELD.load(Relaxed);
    let leave = left_to_guard(asked, ESCAPE_LEFT.load(Relaxed), held, now);
    if leave && held == 0 {
        ESCAPE_LEFT.store(now, Relaxed);
        log("Ctrl+Alt+Shift+F12: left to the guard, a rehearsal is asked for");
    }
    ESCAPE_HELD.store(if leave { now } else { 0 }, Relaxed);
    leave
}

/// Whether nobody has Ctrl+Alt+Shift+F12 as a hotkey: the thread of the guard that would tell a
/// rehearsal is then gone.
fn combination_free() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey};
    const ID: i32 = 1;
    // SAFETY: a hotkey of this thread, given back at once.
    unsafe {
        let free = RegisterHotKey(None, ID, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, VK_F12).is_ok();
        if free {
            let _ = UnregisterHotKey(None, ID);
        }
        free
    }
}

/// Sets the guard's fallback event (the guard then ends explorust and starts explorer). False when
/// no guard runs or for a rehearsal, so the key goes on to whoever else wants it.
fn escape() -> bool {
    if rehearsal() {
        return false;
    }
    // SAFETY: opens, sets and closes an event the guard created.
    let set = unsafe {
        match OpenEventW(EVENT_MODIFY_STATE, false, w!(r"Local\explorust-guard-fallback")) {
            Ok(h) => {
                let r = SetEvent(h);
                let _ = CloseHandle(h);
                r.map_err(|e| e.code())
            }
            Err(e) => Err(e.code()),
        }
    };
    crate::activate::log_escape(set.err());
    set.is_ok()
}

/// Sends the mask key down and up, then `key` up (Win, or Alt after Alt+Tab), marked as the
/// hook's own input. Win and right Alt are extended keys. False when Windows refused the input (a
/// hook without UI access under an elevated window): the real key up must then go through.
fn release_masked(released: u32, extended: bool) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
    };
    let key = |vk: u16, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: flags, dwExtraInfo: OWN_INPUT, ..Default::default() } },
    };
    let inputs = [
        key(VK_MASK, KEYBD_EVENT_FLAGS(0)),
        key(VK_MASK, KEYEVENTF_KEYUP),
        key(released as u16, if extended { KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY } else { KEYEVENTF_KEYUP }),
    ];
    // SAFETY: SendInput reads the three INPUTs from a live array.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        crate::activate::log_masked_not_sent(released, sent);
        return false;
    }
    true
}

/// Holds the keys back from now, or sends them on (`bus::Command::HoldKeys`).
pub(crate) fn hold_keys(on: bool) {
    // SAFETY: posts to the hook thread, which pumps messages.
    let _ = unsafe { PostThreadMessageW(THREAD.load(Relaxed), MSG_HOLD, WPARAM(usize::from(on)), LPARAM(0)) };
}

/// Gives the keys to `window`, or stops (`bus::Command::LendKeys`).
pub(crate) fn lend_keys(window: isize) {
    // SAFETY: posts to the hook thread, which pumps messages.
    let _ = unsafe { PostThreadMessageW(THREAD.load(Relaxed), MSG_LEND, WPARAM(window as usize), LPARAM(0)) };
}

/// Sends Win+A for the shell (`bus::Command::WinA`), marked as the hook's own input, so the hook
/// passes it on without touching its Win state (its Win up only queues a foreground grant). From
/// this UI-access process the keys reach Windows' quick settings host over an elevated window.
pub(crate) fn send_win_a() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
    };
    let inputs = WIN_A.map(|(vk, up)| {
        let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
        if vk == VK_LWIN {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk as u16), dwFlags: flags, dwExtraInfo: OWN_INPUT, ..Default::default() } },
        }
    });
    // SAFETY: SendInput reads the four INPUTs from a live array.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    log(&format!("Win+A for the shell: {sent} of 4 events sent"));
}

/// Posts a command, first letting its part take the foreground: the key went to the hook, not to
/// the part, so Windows would otherwise refuse the window the part brings up.
fn post(cmd: Command, arg: isize) -> bool {
    grant();
    bus::post(cmd, arg)
}

/// Lets any process take the foreground until the next input.
fn grant() {
    // SAFETY: plain call.
    if let Err(e) = unsafe { AllowSetForegroundWindow(ASFW_ANY) } {
        crate::activate::log_grant_err(e.code());
    }
}
