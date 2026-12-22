//! Automates private UWP presentation on the shell STA.
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        Storage::{
            EnhancedStorage::PKEY_AppUserModel_ID, Packaging::Appx::GetApplicationUserModelId,
        },
        System::{
            Com::{
                CLSCTX_LOCAL_SERVER, CoCreateInstance, CoTaskMemFree, IServiceProvider,
                StructuredStorage::PropVariantToStringAlloc,
            },
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
        UI::{
            Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            WindowsAndMessaging::{
                EnumChildWindows, EnumWindows, GetClassNameW, GetParent, GetWindowThreadProcessId,
                IsIconic, IsWindow, IsWindowVisible,
            },
        },
    },
    core::{BOOL, GUID, HRESULT, IUnknown, Interface, PWSTR},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Window {
    hwnd: usize,
    pid: u32,
}

fn windows() -> Vec<(Window, bool)> {
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
        let mut name = [0u16; 128];
        // SAFETY: Windows validates the HWND and the output buffers are writable.
        let length = unsafe { GetClassNameW(hwnd, &mut name) }.max(0) as usize;
        let name = String::from_utf16_lossy(&name[..length]);
        if name == "ApplicationFrameWindow" || name == "Windows.UI.Core.CoreWindow" {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            // SAFETY: EnumWindows/EnumChildWindows invoke synchronously with this Vec.
            unsafe { &mut *(data.0 as *mut Vec<(Window, bool)>) }.push((
                Window {
                    hwnd: hwnd.0 as usize,
                    pid,
                },
                name == "ApplicationFrameWindow",
            ));
        }
        BOOL(1)
    }
    unsafe extern "system" fn top(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: Synchronous callbacks share the same valid output Vec.
        let _ = unsafe { visit(hwnd, data) };
        let _ = unsafe { EnumChildWindows(Some(hwnd), Some(visit), data) };
        BOOL(1)
    }
    let mut result = Vec::new();
    // SAFETY: The Vec outlives the synchronous enumeration.
    let _ = unsafe { EnumWindows(Some(top), LPARAM(&mut result as *mut _ as isize)) };
    result
}

pub(crate) fn core_window_for_pid(pid: u32) -> Option<usize> {
    windows()
        .into_iter()
        .find_map(|(window, is_frame)| (!is_frame && window.pid == pid).then_some(window.hwnd))
}

pub(crate) fn frame_window_for_app(app_id: &str) -> Option<(usize, u32)> {
    windows().into_iter().find_map(|(window, is_frame)| {
        (is_frame && frame_app_id(window.hwnd).as_deref() == Some(app_id))
            .then_some((window.hwnd, window.pid))
    })
}

pub(crate) fn frame_windows() -> Vec<(usize, u32, Option<String>)> {
    windows()
        .into_iter()
        .filter(|(_, is_frame)| *is_frame)
        .map(|(window, _)| (window.hwnd, window.pid, frame_app_id(window.hwnd)))
        .collect()
}

pub(crate) fn process_app_id(pid: u32) -> Option<String> {
    // SAFETY: Windows checks the requested process access and output buffer.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    let status = unsafe {
        GetApplicationUserModelId(process, &mut length, Some(PWSTR(buffer.as_mut_ptr())))
    };
    let _ = unsafe { CloseHandle(process) };
    if status.0 != 0 || length == 0 || length as usize > buffer.len() {
        return None;
    }
    Some(String::from_utf16_lossy(&buffer[..length as usize - 1]))
}

fn frame_app_id(hwnd: usize) -> Option<String> {
    // SAFETY: The property store owns its returned variant; conversion allocates
    // a COM task string, which is freed after copying it.
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(HWND(hwnd as *mut c_void)).ok()?;
        let value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        let result = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        result.filter(|s| !s.is_empty())
    }
}

