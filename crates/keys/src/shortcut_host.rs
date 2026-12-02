//! Registers the shortcut keys of the Desktop and Start Menu shortcuts (see `shortcut_keys`) and
//! launches a shortcut on its key, as Explorer does. It runs in explorust itself, never in the UI
//! access helper: what a shortcut starts gets explorust's plain token, like the other shell
//! actions. One thread: RegisterHotKey on its queue, change notifications on the four folders,
//! a debounced rescan.

use crate::shortcut_keys::{Debounce, describe, is_shortcut, plan};
use std::path::{Path, PathBuf};
use std::time::Instant;
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::INFINITE as WAIT_FOREVER;
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindFirstChangeNotificationW,
    FindNextChangeNotification,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonStartMenu, FOLDERID_Desktop, FOLDERID_PublicDesktop, FOLDERID_StartMenu, IShellLinkW, KF_FLAG_DEFAULT,
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHGetKnownFolderPath, ShellExecuteExW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, SW_SHOWNORMAL,
    WM_HOTKEY,
};
use windows::core::{GUID, HSTRING, Interface, PCWSTR};

/// First id handed to RegisterHotKey; the guard and the other parts use none in this range.
const FIRST_ID: i32 = 0x5300;

/// Starts the thread. `log` writes one line to the shell's log.
pub fn spawn(log: fn(&str)) {
    let spawned = std::thread::Builder::new().name("shortcut-keys".into()).spawn(move || run(log));
    if let Err(e) = spawned {
        log(&format!("shortcut keys: thread: {e}"));
    }
}

/// Explorer's order: user Desktop, public Desktop, user Start Menu, common Start Menu. The
/// Desktop is read at its top level only, the Start Menu recursively.
fn roots() -> Vec<(PathBuf, bool)> {
    let ids: [(&GUID, bool); 4] =
        [(&FOLDERID_Desktop, false), (&FOLDERID_PublicDesktop, false), (&FOLDERID_StartMenu, true), (&FOLDERID_CommonStartMenu, true)];
    ids.iter().filter_map(|(id, deep)| known_folder(id).map(|p| (p, *deep))).collect()
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the returned string is copied, then freed with CoTaskMemFree.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

fn run(log: fn(&str)) {
    // SAFETY: COM for IShellLink and ShellExecuteEx on this thread.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let roots = roots();
    let watches: Vec<HANDLE> = roots
        .iter()
        .filter_map(|(dir, deep)| {
            let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
            // SAFETY: a change handle this thread keeps for its life.
            unsafe { FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), *deep, filter) }
                .inspect_err(|e| log(&format!("shortcut keys: no change watch on {}: {e}", dir.display())))
                .ok()
        })
        .collect();
    let mut keys = register(&roots, &[], log);
    let mut debounce = Debounce::default();
    loop {
        let timeout = debounce.wait(Instant::now()).map_or(WAIT_FOREVER, |d| d.as_millis() as u32);
        // SAFETY: valid change handles; the thread's queue is pumped below.
        let r = unsafe { MsgWaitForMultipleObjects(Some(&watches), false, timeout, QS_ALLINPUT) };
        let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        if i < watches.len() {
            // SAFETY: re-arms the change handle that fired.
            let _ = unsafe { FindNextChangeNotification(watches[i]) };
            debounce.changed(Instant::now());
        } else if i == watches.len() {
            pump(&keys, log);
        } else if r != WAIT_TIMEOUT {
            log(&format!("shortcut keys: wait failed ({:#x}), stopping", r.0));
            return;
        }
        if debounce.due(Instant::now()) {
            keys = register(&roots, &keys, log);
        }
    }
}

fn pump(keys: &[PathBuf], log: fn(&str)) {
    let mut msg = MSG::default();
    // SAFETY: drains this thread's queue.
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        if msg.hwnd.is_invalid() && msg.message == WM_HOTKEY {
            let id = msg.wParam.0 as i32 - FIRST_ID;
            if let Some(lnk) = usize::try_from(id).ok().and_then(|i| keys.get(i)) {
                launch(lnk, log);
            }
            continue;
        }
        // SAFETY: plain dispatch of a message of this thread.
        unsafe { DispatchMessageW(&msg) };
    }
}

/// Drops the previous keys and registers the current ones. Returns the shortcut of each id.
fn register(roots: &[(PathBuf, bool)], previous: &[PathBuf], log: fn(&str)) -> Vec<PathBuf> {
    for i in 0..previous.len() {
        // SAFETY: thread hotkeys registered by this thread.
        let _ = unsafe { UnregisterHotKey(None, FIRST_ID + i as i32) };
    }
    let mut found = Vec::new();
    for (dir, deep) in roots {
        scan(dir, *deep, &mut found);
    }
    let plan = plan(&found);
    for (skipped, holder) in &plan.clashes {
        log(&format!("shortcut keys: {skipped} skipped, its key belongs to {holder}"));
    }
    let mut keys = Vec::new();
    for (chord, lnk) in plan.keys {
        let id = FIRST_ID + keys.len() as i32;
        let mods = HOT_KEY_MODIFIERS(chord.mods) | MOD_NOREPEAT;
        // SAFETY: a thread hotkey (no window) owned by this thread.
        match unsafe { RegisterHotKey(None, id, mods, chord.vk) } {
            Ok(()) => {
                log(&format!("shortcut keys: {} for {lnk}", describe(chord)));
                keys.push(PathBuf::from(lnk));
            }
            Err(e) => log(&format!("shortcut keys: {} for {lnk} is taken: {e}", describe(chord))),
        }
    }
    log(&format!("shortcut keys: {} registered", keys.len()));
    keys
}

/// Appends every shortcut with its hotkey word, files sorted by name within a folder.
fn scan(dir: &Path, deep: bool, found: &mut Vec<(String, u16)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    let mut subdirs = Vec::new();
    for e in entries {
        let path = e.path();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            subdirs.push(path);
        } else if is_shortcut(&e.file_name().to_string_lossy()) {
            let hotkey = hotkey(&path).unwrap_or(0);
            if hotkey != 0 {
                found.push((path.to_string_lossy().into_owned(), hotkey));
            }
        }
    }
    if deep {
        for sub in subdirs {
            scan(&sub, true, found);
        }
    }
}

fn hotkey(lnk: &Path) -> windows::core::Result<u16> {
    // SAFETY: an in-process ShellLink object loaded read-only on this STA.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ)?;
        link.GetHotkey()
    }
}

/// Opens the shortcut itself, so the shell applies its target, arguments, working folder and
/// show command, as Explorer's own launch does.
fn launch(lnk: &Path, log: fn(&str)) {
    let file = HSTRING::from(lnk.as_os_str());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the string outlives the call.
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) => log(&format!("shortcut keys: launched {}", lnk.display())),
        Err(e) => log(&format!("shortcut keys: {} did not start: {e}", lnk.display())),
    }
}
