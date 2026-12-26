//! Windows 11's tooltip, as Explorer draws it on its command bar and its tabs: a small dark box
//! with rounded corners, shown where its caller says. The one of comctl32 has another look.

use std::cell::Cell;
use std::sync::Once;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUNDSMALL, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{PCWSTR, w};

const CLASS: PCWSTR = w!("explorust.tip");
/// The room around the text and its size, in DIPs.
const ACROSS: f32 = 9.0;
const ABOVE: f32 = 6.0;
const BELOW: f32 = 8.0;
const TEXT: f32 = 12.0;
const BACK: COLORREF = COLORREF(0x2C2C2C);
const EDGE: COLORREF = COLORREF(0x454545);
const INK: COLORREF = COLORREF(0xFFFFFF);

pub struct Tip {
    hwnd: HWND,
    owner: HWND,
    /// Freed with the last text shown.
    font: Cell<HFONT>,
    pub shown: bool,
}

impl Tip {
    pub fn new(owner: HWND) -> Option<Self> {
        static CLASS_ONCE: Once = Once::new();
        // SAFETY: a window class and a window of this module, owned by the caller's.
        unsafe {
            let inst = GetModuleHandleW(None).ok()?;
            CLASS_ONCE.call_once(|| {
                let class = WNDCLASSW {
                    style: CS_DROPSHADOW | CS_SAVEBITS,
                    lpfnWndProc: Some(paint),
                    hInstance: inst.into(),
                    lpszClassName: CLASS,
                    ..Default::default()
                };
                RegisterClassW(&class);
            });
            let style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
            let hwnd = CreateWindowExW(style, CLASS, w!(""), WS_POPUP, 0, 0, 0, 0, Some(owner), None, Some(inst.into()), None).ok()?;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &1i32 as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUNDSMALL as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &EDGE as *const _ as _, 4);
            Some(Tip { hwnd, owner, font: Cell::default(), shown: false })
        }
    }

    /// Shows `text` with its top centre at screen point (x, y).
    pub fn show(&mut self, text: &str, x: i32, y: i32) {
        self.place(text, x, |_| y);
    }

    /// Shows `text` with its bottom centre at screen point (x, y).
    pub fn show_above(&mut self, text: &str, x: i32, y: i32) {
        self.place(text, x, |height| y - height);
    }

    fn place(&mut self, text: &str, x: i32, top: impl Fn(i32) -> i32) {
        let mut wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        // SAFETY: calls on our own window, with a font and buffers that outlive each of them.
        unsafe {
            let k = GetDpiForWindow(self.owner).max(96) as f32 / 96.0;
            let px = |dips: f32| (dips * k).round() as i32;
            let font = CreateFontW(
                -px(TEXT), 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0,
                w!("Segoe UI Variable Small"),
            );
            self.free(self.font.replace(font));
            let mut area = RECT::default();
            let dc = GetDC(Some(self.hwnd));
            let before = SelectObject(dc, font.into());
            let count = wide.len() - 1;
            DrawTextW(dc, &mut wide[..count], &mut area, DT_CALCRECT | DT_NOPREFIX);
            SelectObject(dc, before);
            ReleaseDC(Some(self.hwnd), dc);
            let _ = SetWindowTextW(self.hwnd, PCWSTR(wide.as_ptr()));
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, font.0 as isize);
            let (width, height) = (area.right + 2 * px(ACROSS), area.bottom + px(ABOVE) + px(BELOW));
            let mut left = x - width / 2;
            let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(MonitorFromWindow(self.owner, MONITOR_DEFAULTTONEAREST), &mut screen).as_bool() {
                left = left.min(screen.rcMonitor.right - width).max(screen.rcMonitor.left);
            }
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), left, top(height), width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = InvalidateRect(Some(self.hwnd), None, true);
        }
        self.shown = true;
    }

    pub fn hide(&mut self) {
        if std::mem::take(&mut self.shown) {
            // SAFETY: our own window.
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
    }

    fn free(&self, font: HFONT) {
        if !font.is_invalid() {
            // SAFETY: a font this module made, selected nowhere outside a paint.
            let _ = unsafe { DeleteObject(font.into()) };
        }
    }
}

impl Drop for Tip {
    fn drop(&mut self) {
        // SAFETY: our own window, gone already when its owner went first.
        let _ = unsafe { DestroyWindow(self.hwnd) };
        self.free(self.font.take());
    }
}

unsafe extern "system" fn paint(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: Windows' messages to a window of this module, whose user data is its font.
    unsafe {
        match msg {
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut area = RECT::default();
                let _ = GetClientRect(hwnd, &mut area);
                let brush = CreateSolidBrush(BACK);
                FillRect(dc, &area, brush);
                let _ = DeleteObject(brush.into());
                let k = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                let mut text = vec![0u16; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
                let count = GetWindowTextW(hwnd, &mut text).max(0) as usize;
                area.left += (ACROSS * k).round() as i32;
                area.top += (ABOVE * k).round() as i32;
                let before = SelectObject(dc, HGDIOBJ(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as _));
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, INK);
                DrawTextW(dc, &mut text[..count], &mut area, DT_NOPREFIX | DT_NOCLIP);
                SelectObject(dc, before);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