pub(crate) fn uncloak(app_id: &str) -> windows::core::Result<()> {
    const SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
    const COLLECTION: GUID = GUID::from_u128(0x1841c6d7_4f9d_42c0_af41_8747538f10e5);
    type Lookup = unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> HRESULT;
    type Cloak = unsafe extern "system" fn(*mut c_void, u32, i32) -> HRESULT;
    // SAFETY: Runs on the initialized shell STA. These are the same private
    // interface slots verified and used by switch-view with the validated layout.
    unsafe {
        let shell: IServiceProvider = CoCreateInstance(&SHELL, None, CLSCTX_LOCAL_SERVER)?;
        let mut raw = std::ptr::null_mut();
        (shell.vtable().QueryService)(shell.as_raw(), &COLLECTION, &COLLECTION, &mut raw).ok()?;
        if raw.is_null() {
            return Err(windows::core::Error::from_hresult(HRESULT(
                0x80004003u32 as i32,
            )));
        }
        let collection = IUnknown::from_raw(raw);
        let lookup: Lookup = std::mem::transmute(
            collection
                .as_raw()
                .cast::<*const usize>()
                .read()
                .add(8)
                .read(),
        );
        let app_id: Vec<u16> = app_id.encode_utf16().chain(Some(0)).collect();
        raw = std::ptr::null_mut();
        lookup(collection.as_raw(), app_id.as_ptr(), &mut raw).ok()?;
        if raw.is_null() {
            return Err(windows::core::Error::from_hresult(HRESULT(
                0x80004003u32 as i32,
            )));
        }
        let view = IUnknown::from_raw(raw);
        let cloak: Cloak =
            std::mem::transmute(view.as_raw().cast::<*const usize>().read().add(12).read());
        cloak(view.as_raw(), 1, 0).ok()
    }
}

struct Pending {
    started: Instant,
    next_attempt: Instant,
    stable_since: Option<Instant>,
    core: Option<Window>,
    last_error: String,
    slow_reported: bool,
    /// What the app's windows were when only a change of them could still help.
    parked: Option<AppWindows>,
}

impl Pending {
    fn new(now: Instant) -> Self {
        Self {
            started: now,
            next_attempt: now,
            stable_since: None,
            core: None,
            last_error: String::new(),
            slow_reported: false,
            parked: None,
        }
    }

    fn observe(&mut self, now: Instant, ready: bool) -> bool {
        if !ready {
            self.stable_since = None;
            return false;
        }
        now.duration_since(*self.stable_since.get_or_insert(now)) >= Duration::from_secs(1)
    }

    fn retry(&mut self, now: Instant) {
        // Keep recovering slow apps, but stop scanning their host every 250 ms.
        self.next_attempt = now
            + if now.duration_since(self.started) >= Duration::from_secs(15) {
                Duration::from_secs(5)
            } else {
                Duration::from_millis(250)
            };
    }
}

#[derive(Clone)]
struct CoreWindow {
    window: Window,
    app_id: String,
    parent: Option<usize>,
}

/// Several frames share the app's identity, by which the private uncloak finds its view.
const AMBIGUOUS_VIEW: &str = "cannot uncloak an ambiguous application view";
/// Nothing says which of the app's views belongs to the frame.
const AMBIGUOUS_CORE: &str = "waiting for an unambiguous CoreWindow";

/// The frames and views of one app, each view with its parent.
#[derive(PartialEq, Eq)]
struct AppWindows {
    frames: Vec<Window>,
    cores: Vec<(Window, Option<usize>)>,
}

impl AppWindows {
    fn of(app_id: &str, frames: &[(Window, String)], cores: &[CoreWindow]) -> Self {
        let mut frames: Vec<_> = frames
            .iter()
            .filter(|(_, id)| id == app_id)
            .map(|(window, _)| *window)
            .collect();
        let mut cores: Vec<_> = cores
            .iter()
            .filter(|core| core.app_id == app_id)
            .map(|core| (core.window, core.parent))
            .collect();
        // Windows are enumerated in z order, which says nothing here.
        frames.sort_unstable_by_key(|window| window.hwnd);
        cores.sort_unstable_by_key(|(window, _)| window.hwnd);
        Self { frames, cores }
    }

    /// Whether an attempt that ended on `error` ends the same way until these windows change. The
    /// text input app keeps four cloaked frames of one identity for the whole session, and an app
    /// that ended can leave a frame without a view.
    fn settle(&self, error: &str) -> bool {
        self.frames.len() > 1 && error == AMBIGUOUS_VIEW
            || (self.frames.len() > 1 || self.cores.is_empty()) && error == AMBIGUOUS_CORE
    }
}

trait Presentation {
    fn wrapper(&mut self, frame: Window) -> Result<crate::wrapper_inspect::Wrapper, String>;
    fn present(
        &mut self,
        frame: Window,
        core: Window,
        app_id: &str,
        wrapper: &crate::wrapper_inspect::Wrapper,
        allow_uncloak: bool,
    ) -> Result<bool, String>;
}

struct NativePresentation;

thread_local! {
    static LAST_STATE: std::cell::RefCell<HashMap<usize, String>> = std::cell::RefCell::new(HashMap::new());
}

struct Readiness {
    associated: bool,
    wait_flags: u32,
    attached: bool,
    uncloaked: bool,
    visible: bool,
}

impl Readiness {
    fn ready(&self) -> bool {
        self.associated && self.wait_flags == 0 && self.attached && self.uncloaked && self.visible
    }
}

