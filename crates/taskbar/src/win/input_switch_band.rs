//! Lets Windows' input flyout open under explorust. InputSwitch.dll creates the flyout, its
//! dismiss overlay and the Win+Space switcher with `CreateWindowInBand` in a shell band that
//! user32 grants to explorer and refuses to explorust with ERROR_ACCESS_DENIED, so
//! `ShowInputSwitch` answered E_ACCESSDENIED and a click on the badge opened nothing. As uwp-host
//! does for the notification center's light dismiss overlay, the DLL's import goes through
//! `create_window_in_band`: the call passes unchanged, and only one that `band_retry::retry`
//! names (a denied top-level window, then its child that must share the parent's band) is made
//! again in the desktop band, logged each time.
//!
//! The same call is where a flyout's thread waits for the process's XAML application
//! (`xaml_app::ensure`), and is refused its window without it: Win+Space never shows up as a message
//! the control's loop retrieves, so nothing earlier tells that its popup is coming.
//!
//! The slot is found in the DLL's own import tables (`crate::pe_imports`), so no symbols are
//! needed. The DLL is pinned, so the patched slot can never be unmapped under a caller.

use super::{log, xaml_app};
use crate::band_retry::{self, DESKTOP_BAND};
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, GetLastError, HMODULE, SetLastError};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW, GetModuleHandleW, GetProcAddress,
};
use windows::Win32::System::Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect};
use windows_core::{s, w};

/// SizeOfImage in a PE32+ optional header.
const SIZE_OF_IMAGE: usize = 24 + 56;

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

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn create_window_in_band(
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
    // SAFETY: install() stores the user32 export before it writes the slot.
    let original: CreateWindowInBand = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    // SAFETY: the same signature as user32!CreateWindowInBand, arguments passed through.
    let call = |band: u32| unsafe {
        original(ex_style, class, name, style, x, y, width, height, parent, menu, instance, parameter, band)
    };
    if band_retry::opens_flyout(band, style) && !xaml_app::ensure() {
        log::line("input switch: no flyout without XAML");
        // SAFETY: the error explorust gets for a shell band, which the caller handles.
        unsafe { SetLastError(ERROR_ACCESS_DENIED) };
        return std::ptr::null_mut();
    }
    let hwnd = call(band);
    if !hwnd.is_null() {
        return hwnd;
    }
    // SAFETY: reads the error the failed call just set.
    let error = unsafe { GetLastError() };
    if !band_retry::retry(band, style, error.0) {
        return hwnd;
    }
    let retry = call(DESKTOP_BAND);
    // SAFETY: reads the retry's own error before logging can change it.
    let retry_error = unsafe { GetLastError() };
    if retry.is_null() {
        log::line(&format!("input switch: band {band} window failed ({error:?}), desktop band retry failed ({retry_error:?})"));
    } else {
        log::line(&format!("input switch: band {band} window failed ({error:?}), desktop band retry {retry:?}"));
    }
    // SAFETY: the caller reads the error of the call it got the answer from.
    unsafe { SetLastError(retry_error) };
    retry
}

/// The loaded module's image as bytes, from its headers' SizeOfImage.
///
/// SAFETY: `module` is a loaded image that stays mapped for `'static` (pinned).
unsafe fn image(module: HMODULE) -> &'static [u8] {
    let base = module.0 as *const u8;
    // SAFETY: the DOS and PE headers of a loaded image are mapped and readable.
    unsafe {
        let pe = (base.add(0x3c) as *const u32).read_unaligned() as usize;
        let size = (base.add(pe + SIZE_OF_IMAGE) as *const u32).read_unaligned() as usize;
        std::slice::from_raw_parts(base, size)
    }
}

/// Routes InputSwitch.dll's `CreateWindowInBand` through `create_window_in_band`. Called once the
/// control exists (CoCreateInstance loaded the DLL); a second call finds the slot already routed.
pub fn install() {
    match route() {
        Ok(n) => log::line(&format!("input switch: {n} CreateWindowInBand import(s) routed")),
        Err(e) => log::line(&format!("input switch: CreateWindowInBand import not routed: {e}")),
    }
}

fn route() -> Result<usize, String> {
    // SAFETY: module lookups by name; the pin keeps InputSwitch.dll mapped for the process.
    unsafe {
        let mut module = HMODULE::default();
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, w!("InputSwitch.dll"), &mut module)
            .map_err(|e| format!("InputSwitch.dll not loaded: {e}"))?;
        let user32 = GetModuleHandleW(w!("user32.dll")).map_err(|e| format!("user32: {e}"))?;
        let export = GetProcAddress(user32, s!("CreateWindowInBand")).ok_or("user32 has no CreateWindowInBand")? as usize;
        // The image's bytes are read only here: the slots are then written through raw pointers.
        let (base, len, slots) = {
            let image = image(module);
            (image.as_ptr() as usize, image.len(), crate::pe_imports::slots(image, "CreateWindowInBand"))
        };
        if slots.is_empty() {
            return Err("no import slot".into());
        }
        ORIGINAL.store(export, Ordering::Release);
        let hook = create_window_in_band as *const () as usize;
        let mut routed = 0;
        for rva in slots {
            let slot = (base + rva) as *mut usize;
            let current = slot.read_volatile();
            // The loader's export once resolved, or the DLL's own delay-load thunk before.
            let expected = current == export || (base..base + len).contains(&current);
            if current == hook {
                continue;
            }
            if !expected {
                return Err(format!("slot {rva:#x} holds {current:#x}, neither user32 nor a delay thunk"));
            }
            write(slot, hook)?;
            routed += 1;
        }
        Ok(routed)
    }
}

/// SAFETY: `slot` is an import slot of a pinned module.
unsafe fn write(slot: *mut usize, value: usize) -> Result<(), String> {
    let mut old = PAGE_PROTECTION_FLAGS::default();
    // SAFETY: the slot's page is the module's own; its protection is put back after the store.
    unsafe {
        VirtualProtect(slot.cast(), size_of::<usize>(), PAGE_READWRITE, &mut old).map_err(|e| format!("VirtualProtect: {e}"))?;
        slot.write_volatile(value);
        let mut ignored = PAGE_PROTECTION_FLAGS::default();
        let _ = VirtualProtect(slot.cast(), size_of::<usize>(), old, &mut ignored);
    }
    Ok(())
}

