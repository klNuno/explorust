//! Hosts Windows' input switch control (`CInputSwitchControl`, InputSwitch.dll) as explorer's
//! taskbar does (`InputMethodConversionIndicator::Init` in windowsudk.shellcommon.dll): created
//! in-process, `Init` with the XAML desktop client kind, a callback and `RegisterHotkeys`. That
//! makes Win+Space and the language hotkeys switch the keyboard without explorer (the Win+Space
//! popup's windows need `input_switch_band`), and pushes each profile change: no polling, and no
//! shell hook message (HSHELL_LANGUAGE never comes on Windows 11). The control also serves the
//! shell view coordinator's input switcher view, so a click asks the coordinator for the flyout
//! as explorer does (`shell_view`), with the process's XAML application kept alive on this thread
//! (`xaml_app`); the control's own flyout is the fallback.
//! The control is undocumented; its vtables and the profile's layout were read from Microsoft's
//! public symbols for InputSwitch.dll and checked live on Windows 11 26300.
//!
//! The control lives on a thread of its own, an STA with a message loop. Its callbacks keep the
//! last state and post `msg` to the bar, which reads `InputSwitch::badge` (`crate::input_lang`).

use super::log;
use super::shell_view::{self, Point, ShellView};
use super::xaml_app;
use crate::input_lang::{self, Badge, Profile};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{E_NOINTERFACE, FreeLibrary, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, LoadStringW, MSG, PM_NOREMOVE, PeekMessageW, PostMessageW, PostThreadMessageW,
    TranslateMessage, WM_APP, WM_QUIT,
};
use windows_core::{GUID, HRESULT, Interface, PCWSTR, PWSTR, w};

const CLSID_INPUT_SWITCH: GUID = GUID::from_u128(0xB9BC2A50_43C3_41AA_A086_5DB14E184BAE);
const IID_INPUT_SWITCH_CONTROL: GUID = GUID::from_u128(0xB9BC2A50_43C3_41AA_A082_5DB14E184BAE);
const IID_INPUT_SWITCH_CALLBACK: GUID = GUID::from_u128(0xB9BC2A50_43C3_41AA_A083_5DB14E184BAE);
/// `Init`'s client kind, the one explorer's taskbar passes (`InputMethodConversionIndicator::Init`
/// in windowsudk.shellcommon.dll): the XAML desktop flyout, served to the shell view coordinator.
const CLIENT_EXPLORER: i32 = 7;
/// Thread message: toggle the flyout over the rect in `Shared::anchor`.
const SHOW: u32 = WM_APP + 1;
/// InputSwitch.dll's "%1!s! keyboard" and Taskbar.dll's indicator tooltip, in the user's language.
const KEYBOARD_STRING: u32 = 1028;
const TIP_STRING: u32 = 862;