// Explicit ownership takes precedence over app identity. Never move a child
// from another frame, or replace a live wrapper client with a newer orphan.
fn select_core(
    frame: Window,
    app_id: &str,
    client: usize,
    remembered: Option<Window>,
    cores: &[CoreWindow],
) -> Result<Option<Window>, String> {
    let eligible = |core: &&CoreWindow| {
        core.app_id == app_id && (core.parent.is_none() || core.parent == Some(frame.hwnd))
    };
    if client != 0 {
        return cores
            .iter()
            .filter(eligible)
            .find(|core| core.window.hwnd == client)
            .map(|core| Some(core.window))
            .ok_or_else(|| "wrapper client is unavailable or belongs to another frame".into());
    }
    if let Some(core) = remembered {
        return cores
            .iter()
            .filter(eligible)
            .find(|candidate| candidate.window == core)
            .map(|core| Some(core.window))
            .ok_or_else(|| "pending client is unavailable or belongs to another frame".into());
    }
    let mut children = cores
        .iter()
        .filter(eligible)
        .filter(|core| core.parent == Some(frame.hwnd));
    let first = children.next().map(|core| core.window);
    if children.next().is_some() {
        return Err("multiple CoreWindows belong to frame".into());
    }
    Ok(first)
}

fn unique_core_for_app(
    app_id: &str,
    frames: &[(Window, String)],
    cores: &[(Window, String)],
    resolved_frames: &HashSet<Window>,
    preexisting_cores: &HashSet<Window>,
) -> Option<Window> {
    let mut matching_frames = frames
        .iter()
        .filter(|(window, id)| id == app_id && !resolved_frames.contains(window));
    matching_frames.next()?;
    if matching_frames.next().is_some() {
        return None;
    }
    // A newly created view wins over an orphan from an earlier shell session.
    // If activation reused an existing CoreWindow, accept it only when it is
    // the sole unparented candidate for this application.
    let mut new_cores = cores
        .iter()
        .filter(|(window, id)| id == app_id && !preexisting_cores.contains(window));
    if let Some((core, _)) = new_cores.next() {
        return new_cores.next().is_none().then_some(*core);
    }
    let mut old_cores = cores.iter().filter(|(_, id)| id == app_id);
    let core = old_cores.next()?.0;
    old_cores.next().is_none().then_some(core)
}

pub struct AutoPresent {
    preexisting_cores: HashSet<Window>,
    complete: HashSet<(Window, Window)>,
    pending: HashMap<Window, Pending>,
}

impl AutoPresent {
    pub fn new() -> Self {
        Self {
            preexisting_cores: windows()
                .iter()
                .filter(|(_, frame)| !frame)
                .map(|(window, _)| *window)
                .collect(),
            complete: HashSet::new(),
            pending: HashMap::new(),
        }
    }

    pub fn tick(&mut self) {
        let all = windows();
        let live: HashSet<_> = all.iter().map(|(w, _)| *w).collect();
        self.complete
            .retain(|(frame, core)| live.contains(frame) && live.contains(core));
        self.pending.retain(|frame, _| live.contains(frame));
        self.preexisting_cores.retain(|w| live.contains(w));
        let cores: Vec<_> = all
            .iter()
            .filter(|(_, frame)| !frame)
            .filter_map(|(w, _)| {
                process_app_id(w.pid).map(|app_id| CoreWindow {
                    window: *w,
                    app_id,
                    // SAFETY: Windows validates the enumerated HWND.
                    parent: unsafe { GetParent(HWND(w.hwnd as *mut c_void)) }
                        .ok()
                        .map(|p| p.0 as usize),
                })
            })
            .collect();
        let frames: Vec<_> = all
            .iter()
            .filter(|(_, frame)| *frame)
            .filter_map(|(w, _)| frame_app_id(w.hwnd).map(|id| (*w, id)))
            .collect();
        self.reconcile(Instant::now(), &frames, &cores, &mut NativePresentation);
    }

