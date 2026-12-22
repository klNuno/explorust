//! Asks Windows to show or dismiss one of its shell views (the input switcher flyout, the
//! notification center) as
//! explorer's taskbar does: through `WindowsUdk.UI.Shell.ShellViewCoordinator`. The view's own
//! server draws it (for the input switcher, the input switch control `input_switch` hosts in this
//! process), so the flyout is Windows' own, with its light dismiss and its keyboard handling.
//! The coordinator is undocumented; its interface ids and vtable slots were read from Microsoft's
//! public symbols for Taskbar.dll and InputSwitch.dll and checked live on Windows 11 26300.
//! Explorer's toggle reads `Visibility` first: hidden shows, anything else dismisses.

use super::log;
use std::ffi::c_void;
use windows_future::{AsyncOperationCompletedHandler, IAsyncOperation};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::{RoActivateInstance, RoGetActivationFactory};
use windows_core::{GUID, HRESULT, HSTRING, IUnknown, Interface};

const COORDINATOR: &str = "WindowsUdk.UI.Shell.ShellViewCoordinator";
const SHOW_OPTIONS: &str = "WindowsUdk.UI.Shell.ShowShellViewOptions";
const DISMISS_OPTIONS: &str = "WindowsUdk.UI.Shell.DismissShellViewOptions";
const IID_FACTORY: GUID = GUID::from_u128(0xBB8446E1_05D0_5510_80DD_96E9EBD9E006);
const IID_COORDINATOR: GUID = GUID::from_u128(0xBC6FD3A4_3561_5629_ABDD_170AB289EF2F);
const IID_SHOW_OPTIONS: GUID = GUID::from_u128(0x8F3C6994_B3E4_52A3_975C_AF266B6C6D8A);
const IID_DISMISS_OPTIONS: GUID = GUID::from_u128(0x8C6C499B_9932_5F96_AF9C_9E1920C2BD7D);

/// `WindowsUdk.UI.Shell.ShellView` values. The notification center's comes from
/// `CActionCenterExperienceManager::RuntimeClassInitialize` in twinui.pcshell.dll.
pub const NOTIFICATION_CENTER: i32 = 0;
pub const INPUT_SWITCHER: i32 = 8;
/// `Visibility` when the view is not shown.
const HIDDEN: i32 = 1;

/// A COM vtable read as slots: IUnknown is 0 to 2, IInspectable 3 to 5.
pub(super) type Slot = usize;
const CREATE_INSTANCE: Slot = 6;
const TRY_SHOW_ASYNC: Slot = 11;
const TRY_DISMISS_ASYNC: Slot = 12;
const VISIBILITY: Slot = 15;
const PUT_INVOKER_WINDOW_ID: Slot = 7;
const PUT_INVOCATION_POINT: Slot = 9;
const PUT_INPUT_DEVICE_KIND: Slot = 13;
/// `WindowsUdk.UI.Shell.InputDeviceKind` for a mouse, as taskbar.view maps `PointerDeviceType`
/// (touch 1, mouse 2, pen 4): explorer passes the kind of the pointer that clicked.
const MOUSE: i32 = 2;

/// A point in screen pixels, `Windows.Foundation.Point`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// What a toggle did.
#[derive(Debug)]
pub enum Toggled {
    Shown,
    Dismissed,
}

/// One view's coordinator; lives on the thread that made it (an STA).
pub struct ShellView {
    coordinator: IUnknown,
}

/// SAFETY: `object` is a live COM object whose vtable has `slot`.
pub(super) unsafe fn slot(object: &IUnknown, slot: Slot) -> *const c_void {
    unsafe { *(*(object.as_raw() as *const *const *const c_void)).add(slot) }
}

/// Queries `object` for `iid`, kept as an IUnknown to call by slot.
pub(super) fn query(object: &IUnknown, iid: &GUID) -> windows_core::Result<IUnknown> {
    let mut out = std::ptr::null_mut();
    // SAFETY: QueryInterface with a valid out pointer; a success hands over one reference.
    unsafe { object.query(iid, &mut out).ok()?; Ok(IUnknown::from_raw(out)) }
}

/// Activates a runtime class with its default constructor and queries `iid`.
fn activate(class: &str, iid: &GUID) -> windows_core::Result<IUnknown> {
    // SAFETY: a WinRT activation on this thread's apartment.
    let object = unsafe { RoActivateInstance(&HSTRING::from(class)) }?;
    query(&object.cast()?, iid)
}

