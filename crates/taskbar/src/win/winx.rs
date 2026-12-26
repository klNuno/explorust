//! The Win+X menu: shows `crate::winx`'s items above Start and runs the chosen one. Opens and
//! launches run on a short-lived STA thread; power actions are dry in the dev exe.

use super::menu::{self, Node};
use super::log;
use crate::winx::{self as X, Act, Entry};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::{
    EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT, EWX_SHUTDOWN, EXIT_WINDOWS_FLAGS, ExitWindowsEx, SHTDN_REASON_FLAG_PLANNED,
    SHTDN_REASON_MAJOR_OTHER, SHUTDOWN_REASON,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_core::{HSTRING, PCWSTR, w};

static DRY_POWER: AtomicBool = AtomicBool::new(false);

/// Power items only log the call they would make (the dev exe, so a test never powers g1 off).
pub fn set_dry_power(dry: bool) {
    DRY_POWER.store(dry, Relaxed);
}

/// Shows the menu with its bottom-left corner at screen (x, y); the bus command to post when the
/// item belongs to another part. `keyboard`: Win+X or the menu key asked for it.
pub fn show(owner: HWND, x: i32, y: i32, keyboard: bool) -> Option<bus::Command> {
    let fr = menu::french();
    let nodes: Vec<Node> = X::entries()
        .iter()
        .map(|e| match e {
            Entry::Item(i) => node(i, fr),
            Entry::Separator => Node::Separator,
            Entry::Power { en, fr: f } => Node::Sub(
                (if fr { *f } else { *en }).to_string(),
                X::POWER.iter().map(|i| node(i, fr)).collect(),
                '\u{E7E8}',
            ),
        })
        .collect();
    let id = if keyboard { menu::track_from_keyboard(owner, x, y, &nodes, false) } else { menu::track(owner, x, y, &nodes, false) };
    let item = X::by_id(id)?;
    log::line(&format!("win+x picked {id} {:?}", item.act));
    match item.act {
        Act::Search => Some(bus::Command::Search),
        Act::Files => Some(bus::Command::FilesOpen),
        Act::Desktop => Some(bus::Command::ShowDesktop),
        act => {
            let _ = std::thread::Builder::new().name("taskbar-winx".into()).spawn(move || run(act));
            None
        }
    }
}

fn node(item: &X::Item, french: bool) -> Node {
    let glyph = match item.act {
        Act::Open("ms-settings:appsfeatures") => '\u{ECAA}',
        Act::Open("ms-settings:powersleep") | Act::ShutDown => '\u{E7E8}',
        Act::Open("eventvwr.msc") => '\u{E9D9}',
        Act::Open("ms-settings:about") => '\u{E770}',
        Act::Open("devmgmt.msc") => '\u{E772}',
        Act::Open("ms-settings:network") => '\u{E968}',
        Act::Open("diskmgmt.msc") => '\u{EDA2}',
        Act::Open("compmgmt.msc") => '\u{E770}',
        Act::Open(_) => '\u{E713}',
        Act::Terminal { .. } => '\u{E756}',
        Act::Run => '\u{E768}',
        Act::TaskManager => '\u{E9D9}',
        Act::Search => '\u{E721}',
        Act::Files => '\u{E8B7}',
        Act::Desktop => '\u{E7F4}',
        Act::SignOut => '\u{E8AC}',
        Act::Sleep => '\u{E708}',
        Act::Restart => '\u{E72C}',
    };
    Node::Item(item.id, item.label(french).into(), glyph)
}

fn run(act: Act) {
    // SAFETY: COM for this short-lived thread, needed by ShellExecute.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let ok = match act {
        Act::Open(target) => open(target, None, None),
        Act::Terminal { admin } => {
            let verb = admin.then_some("runas");
            open(r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", verb, None)
                || open("powershell.exe", verb, None)
        }
        Act::Run => bus::post(bus::Command::ShellAction, bus::ShellAction::RunDialog as isize),
        Act::TaskManager => task_manager(),
        Act::SignOut | Act::Sleep | Act::ShutDown | Act::Restart => power(act),
        Act::Search | Act::Files | Act::Desktop => false,
    };
    log::line(&format!("win+x {act:?}: {}", if ok { "ok" } else { "failed" }));
    // SAFETY: matches the CoInitializeEx above.
    unsafe { CoUninitialize() };
}

/// Opens what the user clicked: the shell may ask first (SmartScreen, a security warning) or tell
/// why it cannot.
pub(super) fn open_asking(file: &str, args: Option<&str>, admin: bool) -> bool {
    execute(file, admin.then_some("runas"), args, 0)
}

/// Shows the property sheet of a file or folder.
pub(super) fn properties(file: &str) -> bool {
    execute(file, Some("properties"), None, SEE_MASK_INVOKEIDLIST)
}

/// Opens without a word when it fails, for a target that has a second choice.
fn open(file: &str, verb: Option<&str>, args: Option<&str>) -> bool {
    execute(file, verb, args, SEE_MASK_FLAG_NO_UI)
}

fn execute(file: &str, verb: Option<&str>, args: Option<&str>, mask: u32) -> bool {
    let f = HSTRING::from(file);
    let v = verb.map(HSTRING::from);
    let a = args.map(HSTRING::from);
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: mask,
        lpVerb: v.as_ref().map_or(w!("open"), |v| PCWSTR(v.as_ptr())),
        lpFile: PCWSTR(f.as_ptr()),
        lpParameters: a.as_ref().map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call.
    unsafe { ShellExecuteExW(&mut sei) }.is_ok()
}

/// Our task manager when it sits beside the running explorust.exe (first frame about 145 ms in g1),
/// else Windows' own. Ctrl+Shift+Esc stays on Windows' Task Manager.
fn task_manager() -> bool {
    let ours = std::env::current_exe().ok().map(|e| e.with_file_name("explorust-taskman.exe")).filter(|p| p.is_file());
    if let Some(p) = ours {
        let ok = open(&p.display().to_string(), None, None);
        log::line(&format!("win+x task manager {}: {}", p.display(), if ok { "ok" } else { "failed, taskmgr.exe" }));
        if ok {
            return true;
        }
    }
    open("taskmgr.exe", None, None)
}

fn power(act: Act) -> bool {
    let call = match act {
        Act::Sleep => "SetSuspendState(FALSE, FALSE, FALSE)",
        Act::ShutDown => "ExitWindowsEx(EWX_SHUTDOWN | EWX_POWEROFF) with SeShutdownPrivilege",
        Act::Restart => "ExitWindowsEx(EWX_REBOOT) with SeShutdownPrivilege",
        _ => "ExitWindowsEx(EWX_LOGOFF)",
    };
    if DRY_POWER.load(Relaxed) {
        log::line(&format!("power {act:?}: dry run, would call {call}"));
        return true;
    }
    let reason = SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_FLAG_PLANNED;
    // SAFETY: documented power and session calls.
    let r = unsafe {
        match act {
            Act::Sleep => SetSuspendState(false, false, false).then_some(()).ok_or_else(windows_core::Error::from_thread),
            Act::ShutDown => exit(EWX_SHUTDOWN | EWX_POWEROFF, reason),
            Act::Restart => exit(EWX_REBOOT, reason),
            _ => ExitWindowsEx(EWX_LOGOFF, Default::default()),
        }
    };
    r.is_ok()
}

unsafe fn exit(flags: EXIT_WINDOWS_FLAGS, reason: SHUTDOWN_REASON) -> windows_core::Result<()> {
    // SAFETY: enables SeShutdownPrivilege on our own token, then asks Windows to shut down.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token)?;
        let mut luid = LUID::default();
        LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut luid)?;
        let tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }] };
        let adjusted = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        let _ = CloseHandle(token);
        adjusted?;
        ExitWindowsEx(flags, reason)
    }
}