    fn reconcile(
        &mut self,
        now: Instant,
        frames: &[(Window, String)],
        cores: &[CoreWindow],
        platform: &mut impl Presentation,
    ) {
        let unparented: Vec<_> = cores
            .iter()
            .filter(|core| core.parent.is_none())
            .map(|core| (core.window, core.app_id.clone()))
            .collect();
        let resolved: HashSet<_> = frames
            .iter()
            .filter(|(frame, _)| {
                self.complete.iter().any(|(done, _)| done == frame)
                    || cores.iter().any(|core| core.parent == Some(frame.hwnd))
            })
            .map(|(frame, _)| *frame)
            .collect();
        for (frame, app_id) in frames {
            if self.complete.iter().any(|(done, _)| done == frame) {
                continue;
            }
            let pending = self
                .pending
                .entry(*frame)
                .or_insert_with(|| Pending::new(now));
            if let Some(parked) = &pending.parked {
                if *parked == AppWindows::of(app_id, frames, cores) {
                    continue;
                }
                *pending = Pending::new(now);
            }
            if now < pending.next_attempt {
                continue;
            }
            if pending
                .core
                .is_some_and(|core| !cores.iter().any(|candidate| candidate.window == core))
            {
                *pending = Pending::new(now);
            }
            let result = (|| {
                let wrapper = platform.wrapper(*frame)?;
                let explicit = select_core(*frame, app_id, wrapper.client, pending.core, cores)?;
                let core = explicit
                    .or_else(|| {
                        unique_core_for_app(
                            app_id,
                            frames,
                            &unparented,
                            &resolved,
                            &self.preexisting_cores,
                        )
                    })
                    .ok_or_else(|| AMBIGUOUS_CORE.to_string())?;
                if pending.core != Some(core) {
                    pending.core = Some(core);
                    pending.stable_since = None;
                }
                let allow_uncloak = frames.iter().filter(|(_, id)| id == app_id).count() == 1;
                platform.present(*frame, core, app_id, &wrapper, allow_uncloak)
            })();
            let ready = match result {
                Ok(ready) => {
                    pending.last_error.clear();
                    ready
                }
                Err(error) => {
                    if error != pending.last_error {
                        hlog!(
                            "phase=auto-present app={app_id:?} frame={:#x} core={:?} after_ms={} error={error}",
                            frame.hwnd,
                            pending.core.map(|core| core.hwnd),
                            now.duration_since(pending.started).as_millis()
                        );
                        pending.last_error = error;
                    }
                    false
                }
            };
            if pending.observe(now, ready) {
                let core = pending.core.expect("ready presentation has a matched core");
                hlog!(
                    "phase=auto-present result=ready app={app_id:?} frame={:#x} core={:#x} after_ms={}",
                    frame.hwnd,
                    core.hwnd,
                    now.duration_since(pending.started).as_millis()
                );
                self.complete.insert((*frame, core));
                self.pending.remove(frame);
            } else {
                if now.duration_since(pending.started) >= Duration::from_secs(15) {
                    let windows = AppWindows::of(app_id, frames, cores);
                    if windows.settle(&pending.last_error) {
                        pending.parked = Some(windows);
                    }
                    if !pending.slow_reported {
                        let next = if pending.parked.is_some() {
                            "left alone until its windows change"
                        } else {
                            "retrying every 5 s"
                        };
                        hlog!(
                            "phase=auto-present app={app_id:?} frame={:#x} result=slow after_ms=15000 last_error={}; {next}",
                            frame.hwnd,
                            pending.last_error
                        );
                        pending.slow_reported = true;
                    }
                }
                pending.retry(now);
            }
        }
    }
}

