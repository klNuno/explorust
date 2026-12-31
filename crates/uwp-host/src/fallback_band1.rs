//! Build-specific redirection of the bands twinui.pcshell.dll creates its windows in: the immersive
//! fallback window goes to the desktop band, and so does any window user32 refuses in its own. Such
//! a refusal ends the process: the name shown on a virtual desktop switch (band 18, twinui
//! 10.0.26100.10248) fails fast in `XamlExplorerHostWindow` when its window is null.

use std::{
    ffi::c_void,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

use libloading::Library;

const CREATE_WINDOW_IN_BAND_IAT: &str = "__imp_CreateWindowInBand";
const CREATE_WINDOW_IN_BAND_DELAY_THUNK: &str = "__imp_load_CreateWindowInBand";
const IMMERSIVE_BACKGROUND_BAND: u32 = 12;
const DESKTOP_BAND: u32 = 1;
const ERROR_ACCESS_DENIED: u32 = 5;
const PAGE_READWRITE: u32 = 4;

type CreateWindowInBand = unsafe extern "system" fn(
    u32,
    *const u16,
    *const u16,
    u32,
    i32,
    i32,
    i32,
    i32,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    u32,
) -> *mut c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(code: u32);
    fn VirtualProtect(address: *mut c_void, size: usize, protection: u32, old: *mut u32) -> i32;
}

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static REDIRECTED: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn redirect_create_window_in_band(
    ex_style: u32,
    class: *const u16,
    name: *const u16,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: *mut c_void,
    menu: *mut c_void,
    instance: *mut c_void,
    parameter: *mut c_void,
    band: u32,
) -> *mut c_void {
    let original = ORIGINAL.load(Ordering::Acquire);
    // SAFETY: install() stores the validated user32 export before replacing
    // the IAT slot, so any call through this hook has a valid original target.
    let original: CreateWindowInBand = unsafe { std::mem::transmute(original) };
    let requested_band = if band == IMMERSIVE_BACKGROUND_BAND {
        REDIRECTED.fetch_add(1, Ordering::Relaxed);
        DESKTOP_BAND
    } else {
        band
    };
    // SAFETY: The signature matches user32!CreateWindowInBand. Only the band changes; all other
    // arguments pass through.
    let call = |band: u32| unsafe {
        original(ex_style, class, name, style, x, y, width, height, parent, menu, instance, parameter, band)
    };
    // SAFETY: an old refusal must not pass for one of this call.
    unsafe { SetLastError(0) };
    let hwnd = call(requested_band);
    if !hwnd.is_null() || requested_band <= DESKTOP_BAND {
        return hwnd;
    }
    // SAFETY: reads the error the failed call just set.
    let error = unsafe { GetLastError() };
    // Any other failure may come from the window's own procedure, which must not run twice.
    if error != ERROR_ACCESS_DENIED {
        hlog!("phase=twinui-window band={band} ex_style={ex_style:#x} hwnd=null last_error={error}");
        // SAFETY: hands the caller the error of its own call: logging may have changed it.
        unsafe { SetLastError(error) };
        return hwnd;
    }
    let retry = call(DESKTOP_BAND);
    // SAFETY: the error of the retry, kept for the caller: logging may change it.
    let retry_error = unsafe { GetLastError() };
    hlog!(
        "phase=twinui-window band={band} ex_style={ex_style:#x} at={x},{y} {width}x{height} denied, retry band={DESKTOP_BAND} hwnd={retry:?} last_error={retry_error}"
    );
    // SAFETY: see above.
    unsafe { SetLastError(retry_error) };
    retry
}

pub struct FallbackBandRedirect {
    // Keep both DLLs loaded while their function pointers are in use.
    _twinui: Library,
    _user32: Library,
    slot: *mut usize,
    original_slot_value: usize,
}

impl FallbackBandRedirect {
    pub fn install() -> Result<Self, String> {
        let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let system32 = PathBuf::from(system_root).join("System32");
        // SAFETY: Both paths are absolute installed Windows DLL paths. The
        // libraries remain owned by the returned guard until after restore.
        let twinui = unsafe { Library::new(system32.join("twinui.pcshell.dll")) }
            .map_err(|error| format!("load-twinui: {error}"))?;
        let user32 = unsafe { Library::new(system32.join("user32.dll")) }
            .map_err(|error| format!("load-user32: {error}"))?;
        // SAFETY: user32 remains loaded in this guard, so this export address
        // stays valid while the IAT is redirected.
        let original = unsafe {
            *user32
                .get::<CreateWindowInBand>(b"CreateWindowInBand\0")
                .map_err(|error| format!("resolve-CreateWindowInBand: {error}"))?
                as usize
        };
        let slot =
            crate::symbols::address("twinui.pcshell.dll", CREATE_WINDOW_IN_BAND_IAT)? as *mut usize;
        let current = unsafe { slot.read_volatile() };
        let delay_thunk =
            crate::symbols::address("twinui.pcshell.dll", CREATE_WINDOW_IN_BAND_DELAY_THUNK)?;
        if current != original && current != delay_thunk {
            return Err(format!(
                "IAT target differs from user32 export and delay thunk: current={current:#x} export={original:#x} thunk={delay_thunk:#x}"
            ));
        }
        ORIGINAL.store(original, Ordering::Release);
        // SAFETY: This slot belongs to the DLL loaded in the Nickel process
        // process. The original pointer is restored before either DLL unloads.
        unsafe { write_slot(slot, redirect_create_window_in_band as *const () as usize) }?;
        Ok(Self {
            _twinui: twinui,
            _user32: user32,
            slot,
            original_slot_value: current,
        })
    }

    #[cfg(feature = "diagnostics")]
    pub fn redirected_count(&self) -> usize {
        REDIRECTED.load(Ordering::Relaxed)
    }
}

impl Drop for FallbackBandRedirect {
    fn drop(&mut self) {
        // SAFETY: The guard still owns both DLLs and the validated IAT slot.
        if let Err(error) = unsafe { write_slot(self.slot, self.original_slot_value) } {
            hlog!("phase=restore-fallback-import error={error}");
        }
    }
}

unsafe fn write_slot(slot: *mut usize, value: usize) -> Result<(), String> {
    let mut original_protection = 0_u32;
    // SAFETY: The caller supplies the validated IAT slot for this process.
    if unsafe {
        VirtualProtect(
            slot.cast(),
            size_of::<usize>(),
            PAGE_READWRITE,
            &mut original_protection,
        )
    } == 0
    {
        return Err(format!(
            "VirtualProtect-write failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: The IAT slot is writable for the duration of this store.
    unsafe { slot.write_volatile(value) };
    let mut ignored = 0_u32;
    // SAFETY: Restore the same slot's original page protection immediately.
    if unsafe {
        VirtualProtect(
            slot.cast(),
            size_of::<usize>(),
            original_protection,
            &mut ignored,
        )
    } == 0
    {
        return Err(format!(
            "VirtualProtect-restore failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}