#[link(name = "ole32")]
unsafe extern "system" {
    // The typed binding wants an interface type; the control's is a raw vtable here.
    fn CoCreateInstance(clsid: *const GUID, outer: *mut c_void, ctx: u32, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}
const CLSCTX_INPROC_SERVER: u32 = 1;

/// The control's profile (0x70 bytes); the strings are CoTaskMem.
#[repr(C)]
struct RawProfile {
    id: u32,
    _pad0: u32,
    abbrev: PWSTR,
    language: PWSTR,
    short: PWSTR,
    layout: PWSTR,
    /// Show the short name under the language.
    show_short: u32,
    _ime: u32,
    _ime_off: u32,
    _f34: u32,
    _f38: u32,
    _pad1: u32,
    locale: PWSTR,
    font: PWSTR,
    _scale: u64,
    _vertical: u32,
    _pad2: u32,
    icon_file: PWSTR,
    _icon_index: u32,
    _pad3: u32,
}

const _: () = assert!(size_of::<RawProfile>() == 0x70);

impl RawProfile {
    fn strings(&self) -> [PWSTR; 7] {
        [self.abbrev, self.language, self.short, self.layout, self.locale, self.font, self.icon_file]
    }

    /// SAFETY: the strings are null or valid NUL-terminated UTF-16.
    unsafe fn read(&self) -> Profile {
        let s = |p: PWSTR| if p.is_null() { String::new() } else { unsafe { p.to_string() }.unwrap_or_default() };
        let short = s(self.short);
        Profile {
            id: self.id,
            abbrev: s(self.abbrev),
            language: s(self.language),
            short: (self.show_short != 0 && !short.is_empty()).then_some(short),
            layout: s(self.layout),
        }
    }
}

#[repr(C)]
struct ControlVtbl {
    _query_interface: usize,
    _add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    init: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT,
    set_callback: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
    show_input_switch: unsafe extern "system" fn(*mut c_void, *const RECT) -> HRESULT,
    get_profile_count: unsafe extern "system" fn(*mut c_void, *mut u32, *mut i32) -> HRESULT,
    get_current_profile: unsafe extern "system" fn(*mut c_void, *mut RawProfile) -> HRESULT,
    register_hotkeys: unsafe extern "system" fn(*mut c_void) -> HRESULT,
}

#[repr(C)]
struct CallbackVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    on_update_profile: unsafe extern "system" fn(*mut c_void, *const RawProfile) -> HRESULT,
    on_update_tsf_floating_flags: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT,
    on_profile_count_change: unsafe extern "system" fn(*mut c_void, u32, i32) -> HRESULT,
    on_show_hide: unsafe extern "system" fn(*mut c_void, i32, i32, i32) -> HRESULT,
    on_ime_mode_item_update: unsafe extern "system" fn(*mut c_void, *const c_void) -> HRESULT,
    on_modality_selected: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT,
    on_context_flags_change: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT,
    on_touch_keyboard_manual_invoke: unsafe extern "system" fn(*mut c_void) -> HRESULT,
}

/// What the callbacks keep for the bar.
#[derive(Default)]
struct State {
    profile: Option<Profile>,
    count: u32,
    forced: bool,
    anchor: RECT,
}

struct Shared {
    state: Mutex<State>,
    bar: isize,
    msg: u32,
}

impl Shared {
    fn changed(&self) {
        // SAFETY: posts to the bar's window; a dead handle only fails the post.
        let _ = unsafe { PostMessageW(Some(HWND(self.bar as _)), self.msg, WPARAM(0), LPARAM(0)) };
    }
}

/// The callback object handed to the control: a vtable pointer first, a reference count.
#[repr(C)]
struct Callback {
    vtbl: *const CallbackVtbl,
    refs: AtomicU32,
    shared: Arc<Shared>,
}

static CALLBACK_VTBL: CallbackVtbl = CallbackVtbl {
    query_interface: cb_query_interface,
    add_ref: cb_add_ref,
    release: cb_release,
    on_update_profile: cb_update_profile,
    on_update_tsf_floating_flags: cb_flags,
    on_profile_count_change: cb_count,
    on_show_hide: cb_show_hide,
    on_ime_mode_item_update: cb_ime_mode,
    on_modality_selected: cb_modality,
    on_context_flags_change: cb_flags,
    on_touch_keyboard_manual_invoke: cb_touch,
};