fn cloaked(window: Window) -> Result<bool, String> {
    let mut flags = 0u32;
    // SAFETY: DWM validates the HWND; flags is a writable DWORD-sized buffer.
    unsafe {
        DwmGetWindowAttribute(
            HWND(window.hwnd as *mut c_void),
            DWMWA_CLOAKED,
            (&mut flags as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    }
    .map_err(|error| format!("read cloak state: {error}"))?;
    Ok(flags != 0)
}

impl Presentation for NativePresentation {
    fn wrapper(&mut self, frame: Window) -> Result<crate::wrapper_inspect::Wrapper, String> {
        use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;
        let mut pid = 0;
        // SAFETY: Windows validates the shell HWND and writes the PID.
        unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid)) };
        if pid != std::process::id() {
            return Err("presentation controller is not owned by this process".into());
        }
        crate::wrapper_inspect::find_wrapper(frame.hwnd).map_err(|e| e.to_string())
    }

    fn present(
        &mut self,
        frame: Window,
        core: Window,
        app_id: &str,
        wrapper: &crate::wrapper_inspect::Wrapper,
        allow_uncloak: bool,
    ) -> Result<bool, String> {
        if wrapper.client != 0 && wrapper.client != core.hwnd {
            return Err("wrapper already owns a different CoreWindow".into());
        }
        let raw = (wrapper.interface - 0x20) as *mut c_void;
        // SAFETY: The finder verified a local wrapper; this runs on its shell
        // STA. Retain its COM reference across reentrant presentation calls.
        let _keep_alive = unsafe { IUnknown::from_raw_borrowed(&raw) }
            .ok_or("null wrapper")?
            .clone();
        let frame_hwnd = HWND(frame.hwnd as *mut c_void);
        let core_hwnd = HWND(core.hwnd as *mut c_void);
        // SAFETY: Windows validates these observed handles. Do not restore a
        // user-minimized frame while waiting for initialization to settle.
        if !unsafe { IsWindow(Some(core_hwnd)) }.as_bool()
            || unsafe { IsIconic(frame_hwnd) }.as_bool()
        {
            return Ok(false);
        }
        for window in [frame, core] {
            let mut pid = 0;
            // SAFETY: Windows validates the HWND and writes the current owner.
            unsafe { GetWindowThreadProcessId(HWND(window.hwnd as *mut c_void), Some(&mut pid)) };
            if pid != window.pid {
                return Err("window owner changed during presentation".into());
            }
        }
        // SAFETY: Recheck parenting immediately before callbacks; another
        // process can attach a CoreWindow after the enumeration snapshot.
        let parent = unsafe { GetParent(core_hwnd) }.ok();
        if parent.is_some_and(|parent| parent != frame_hwnd) {
            return Err("CoreWindow was attached to another frame".into());
        }
        let frame_cloaked = cloaked(frame)?;
        let core_cloaked = cloaked(core)?;
        let attached = parent == Some(frame_hwnd);
        let visible = unsafe { IsWindowVisible(frame_hwnd) }.as_bool()
            && unsafe { IsWindowVisible(core_hwnd) }.as_bool();
        // Observe before invoking callbacks: success must survive later message
        // pump turns, not just the synchronous clearing of a wait flag.
        let readiness = Readiness {
            associated: wrapper.client == core.hwnd,
            wait_flags: wrapper.wait_flags,
            attached,
            uncloaked: !frame_cloaked && !core_cloaked,
            visible,
        };
        if readiness.ready() {
            return Ok(true);
        }
        let state = format!(
            "app={app_id:?} frame={:#x} core={:#x} client={:#x} wait_flags={:#x} attached={attached} visible={visible} frame_cloaked={frame_cloaked} core_cloaked={core_cloaked}",
            frame.hwnd, core.hwnd, wrapper.client, wrapper.wait_flags
        );
        // Log a frame's state only when it changes, not on every 250 ms retry.
        LAST_STATE.with_borrow_mut(|last| {
            last.retain(|hwnd, _| unsafe { IsWindow(Some(HWND(*hwnd as *mut c_void))) }.as_bool());
            if last.get(&frame.hwnd) != Some(&state) {
                hlog!("phase=auto-present-state {state}");
                last.insert(frame.hwnd, state);
            }
        });
        if wrapper.client == 0 {
            crate::presentation_callbacks::probe_window_discovery(wrapper.interface, core.hwnd)?;
        }
        if wrapper.client == 0 || wrapper.wait_flags & 1 != 0 || !attached {
            crate::presentation_callbacks::probe_window_visibility(wrapper.interface, core.hwnd)?;
        }
        if wrapper.client == 0 || wrapper.wait_flags & 2 != 0 || !attached {
            crate::presentation_callbacks::probe_window_layout(wrapper.interface, core.hwnd)?;
        }
        if frame_cloaked || core_cloaked {
            // The verified private lookup is by AUMID. Do not uncloak another
            // view when multiple frames share that identity.
            if !allow_uncloak {
                return Err(AMBIGUOUS_VIEW.into());
            }
            uncloak(app_id).map_err(|e| format!("uncloak: {e}"))?;
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{Window, unique_core_for_app};

    fn window(hwnd: usize) -> Window {
        Window { hwnd, pid: 1 }
    }

    #[test]
    fn distinct_apps_can_each_match_one_core() {
        let frames = [
            (window(1), "Calculator".into()),
            (window(2), "Settings".into()),
        ];
        let cores = [
            (window(3), "Calculator".into()),
            (window(4), "Settings".into()),
        ];
        assert_eq!(
            unique_core_for_app(
                "Calculator",
                &frames,
                &cores,
                &HashSet::new(),
                &HashSet::new()
            ),
            Some(window(3))
        );
        assert_eq!(
            unique_core_for_app(
                "Settings",
                &frames,
                &cores,
                &HashSet::new(),
                &HashSet::new()
            ),
            Some(window(4))
        );
    }

    #[test]
    fn multiple_views_of_one_app_are_ambiguous() {
        let frames = [
            (window(1), "Calculator".into()),
            (window(2), "Calculator".into()),
        ];
        let cores = [(window(3), "Calculator".into())];
        assert_eq!(
            unique_core_for_app(
                "Calculator",
                &frames,
                &cores,
                &HashSet::new(),
                &HashSet::new()
            ),
            None
        );

        let frames = [(window(1), "Calculator".into())];
        let cores = [
            (window(3), "Calculator".into()),
            (window(4), "Calculator".into()),
        ];
        assert_eq!(
            unique_core_for_app(
                "Calculator",
                &frames,
                &cores,
                &HashSet::new(),
                &HashSet::new()
            ),
            None
        );
    }

    #[test]
    fn new_core_wins_over_old_orphan() {
        let frames = [(window(1), "Calculator".into())];
        let cores = [
            (window(2), "Calculator".into()),
            (window(3), "Calculator".into()),
        ];
        assert_eq!(
            unique_core_for_app(
                "Calculator",
                &frames,
                &cores,
                &HashSet::new(),
                &HashSet::from([window(2)])
            ),
            Some(window(3))
        );
    }

    #[test]
    fn one_reused_core_can_be_presented() {
        let frames = [(window(1), "Calculator".into())];
        let cores = [(window(2), "Calculator".into())];
        assert_eq!(
            unique_core_for_app(
                "Calculator",
                &frames,
                &cores,
                &HashSet::new(),
                &HashSet::from([window(2)])
            ),
            Some(window(2))
        );
    }

    #[test]
    fn multiple_old_orphans_remain_ambiguous() {
        let frames = [(window(1), "Calculator".into())];
        let cores = [
            (window(2), "Calculator".into()),
            (window(3), "Calculator".into()),
        ];
        assert_eq!(
            unique_core_for_app(
                "Calculator",
                &frames,
                &cores,
                &HashSet::new(),
                &HashSet::from([window(2), window(3)])
            ),
            None
        );
    }

    #[test]
    fn resolved_frame_does_not_block_new_frame() {
        let frames = [
            (window(1), "Calculator".into()),
            (window(2), "Calculator".into()),
        ];
        let cores = [(window(3), "Calculator".into())];
        assert_eq!(
            unique_core_for_app(
                "Calculator",
                &frames,
                &cores,
                &HashSet::from([window(1)]),
                &HashSet::new()
            ),
            Some(window(3))
        );
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use crate::wrapper_inspect::Wrapper;

    struct FakePresentation {
        client: usize,
        result: Result<bool, String>,
        attempts: Vec<Window>,
        /// Calls to `wrapper`, each a scan of this process's memory in the real one.
        scans: usize,
    }
    impl Presentation for FakePresentation {
        fn wrapper(&mut self, _: Window) -> Result<Wrapper, String> {
            self.scans += 1;
            Ok(Wrapper {
                interface: 0,
                client: self.client,
                wait_flags: 0,
            })
        }
        fn present(
            &mut self,
            _: Window,
            core: Window,
            _: &str,
            _: &Wrapper,
            _: bool,
        ) -> Result<bool, String> {
            self.attempts.push(core);
            self.result.clone()
        }
    }
    fn window(hwnd: usize) -> Window {
        Window { hwnd, pid: 10 }
    }
    fn core(hwnd: usize, parent: Option<usize>) -> CoreWindow {
        CoreWindow {
            window: window(hwnd),
            app_id: "app".into(),
            parent,
        }
    }
    fn host() -> AutoPresent {
        AutoPresent {
            preexisting_cores: HashSet::new(),
            complete: HashSet::new(),
            pending: HashMap::new(),
        }
    }
    fn platform() -> FakePresentation {
        FakePresentation {
            client: 0,
            result: Ok(false),
            attempts: Vec::new(),
            scans: 0,
        }
    }
    fn tick(
        host: &mut AutoPresent,
        now: Instant,
        cores: &[CoreWindow],
        platform: &mut FakePresentation,
    ) {
        host.reconcile(now, &[(window(1), "app".into())], cores, platform);
    }

    #[test]
    fn attached_core_retries_after_uncloak_failure_and_settles() {
        let now = Instant::now();
        let mut host = host();
        let mut platform = platform();
        platform.result = Err("uncloak failed".into());
        tick(&mut host, now, &[core(2, None)], &mut platform);
        platform.client = 2;
        platform.result = Ok(true);
        tick(
            &mut host,
            now + Duration::from_millis(250),
            &[core(2, Some(1))],
            &mut platform,
        );
        assert!(host.complete.is_empty());
        tick(
            &mut host,
            now + Duration::from_millis(1250),
            &[core(2, Some(1))],
            &mut platform,
        );
        assert!(host.complete.contains(&(window(1), window(2))));
        assert_eq!(platform.attempts, vec![window(2); 3]);
    }

    #[test]
    fn asynchronous_attachment_preserves_pending_pair() {
        let now = Instant::now();
        let mut host = host();
        let mut platform = platform();
        tick(&mut host, now, &[core(2, None)], &mut platform);
        tick(
            &mut host,
            now + Duration::from_millis(250),
            &[core(2, Some(1)), core(3, None)],
            &mut platform,
        );
        assert_eq!(platform.attempts, vec![window(2); 2]);
    }

    #[test]
    fn returning_layout_wait_resets_confirmation_period() {
        let now = Instant::now();
        let mut host = host();
        let mut platform = platform();
        platform.client = 2;
        for (millis, ready) in [(0, true), (250, false), (500, true), (1250, true)] {
            platform.result = Ok(ready);
            tick(
                &mut host,
                now + Duration::from_millis(millis),
                &[core(2, Some(1))],
                &mut platform,
            );
            assert!(host.complete.is_empty());
        }
        tick(
            &mut host,
            now + Duration::from_millis(1500),
            &[core(2, Some(1))],
            &mut platform,
        );
        assert!(host.complete.contains(&(window(1), window(2))));
    }

    #[test]
    fn slow_launch_recovers_after_fifteen_seconds_with_backoff() {
        let now = Instant::now();
        let mut host = host();
        let mut platform = platform();
        tick(&mut host, now, &[core(2, None)], &mut platform);
        tick(
            &mut host,
            now + Duration::from_secs(16),
            &[core(2, None)],
            &mut platform,
        );
        tick(
            &mut host,
            now + Duration::from_secs(17),
            &[core(2, None)],
            &mut platform,
        );
        assert_eq!(platform.attempts.len(), 2);
        platform.client = 2;
        platform.result = Ok(true);
        tick(
            &mut host,
            now + Duration::from_secs(21),
            &[core(2, Some(1))],
            &mut platform,
        );
        tick(
            &mut host,
            now + Duration::from_secs(26),
            &[core(2, Some(1))],
            &mut platform,
        );
        assert!(host.complete.contains(&(window(1), window(2))));
    }

    #[test]
    fn host_restart_reconciles_existing_frame_and_core() {
        let now = Instant::now();
        let mut host = host();
        host.preexisting_cores.insert(window(2));
        let mut platform = platform();
        tick(&mut host, now, &[core(2, Some(1))], &mut platform);
        assert_eq!(platform.attempts, vec![window(2)]);
    }

    #[test]
    fn wrapper_identity_wins_over_new_orphan() {
        assert_eq!(
            select_core(window(1), "app", 2, None, &[core(2, None), core(3, None)]).unwrap(),
            Some(window(2))
        );
    }

    #[test]
    fn another_frames_child_is_never_selected() {
        assert!(select_core(window(1), "app", 2, None, &[core(2, Some(3))]).is_err());
        assert!(select_core(window(1), "app", 0, Some(window(2)), &[core(2, Some(3))]).is_err());
    }

    #[test]
    fn completed_pairs_receive_no_more_presentation_calls() {
        let now = Instant::now();
        let mut host = host();
        host.complete.insert((window(1), window(2)));
        let mut platform = platform();
        tick(&mut host, now, &[core(2, Some(1))], &mut platform);
        assert!(platform.attempts.is_empty());
    }
    #[test]
    fn parenting_alone_does_not_establish_readiness() {
        let ready = || Readiness {
            associated: true,
            wait_flags: 0,
            attached: true,
            uncloaked: true,
            visible: true,
        };
        assert!(ready().ready());
        assert!(
            !Readiness {
                associated: false,
                ..ready()
            }
            .ready()
        );
        assert!(
            !Readiness {
                wait_flags: 1,
                ..ready()
            }
            .ready()
        );
        assert!(
            !Readiness {
                wait_flags: 2,
                ..ready()
            }
            .ready()
        );
        assert!(
            !Readiness {
                attached: false,
                ..ready()
            }
            .ready()
        );
        assert!(
            !Readiness {
                uncloaked: false,
                ..ready()
            }
            .ready()
        );
        assert!(
            !Readiness {
                visible: false,
                ..ready()
            }
            .ready()
        );
    }

    #[test]
    fn unattached_existing_core_can_be_recovered_after_restart() {
        let now = Instant::now();
        let mut host = host();
        host.preexisting_cores.insert(window(2));
        let mut platform = platform();
        tick(&mut host, now, &[core(2, None)], &mut platform);
        assert_eq!(platform.attempts, vec![window(2)]);
    }

    #[test]
    fn replacement_core_starts_a_new_confirmation_period() {
        let now = Instant::now();
        let mut host = host();
        let mut platform = platform();
        platform.result = Ok(true);
        tick(&mut host, now, &[core(2, None)], &mut platform);
        tick(
            &mut host,
            now + Duration::from_secs(1),
            &[core(3, None)],
            &mut platform,
        );
        assert!(host.complete.is_empty());
        assert_eq!(platform.attempts, vec![window(2), window(3)]);
        tick(
            &mut host,
            now + Duration::from_secs(2),
            &[core(3, None)],
            &mut platform,
        );
        assert!(host.complete.contains(&(window(1), window(3))));
    }

    /// Windows' text input app keeps several cloaked frames at all times; which one a view belongs
    /// to stays unknown, so nothing is ever presented.
    fn text_input() -> (Vec<(Window, String)>, Vec<CoreWindow>) {
        let frames = (1..=4).map(|hwnd| (window(hwnd), "app".to_string())).collect();
        (frames, (11..=14).map(|hwnd| core(hwnd, None)).collect())
    }

    fn run(
        host: &mut AutoPresent,
        start: Instant,
        seconds: std::ops::RangeInclusive<u64>,
        frames: &[(Window, String)],
        cores: &[CoreWindow],
        platform: &mut FakePresentation,
    ) {
        for quarter in seconds.start() * 4..=seconds.end() * 4 {
            host.reconcile(start + Duration::from_millis(quarter * 250), frames, cores, platform);
        }
    }

    #[test]
    fn views_that_stay_ambiguous_are_left_alone_after_the_slow_deadline() {
        let now = Instant::now();
        let (frames, cores) = text_input();
        let mut host = host();
        let mut platform = platform();
        run(&mut host, now, 0..=20, &frames, &cores, &mut platform);
        let settled = platform.scans;
        run(&mut host, now, 21..=3600, &frames, &cores, &mut platform);
        assert_eq!(platform.scans, settled);
    }

    #[test]
    fn a_frame_left_without_a_view_is_left_alone_until_the_app_comes_back() {
        let now = Instant::now();
        let frames = [(window(1), "app".to_string())];
        let mut host = host();
        let mut platform = platform();
        run(&mut host, now, 0..=20, &frames, &[], &mut platform);
        let settled = platform.scans;
        run(&mut host, now, 21..=3600, &frames, &[], &mut platform);
        assert_eq!(platform.scans, settled);
        platform.client = 2;
        platform.result = Ok(true);
        run(&mut host, now, 3601..=3603, &frames, &[core(2, Some(1))], &mut platform);
        assert!(host.complete.contains(&(window(1), window(2))));
    }

    #[test]
    fn a_parked_view_is_tried_again_once_its_windows_change() {
        let now = Instant::now();
        let (frames, mut cores) = text_input();
        let mut host = host();
        let mut platform = platform();
        run(&mut host, now, 0..=60, &frames, &cores, &mut platform);
        cores[0].parent = Some(1);
        platform.client = 11;
        platform.result = Ok(true);
        run(&mut host, now, 61..=63, &frames, &cores, &mut platform);
        assert!(host.complete.contains(&(window(1), window(11))));
    }

    #[test]
    fn a_parked_view_ignores_the_windows_of_other_apps() {
        let now = Instant::now();
        let (mut frames, mut cores) = text_input();
        let mut host = host();
        let mut platform = platform();
        run(&mut host, now, 0..=20, &frames, &cores, &mut platform);
        frames.push((window(5), "other".into()));
        host.complete.insert((window(5), window(15)));
        cores.push(CoreWindow { app_id: "other".into(), ..core(15, Some(5)) });
        let settled = platform.scans;
        run(&mut host, now, 21..=60, &frames, &cores, &mut platform);
        assert_eq!(platform.scans, settled);
    }

    #[test]
    fn the_last_frame_of_an_app_is_uncloaked_after_the_others_close() {
        let now = Instant::now();
        let mut frames = vec![(window(1), "app".to_string()), (window(3), "app".to_string())];
        let cores = [core(2, Some(1)), core(4, Some(3))];
        let mut host = host();
        host.complete.insert((window(1), window(2)));
        let mut platform = platform();
        platform.client = 4;
        platform.result = Err(AMBIGUOUS_VIEW.into());
        run(&mut host, now, 0..=60, &frames, &cores, &mut platform);
        frames.remove(0);
        platform.result = Ok(true);
        run(&mut host, now, 61..=63, &frames, &cores[1..], &mut platform);
        assert!(host.complete.contains(&(window(3), window(4))));
    }
}
