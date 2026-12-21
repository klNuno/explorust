//! Keeps the shell's XAML application alive on a thread that lasts, as explorer's taskbar does.
//! Windows' XAML flyouts hosted in a shell process (the input switcher's) create their island
//! windows through `Windows.Internal.Shell.XamlExplorerHost`, whose `XamlApplication.Current`
//! starts the process's one XAML application. Started on a flyout's own thread, it ends with that
//! thread: once the last thread running XAML exits, the framework shuts down while the application
//! object stays cached, and the next flyout's content misses its resources ("Cannot find a
//! resource with the given key"; InputSwitch.dll then falls back to its older flyout). Explorer
//! never hits that because its taskbar thread runs XAML for good. Taking `Current` and starting
//! XAML on a long-lived thread does the same for every later flyout.
//! The class is undocumented; its statics interface was read from Microsoft's public symbols for
//! InputSwitch.dll, Taskbar.dll and twinui.pcshell.dll.

use super::shell_view::{Slot, query, slot};
use std::ffi::c_void;
use windows::Win32::Foundation::E_POINTER;
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows_core::{GUID, HRESULT, HSTRING, IUnknown, Interface};

const XAML_APPLICATION: &str = "Windows.Internal.Shell.XamlExplorerHost.XamlApplication";
const IID_STATICS: GUID = GUID::from_u128(0x5148D7B1_800E_5C86_8F69_558197483123);
const CURRENT: Slot = 6;
const XAML_MANAGER: &str = "Windows.UI.Xaml.Hosting.WindowsXamlManager";
const IID_MANAGER_STATICS: GUID = GUID::from_u128(0x28258A12_7D82_505B_B210_712B04A58882);
const INITIALIZE_FOR_CURRENT_THREAD: Slot = 6;

/// The application and this thread's XAML, held together; dropping it lets XAML stop (fields
/// drop in order: this thread's XAML first).
pub struct Xaml {
    _manager: IUnknown,
    _app: IUnknown,
}

/// Starts the XAML application and XAML on this thread, an STA that must run its messages for
/// as long as the result is held.
pub fn keep() -> windows_core::Result<Xaml> {
    let app = current()?;
    let manager = static_getter(XAML_MANAGER, &IID_MANAGER_STATICS, INITIALIZE_FOR_CURRENT_THREAD)?;
    Ok(Xaml { _manager: manager, _app: app })
}

/// The process's XAML application, started on this thread when it is the first to ask.
fn current() -> windows_core::Result<IUnknown> {
    static_getter(XAML_APPLICATION, &IID_STATICS, CURRENT)
}

/// Calls a static method of `class` that takes no argument and returns an object.
fn static_getter(class: &str, iid: &GUID, at: Slot) -> windows_core::Result<IUnknown> {
    // SAFETY: WinRT activation and a no-argument statics slot returning an object, on this thread.
    unsafe {
        let factory: IUnknown = RoGetActivationFactory(&HSTRING::from(class))?;
        let statics = query(&factory, iid)?;
        let get: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
            std::mem::transmute(slot(&statics, at));
        let mut out = std::ptr::null_mut();
        get(statics.as_raw(), &mut out).ok()?;
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        Ok(IUnknown::from_raw(out))
    }
}
