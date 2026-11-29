use crate::history::Move;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum BrowserInput {
    Press,
    Navigate(Move),
}

pub fn browser_history(message: u32, wp: WPARAM, lp: LPARAM) -> Option<BrowserInput> {
    match message {
        WM_XBUTTONDOWN | WM_XBUTTONDBLCLK | WM_NCXBUTTONDOWN | WM_NCXBUTTONDBLCLK => {
            Move::from_xbutton((wp.0 >> 16) as u16).map(|_| BrowserInput::Press)
        }
        WM_XBUTTONUP | WM_NCXBUTTONUP => {
            Move::from_xbutton((wp.0 >> 16) as u16).map(BrowserInput::Navigate)
        }
        WM_APPCOMMAND => {
            Move::from_app_command((lp.0 >> 16) as u16).map(BrowserInput::Navigate)
        }
        _ => None,
    }
}
