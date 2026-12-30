//! `IWebBrowser2` of a window in the shell's list, by its methods: what `SHOpenFolderAndSelectItems`
//! and native programs call on it. The answers are those scripts get by name (`shellwindows`).

use super::shellwindows::Browser_Impl;
use crate::automation::Member;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{DISPPARAMS, IDispatch};
use windows::Win32::System::Ole::{OLECMDEXECOPT, OLECMDF, OLECMDID, READYSTATE, READYSTATE_COMPLETE};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{IWebBrowser_Impl, IWebBrowser2_Impl, IWebBrowserApp_Impl};
use windows_core::{BSTR, Error, Result};

impl Browser_Impl {
    fn member<T>(&self, member: Member) -> Result<T>
    where
        T: for<'a> TryFrom<&'a VARIANT, Error = Error>,
    {
        T::try_from(&self.answer(member, std::ptr::null())?)
    }

    fn flag(&self, member: Member) -> Result<VARIANT_BOOL> {
        self.member::<bool>(member).map(VARIANT_BOOL::from)
    }

    fn act(&self, member: Member) -> Result<()> {
        self.answer(member, std::ptr::null()).map(|_| ())
    }

    fn go(&self, url: VARIANT) -> Result<()> {
        let mut url = url;
        let params = DISPPARAMS { rgvarg: &mut url, cArgs: 1, ..Default::default() };
        self.answer(Member::Navigate, &params).map(|_| ())
    }
}

impl IWebBrowser_Impl for Browser_Impl {
    fn GoBack(&self) -> Result<()> {
        self.act(Member::GoBack)
    }
    fn GoForward(&self) -> Result<()> {
        self.act(Member::GoForward)
    }
    fn GoHome(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GoSearch(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Navigate(&self, url: &BSTR, _: *const VARIANT, _: *const VARIANT, _: *const VARIANT, _: *const VARIANT) -> Result<()> {
        self.go(url.clone().into())
    }
    fn Refresh(&self) -> Result<()> {
        self.act(Member::Refresh)
    }
    fn Refresh2(&self, _: *const VARIANT) -> Result<()> {
        self.act(Member::Refresh)
    }
    fn Stop(&self) -> Result<()> {
        Ok(())
    }
    fn Application(&self) -> Result<IDispatch> {
        self.member(Member::Myself)
    }
    fn Parent(&self) -> Result<IDispatch> {
        self.member(Member::Myself)
    }
    fn Container(&self) -> Result<IDispatch> {
        Err(E_NOTIMPL.into())
    }
    fn Document(&self) -> Result<IDispatch> {
        self.member(Member::Document)
    }
    fn TopLevelContainer(&self) -> Result<VARIANT_BOOL> {
        Ok(VARIANT_TRUE)
    }
    fn Type(&self) -> Result<BSTR> {
        Err(E_NOTIMPL.into())
    }
    fn Left(&self) -> Result<i32> {
        self.member(Member::Left)
    }
    fn SetLeft(&self, _: i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Top(&self) -> Result<i32> {
        self.member(Member::Top)
    }
    fn SetTop(&self, _: i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Width(&self) -> Result<i32> {
        self.member(Member::Width)
    }
    fn SetWidth(&self, _: i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Height(&self) -> Result<i32> {
        self.member(Member::Height)
    }
    fn SetHeight(&self, _: i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn LocationName(&self) -> Result<BSTR> {
        self.member(Member::LocationName)
    }
    fn LocationURL(&self) -> Result<BSTR> {
        self.member(Member::LocationUrl)
    }
    fn Busy(&self) -> Result<VARIANT_BOOL> {
        self.flag(Member::Busy)
    }
}

impl IWebBrowserApp_Impl for Browser_Impl {
    fn Quit(&self) -> Result<()> {
        self.act(Member::Quit)
    }
    fn ClientToWindow(&self, _: *mut i32, _: *mut i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn PutProperty(&self, _: &BSTR, _: &VARIANT) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetProperty(&self, _: &BSTR) -> Result<VARIANT> {
        Err(E_NOTIMPL.into())
    }
    fn Name(&self) -> Result<BSTR> {
        self.member(Member::Name)
    }
    fn HWND(&self) -> Result<SHANDLE_PTR> {
        self.member::<i32>(Member::Hwnd).map(|hwnd| SHANDLE_PTR(hwnd as isize))
    }
    fn FullName(&self) -> Result<BSTR> {
        self.member(Member::FullName)
    }
    fn Path(&self) -> Result<BSTR> {
        self.member(Member::Path)
    }
    fn Visible(&self) -> Result<VARIANT_BOOL> {
        self.flag(Member::Visible)
    }
    fn SetVisible(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn StatusBar(&self) -> Result<VARIANT_BOOL> {
        Err(E_NOTIMPL.into())
    }
    fn SetStatusBar(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn StatusText(&self) -> Result<BSTR> {
        Err(E_NOTIMPL.into())
    }
    fn SetStatusText(&self, _: &BSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn ToolBar(&self) -> Result<i32> {
        Err(E_NOTIMPL.into())
    }
    fn SetToolBar(&self, _: i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn MenuBar(&self) -> Result<VARIANT_BOOL> {
        Err(E_NOTIMPL.into())
    }
    fn SetMenuBar(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn FullScreen(&self) -> Result<VARIANT_BOOL> {
        Err(E_NOTIMPL.into())
    }
    fn SetFullScreen(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

impl IWebBrowser2_Impl for Browser_Impl {
    fn Navigate2(&self, url: *const VARIANT, _: *const VARIANT, _: *const VARIANT, _: *const VARIANT, _: *const VARIANT) -> Result<()> {
        // SAFETY: COM passes the caller's VARIANT for the call, or nothing.
        self.go(unsafe { url.as_ref() }.ok_or(Error::from(E_INVALIDARG))?.clone())
    }
    fn QueryStatusWB(&self, _: OLECMDID) -> Result<OLECMDF> {
        Err(E_NOTIMPL.into())
    }
    fn ExecWB(&self, _: OLECMDID, _: OLECMDEXECOPT, _: *const VARIANT, _: *mut VARIANT) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn ShowBrowserBar(&self, _: *const VARIANT, _: *const VARIANT, _: *const VARIANT) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn ReadyState(&self) -> Result<READYSTATE> {
        Ok(READYSTATE_COMPLETE)
    }
    fn Offline(&self) -> Result<VARIANT_BOOL> {
        Err(E_NOTIMPL.into())
    }
    fn SetOffline(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Silent(&self) -> Result<VARIANT_BOOL> {
        Err(E_NOTIMPL.into())
    }
    fn SetSilent(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn RegisterAsBrowser(&self) -> Result<VARIANT_BOOL> {
        Err(E_NOTIMPL.into())
    }
    fn SetRegisterAsBrowser(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn RegisterAsDropTarget(&self) -> Result<VARIANT_BOOL> {
        Err(E_NOTIMPL.into())
    }
    fn SetRegisterAsDropTarget(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn TheaterMode(&self) -> Result<VARIANT_BOOL> {
        Err(E_NOTIMPL.into())
    }
    fn SetTheaterMode(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn AddressBar(&self) -> Result<VARIANT_BOOL> {
        Err(E_NOTIMPL.into())
    }
    fn SetAddressBar(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Resizable(&self) -> Result<VARIANT_BOOL> {
        Err(E_NOTIMPL.into())
    }
    fn SetResizable(&self, _: VARIANT_BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
