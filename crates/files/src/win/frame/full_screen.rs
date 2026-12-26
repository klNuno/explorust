//! F11: the folder alone over the whole monitor, without tabs, address or command bar.

use super::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};

/// What the window goes back to.
pub(super) struct Before {
    style: isize,
    place: WINDOWPLACEMENT,
}

impl Frame {
    pub(super) fn toggle_full_screen(&mut self) {
        let result = match self.full_screen.take() {
            Some(before) => self.leave_full_screen(&before),
            None => self.enter_full_screen(),
        };
        if let Err(error) = result {
            log::line(&format!("full screen: {error}"));
        }
        // The size messages came while the frame was borrowed.
        self.laid_out = (0, 0, 0);
        self.layout();
    }

    /// The address and search boxes are typed in the chrome, which full screen hides.
    pub(super) fn show_chrome(&mut self) {
        if self.full_screen.is_some() {
            self.toggle_full_screen();
        }
    }

    fn enter_full_screen(&mut self) -> windows_core::Result<()> {
        unsafe {
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut info).ok()?;
            let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            GetWindowPlacement(self.hwnd, &mut place)?;
            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE);
            self.addresses.close();
            self.full_screen = Some(Before { style, place });
            // No resize border and not maximized: the client area is the whole monitor.
            SetWindowLongPtrW(self.hwnd, GWL_STYLE, style & !((WS_OVERLAPPEDWINDOW | WS_MAXIMIZE).0 as isize));
            let to = info.rcMonitor;
            SetWindowPos(self.hwnd, Some(HWND_TOP), to.left, to.top, to.right - to.left, to.bottom - to.top, SWP_FRAMECHANGED | SWP_NOOWNERZORDER)
        }
    }

    fn leave_full_screen(&mut self, before: &Before) -> windows_core::Result<()> {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWL_STYLE, before.style & !(WS_MAXIMIZE.0 as isize) | WS_VISIBLE.0 as isize);
            SetWindowPlacement(self.hwnd, &before.place)?;
            SetWindowPos(self.hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER)
        }
    }
}
