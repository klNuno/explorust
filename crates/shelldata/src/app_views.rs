//! Windows' own list of application views, from the immersive shell. Explorer gives a taskbar
//! button and an Alt+Tab entry to a UWP frame through its view: a frame without one belongs to
//! another window. SmartScreen's dialog is such a frame (26300, under Explorer and explorust).

use std::ffi::c_void;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance, IServiceProvider};
use windows::Win32::UI::WindowsAndMessaging::GetWindowTextLengthW;
use windows_core::{GUID, HRESULT, IUnknown, Interface};

pub const CLSID_IMMERSIVE_SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
/// `IApplicationViewCollection`, as a service and as an interface.
pub const IID_VIEWS: GUID = GUID::from_u128(0x1841c6d7_4f9d_42c0_af41_8747538f10e5);
/// `GetViewForHwnd(HWND, IApplicationView**)` of that interface.
pub const GET_VIEW_FOR_HWND: usize = 6;

/// `TYPE_E_ELEMENTNOTFOUND`, what `GetViewForHwnd` answers for a window without a view.
const NO_VIEW: HRESULT = HRESULT(0x8002_802B_u32 as i32);

/// True for the UWP frame of a dialog. An app's frame has a title, so it costs no call to the
/// shell; false when the shell does not answer. Needs COM on the calling thread.
pub fn is_dialog_frame(frame: HWND) -> bool {
    // SAFETY: a plain query.
    dialog(unsafe { GetWindowTextLengthW(frame) }, || view_of(frame))
}

fn dialog(title: i32, view: impl FnOnce() -> HRESULT) -> bool {
    title == 0 && view() == NO_VIEW
}

fn view_of(hwnd: HWND) -> HRESULT {
    // SAFETY: COM calls with writable outputs; each returned reference is released once.
    unsafe {
        let shell: IServiceProvider = match CoCreateInstance(&CLSID_IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER) {
            Ok(shell) => shell,
            Err(error) => return error.code(),
        };
        let mut views = std::ptr::null_mut();
        let result = (shell.vtable().QueryService)(shell.as_raw(), &IID_VIEWS, &IID_VIEWS, &mut views);
        if result.is_err() || views.is_null() {
            return result;
        }
        let views = IUnknown::from_raw(views);
        type GetViewForHwnd = unsafe extern "system" fn(*mut c_void, HWND, *mut *mut c_void) -> HRESULT;
        let vtable = *(views.as_raw() as *const *const usize);
        let get: GetViewForHwnd = std::mem::transmute(*vtable.add(GET_VIEW_FOR_HWND));
        let mut view = std::ptr::null_mut();
        let result = get(views.as_raw(), hwnd, &mut view);
        if !view.is_null() {
            drop(IUnknown::from_raw(view));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{E_FAIL, S_OK};

    #[test]
    fn an_untitled_frame_without_a_view_is_a_dialog() {
        assert!(dialog(0, || NO_VIEW));
        assert!(!dialog(0, || S_OK), "an app that sets no title keeps its button");
        assert!(!dialog(0, || E_FAIL), "a shell that does not answer hides nothing");
    }

    #[test]
    fn a_titled_frame_is_an_app_without_asking() {
        assert!(!dialog(12, || panic!("asked")));
    }
}