unsafe extern "system" fn cb_query_interface(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: COM passes a valid IID and out pointer.
    unsafe {
        if *iid == IID_INPUT_SWITCH_CALLBACK || *iid == windows_core::IUnknown::IID {
            cb_add_ref(this);
            *out = this;
            HRESULT(0)
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn cb_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live Callback.
    unsafe { &*(this as *const Callback) }.refs.fetch_add(1, Ordering::AcqRel) + 1
}

unsafe extern "system" fn cb_release(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live Callback; the last reference frees the Box it came from.
    let left = unsafe { &*(this as *const Callback) }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        drop(unsafe { Box::from_raw(this as *mut Callback) });
    }
    left
}

fn shared_of(this: *mut c_void) -> Arc<Shared> {
    // SAFETY: the control calls back only through a reference it holds.
    unsafe { &*(this as *const Callback) }.shared.clone()
}

unsafe extern "system" fn cb_update_profile(this: *mut c_void, p: *const RawProfile) -> HRESULT {
    if p.is_null() {
        return HRESULT(0);
    }
    // SAFETY: the control's profile, valid for the call; the caller keeps its strings.
    let profile = unsafe { (*p).read() };
    let shared = shared_of(this);
    log::line(&format!("input switch: profile {:#x} {} {:?} [{}]", profile.id, profile.abbrev, profile.short, profile.layout));
    let changed = {
        let mut s = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let changed = s.profile.as_ref() != Some(&profile);
        s.profile = Some(profile);
        changed
    };
    if changed {
        shared.changed();
    }
    HRESULT(0)
}

unsafe extern "system" fn cb_count(this: *mut c_void, count: u32, forced: i32) -> HRESULT {
    let shared = shared_of(this);
    log::line(&format!("input switch: {count} profiles, forced {forced}"));
    {
        let mut s = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        s.count = count;
        s.forced = forced != 0;
    }
    shared.changed();
    HRESULT(0)
}

unsafe extern "system" fn cb_flags(_: *mut c_void, _: u32) -> HRESULT {
    HRESULT(0)
}

unsafe extern "system" fn cb_show_hide(_: *mut c_void, _: i32, _: i32, _: i32) -> HRESULT {
    HRESULT(0)
}

unsafe extern "system" fn cb_ime_mode(_: *mut c_void, _: *const c_void) -> HRESULT {
    HRESULT(0)
}

unsafe extern "system" fn cb_modality(_: *mut c_void, _: i32) -> HRESULT {
    HRESULT(0)
}

unsafe extern "system" fn cb_touch(_: *mut c_void) -> HRESULT {
    HRESULT(0)
}

/// Windows' own strings the badge's tooltip is built from.
#[derive(Default)]
struct Strings {
    keyboard: String,
    tip: String,
}

fn load_string(dll: PCWSTR, id: u32) -> String {
    // SAFETY: a system DLL mapped as resources only, read and released.
    unsafe {
        let Ok(module) = LoadLibraryExW(dll, None, LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE) else {
            return String::new();
        };
        let mut buf = [0u16; 512];
        let n = LoadStringW(Some(module.into()), id, PWSTR(buf.as_mut_ptr()), buf.len() as i32);
        let _ = FreeLibrary(module);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}

/// The bar's handle on the control's thread.
pub struct InputSwitch {
    thread: u32,
    shared: Arc<Shared>,
    strings: Strings,
}

impl InputSwitch {
    /// Starts the control's thread; `msg` is posted to `bar` after each change.
    pub fn start(bar: HWND, msg: u32) -> InputSwitch {
        let shared = Arc::new(Shared { state: Mutex::new(State::default()), bar: bar.0 as isize, msg });
        let (tx, rx) = std::sync::mpsc::channel();
        let s = shared.clone();
        let spawned = std::thread::Builder::new().name("input-switch".into()).spawn(move || host(s, tx));
        let thread = match spawned {
            Ok(_) => rx.recv().unwrap_or(0),
            Err(e) => {
                log::line(&format!("input switch: no thread: {e}"));
                0
            }
        };
        let strings = Strings {
            keyboard: load_string(w!("InputSwitch.dll"), KEYBOARD_STRING),
            tip: load_string(w!("Taskbar.dll"), TIP_STRING),
        };
        log::line(&format!("input switch: strings keyboard [{}] tip [{}]", strings.keyboard, strings.tip.replace('\n', "\\n")));
        InputSwitch { thread, shared, strings }
    }

    /// The badge to draw now, or None when Windows would show none.
    pub fn badge(&self) -> Option<Badge> {
        let s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        input_lang::badge(s.profile.as_ref()?, s.count, s.forced, &self.strings.keyboard, &self.strings.tip)
    }

    /// Opens Windows' input flyout above `anchor`, the badge's screen rect.
    pub fn show(&self, anchor: RECT) {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).anchor = anchor;
        // SAFETY: a message to the control's thread.
        let posted = unsafe { PostThreadMessageW(self.thread, SHOW, WPARAM(0), LPARAM(0)) };
        if let Err(e) = posted {
            log::line(&format!("input switch: flyout request not posted: {e}"));
        }
    }
}

impl Drop for InputSwitch {
    fn drop(&mut self) {
        // SAFETY: a message to the control's thread, which releases the control and ends.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

/// The control's thread: creates and wires it, then runs the messages its windows and hotkeys
/// need until WM_QUIT.
fn host(shared: Arc<Shared>, tx: std::sync::mpsc::Sender<u32>) {
    // SAFETY: this thread's message queue exists once PeekMessage returns.
    unsafe {
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let _ = tx.send(GetCurrentThreadId());
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            log::line("input switch: COM not initialized");
            return;
        }
        let control = create(&shared);
        let view = ShellView::new(shell_view::INPUT_SWITCHER);
        if let Err(e) = &view {
            log::line(&format!("input switch: no shell view coordinator: {e}"));
        }
        // Taken at the first click, held until the thread ends.
        let mut xaml = None;
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.hwnd.is_invalid() && msg.message == SHOW {
                if xaml.is_none() {
                    xaml = xaml_app::keep().inspect_err(|e| log::line(&format!("input switch: no XAML: {e}"))).ok();
                }
                let anchor = shared.state.lock().unwrap_or_else(|e| e.into_inner()).anchor;
                toggle(view.as_ref().ok(), control, &shared, anchor);
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Every COM and XAML object goes before the apartment: the view, the control, then XAML.
        drop(view);
        if let Some(c) = control {
            let _ = (vtbl(c).set_callback)(c, std::ptr::null_mut());
            (vtbl(c).release)(c);
        }
        drop(xaml);
        CoUninitialize();
    }
}

/// Toggles Windows' flyout for a click on the badge at `anchor`: through the coordinator, else
/// the control's own.
fn toggle(view: Option<&ShellView>, control: Option<*mut c_void>, shared: &Shared, anchor: RECT) {
    if let Some(view) = view {
        let point = Point { x: (anchor.left + anchor.right) as f32 / 2.0, y: anchor.top as f32 };
        match view.toggle(HWND(shared.bar as _), point) {
            Ok(done) => {
                log::line(&format!("input switch: flyout {done:?} at {point:?}"));
                return;
            }
            Err(e) => log::line(&format!("input switch: shell view toggle failed: {e}")),
        }
    }
    if let Some(c) = control {
        // SAFETY: the live control on its own thread.
        let hr = unsafe { (vtbl(c).show_input_switch)(c, &anchor) };
        log::line(&format!("input switch: own flyout at {anchor:?}: {hr:?}"));
    }
}

/// SAFETY: `c` is a live control.
unsafe fn vtbl<'a>(c: *mut c_void) -> &'a ControlVtbl {
    unsafe { &**(c as *const *const ControlVtbl) }
}

/// Creates the control as explorer does and reads the first state; None when Windows has none.
unsafe fn create(shared: &Arc<Shared>) -> Option<*mut c_void> {
    // SAFETY: COM calls on this STA with the control's documented-by-symbols vtable.
    unsafe {
        let mut c: *mut c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(&CLSID_INPUT_SWITCH, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_INPUT_SWITCH_CONTROL, &mut c);
        if hr.is_err() || c.is_null() {
            log::line(&format!("input switch: not created: {hr:?}"));
            return None;
        }
        super::input_switch_band::install();
        let v = vtbl(c);
        let init = (v.init)(c, CLIENT_EXPLORER);
        let cb = Box::into_raw(Box::new(Callback { vtbl: &CALLBACK_VTBL, refs: AtomicU32::new(1), shared: shared.clone() }));
        let set = (v.set_callback)(c, cb as *mut c_void);
        // The control keeps its own reference.
        cb_release(cb as *mut c_void);
        let (mut count, mut forced) = (0u32, 0i32);
        let counted = (v.get_profile_count)(c, &mut count, &mut forced);
        let mut raw: RawProfile = std::mem::zeroed();
        let current = (v.get_current_profile)(c, &mut raw);
        let profile = current.is_ok().then(|| raw.read());
        for p in raw.strings() {
            if !p.is_null() {
                CoTaskMemFree(Some(p.0 as *const c_void));
            }
        }
        let hotkeys = (v.register_hotkeys)(c);
        log::line(&format!(
            "input switch: init {init:?}, callback {set:?}, {count} profiles ({counted:?}), current {:?} ({current:?}), hotkeys {hotkeys:?}",
            profile.as_ref().map(|p| (p.id, p.abbrev.as_str(), p.short.as_deref()))
        ));
        {
            // A failed read keeps what the callback may already have delivered.
            let mut s = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if counted.is_ok() {
                s.count = count;
                s.forced = forced != 0;
            }
            if profile.is_some() {
                s.profile = profile;
            }
        }
        shared.changed();
        Some(c)
    }
}