/// Logs how an `IAsyncOperation<bool>` ends, without waiting for it.
fn watch(operation: *mut c_void, what: &'static str) {
    if operation.is_null() {
        return;
    }
    // SAFETY: an out reference to an IAsyncOperation<bool> handed to us.
    let operation = unsafe { IAsyncOperation::<bool>::from_raw(operation) };
    let done = AsyncOperationCompletedHandler::new(move |op: windows_core::Ref<IAsyncOperation<bool>>, status| {
        let result = op.ok().and_then(|op| op.GetResults());
        log::line(&format!("shell view: {what} ended {status:?}: {result:?}"));
        Ok(())
    });
    if let Err(e) = operation.SetCompleted(&done) {
        log::line(&format!("shell view: {what} not watched: {e}"));
    }
}

impl ShellView {
    /// The coordinator for `view`, or the error Windows gave.
    pub fn new(view: i32) -> windows_core::Result<ShellView> {
        // SAFETY: WinRT activation and the factory's CreateInstance slot on this thread.
        unsafe {
            let factory: IUnknown = RoGetActivationFactory(&HSTRING::from(COORDINATOR))?;
            let factory = query(&factory, &IID_FACTORY)?;
            let create: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HRESULT =
                std::mem::transmute(slot(&factory, CREATE_INSTANCE));
            let mut out = std::ptr::null_mut();
            create(factory.as_raw(), view, &mut out).ok()?;
            let made = IUnknown::from_raw(out);
            Ok(ShellView { coordinator: query(&made, &IID_COORDINATOR)? })
        }
    }

    /// The view's `Visibility` value.
    pub fn visibility(&self) -> windows_core::Result<i32> {
        // SAFETY: the coordinator's Visibility getter.
        unsafe {
            let get: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT =
                std::mem::transmute(slot(&self.coordinator, VISIBILITY));
            let mut v = 0;
            get(self.coordinator.as_raw(), &mut v).ok()?;
            Ok(v)
        }
    }

    /// Shows the view for a click at `point` on `invoker`, or dismisses it when it is shown.
    pub fn toggle(&self, invoker: HWND, point: Point) -> windows_core::Result<Toggled> {
        if self.visibility()? == HIDDEN {
            self.show(invoker, point)?;
            Ok(Toggled::Shown)
        } else {
            self.dismiss()?;
            Ok(Toggled::Dismissed)
        }
    }

    fn show(&self, invoker: HWND, point: Point) -> windows_core::Result<()> {
        let options = activate(SHOW_OPTIONS, &IID_SHOW_OPTIONS)?;
        // SAFETY: IShowShellViewOptions setters and the coordinator's TryShowAsync slot.
        unsafe {
            let put_invoker: unsafe extern "system" fn(*mut c_void, u64) -> HRESULT =
                std::mem::transmute(slot(&options, PUT_INVOKER_WINDOW_ID));
            put_invoker(options.as_raw(), invoker.0 as u64).ok()?;
            let put_point: unsafe extern "system" fn(*mut c_void, Point) -> HRESULT =
                std::mem::transmute(slot(&options, PUT_INVOCATION_POINT));
            put_point(options.as_raw(), point).ok()?;
            let put_kind: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT =
                std::mem::transmute(slot(&options, PUT_INPUT_DEVICE_KIND));
            put_kind(options.as_raw(), MOUSE).ok()?;
            let try_show: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT =
                std::mem::transmute(slot(&self.coordinator, TRY_SHOW_ASYNC));
            let mut operation = std::ptr::null_mut();
            try_show(self.coordinator.as_raw(), options.as_raw(), &mut operation).ok()?;
            watch(operation, "show");
        }
        Ok(())
    }

    fn dismiss(&self) -> windows_core::Result<()> {
        let options = activate(DISMISS_OPTIONS, &IID_DISMISS_OPTIONS)?;
        // SAFETY: the coordinator's TryDismissAsync slot.
        unsafe {
            let try_dismiss: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT =
                std::mem::transmute(slot(&self.coordinator, TRY_DISMISS_ASYNC));
            let mut operation = std::ptr::null_mut();
            try_dismiss(self.coordinator.as_raw(), options.as_raw(), &mut operation).ok()?;
            watch(operation, "dismiss");
        }
        Ok(())
    }
}
