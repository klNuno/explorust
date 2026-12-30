//! Native list box for address completion and typed history, without stealing editor focus.

use super::typed_paths;
use crate::{address::{collect_suggestions, completion_query}, layout};
use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED, SetWindowTheme, WM_MOUSELEAVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::w;

pub const MSG_COMPLETE: u32 = WM_APP + 0x12E;
pub const MSG_PICK: u32 = WM_APP + 0x12F;
const MAX_SUGGESTIONS: usize = 8;
const SCAN_CAP: usize = 256;
const ROW_DIP: f32 = 40.0;
const TEXT_DIP: i32 = 14;
/// The text's inset in a row, and the list's below the box.
const INSET_DIP: f32 = 12.0;
const GAP_DIP: f32 = 2.0;
const BACK: COLORREF = COLORREF(0x2C2C2C);
const HOT: COLORREF = COLORREF(0x3D3D3D);
const TEXT: COLORREF = COLORREF(0xFFFFFF);

struct Brushes {
    back: HBRUSH,
    hot: HBRUSH,
}

impl Brushes {
    fn new() -> Self {
        // SAFETY: thread-local GDI brushes freed on thread exit.
        unsafe { Self { back: CreateSolidBrush(BACK), hot: CreateSolidBrush(HOT) } }
    }
}

impl Drop for Brushes {
    fn drop(&mut self) {
        // SAFETY: brushes created by Brushes::new on this thread.
        unsafe {
            let _ = DeleteObject(self.back.into());
            let _ = DeleteObject(self.hot.into());
        }
    }
}

thread_local! {
    static BRUSHES: RefCell<Option<Brushes>> = const { RefCell::new(None) };
}

pub struct Addresses {
    popup: Option<DropDown>,
    worker: Option<Completion>,
    request: usize,
    latest: Arc<AtomicUsize>,
}

impl Addresses {
    pub fn new() -> Self {
        Self { popup: None, worker: None, request: 0, latest: Arc::new(AtomicUsize::new(0)) }
    }

    pub fn close(&mut self) -> bool {
        self.request = self.request.wrapping_add(1);
        self.latest.store(self.request, Ordering::Release);
        self.popup.as_mut().is_some_and(DropDown::hide)
    }

    pub fn shutdown(&mut self) {
        self.close();
        self.popup.take();
        self.worker.take();
    }

    /// Closes the completions of what is typed; the history goes with the box instead.
    pub fn close_suggestions(&mut self) -> bool {
        self.popup.as_ref().is_some_and(|popup| popup.visible && !popup.history) && self.close()
    }

    pub fn history(&mut self, owner: HWND, scale: f32, width: f32) {
        let was_history = self.popup.as_ref().is_some_and(|popup| popup.visible && popup.history);
        self.close();
        if !was_history {
            self.show(owner, scale, width, typed_paths::read(), true);
        }
    }

    pub fn changed(&mut self, owner: HWND, text: String) {
        self.close();
        if completion_query(&text).is_none() {
            return;
        }
        if self.worker.is_none() {
            self.worker = Completion::new(owner, self.latest.clone()).ok();
        }
        if let Some(worker) = &self.worker {
            let _ = worker.send.send((self.request, text));
        }
    }

    pub fn complete(&mut self, owner: HWND, scale: f32, width: f32) {
        let response = self.worker.as_ref().and_then(|w| w.result.lock().unwrap().take());
        if let Some((_, paths)) = response.filter(|(request, _)| *request == self.request) {
            self.show(owner, scale, width, paths, false);
        }
    }

    pub fn step(&mut self, down: bool) -> bool {
        let Some(popup) = self.popup.as_ref().filter(|popup| popup.visible && !popup.paths.is_empty()) else {
            return false;
        };
        let index = popup.current().map_or_else(
            || if down { 0 } else { popup.paths.len() - 1 },
            |i| if down { (i + 1).min(popup.paths.len() - 1) } else { i.saturating_sub(1) },
        );
        unsafe { SendMessageW(popup.hwnd, LB_SETCURSEL, Some(WPARAM(index)), None) };
        true
    }

    pub fn selected(&self) -> Option<&str> {
        let popup = self.popup.as_ref().filter(|popup| popup.visible)?;
        popup.paths.get(popup.current()?).map(String::as_str)
    }

    pub fn pick(&self, hwnd: usize, index: usize) -> Option<&str> {
        let popup = self.popup.as_ref().filter(|popup| popup.visible && popup.hwnd.0 as usize == hwnd)?;
        popup.paths.get(index).map(String::as_str)
    }

    pub fn place(&self, owner: HWND, scale: f32, width: f32) {
        if let Some(popup) = self.popup.as_ref().filter(|popup| popup.visible) {
            popup.place(owner, scale, width);
        }
    }

    fn show(&mut self, owner: HWND, scale: f32, width: f32, paths: Vec<String>, history: bool) {
        if paths.is_empty() {
            if let Some(popup) = &mut self.popup {
                popup.hide();
            }
            return;
        }
        if let Some(popup) = &mut self.popup {
            popup.update(owner, scale, width, paths, history);
        } else {
            self.popup = DropDown::new(owner, scale, width, paths, history).ok();
        }
    }
}

struct DropDown {
    hwnd: HWND,
    paths: Vec<String>,
    history: bool,
    visible: bool,
    font: HFONT,
    scale_bits: u32,
}

impl DropDown {
    fn make_font(scale: f32) -> HFONT {
        unsafe {
            CreateFontW(
                -(TEXT_DIP as f32 * scale).round() as i32, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI Variable Text"),
            )
        }
    }

    fn new(owner: HWND, scale: f32, width: f32, paths: Vec<String>, history: bool) -> windows_core::Result<Self> {
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("LISTBOX"), None,
                WS_POPUP | WS_VSCROLL | WINDOW_STYLE((LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32),
                0, 0, 0, 0, Some(owner), None, None, None,
            )?;
            let font = Self::make_font(scale);
            let mut popup = Self { hwnd, paths: Vec::new(), history, visible: false, font, scale_bits: scale.to_bits() };
            if !SetWindowSubclass(hwnd, Some(popup_input), 1, owner.0 as usize).as_bool() {
                return Err(windows_core::Error::empty());
            }
            let _ = SetWindowTheme(hwnd, w!("DarkMode_Explorer"), None);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND as *const _ as _, 4);
            SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), None);
            popup.update(owner, scale, width, paths, history);
            Ok(popup)
        }
    }

    fn update(&mut self, owner: HWND, scale: f32, width: f32, paths: Vec<String>, history: bool) {
        self.paths = paths;
        self.history = history;
        self.visible = true;
        unsafe {
            if scale.to_bits() != self.scale_bits {
                let next = Self::make_font(scale);
                SendMessageW(self.hwnd, WM_SETFONT, Some(WPARAM(next.0 as usize)), None);
                let _ = DeleteObject(self.font.into());
                self.font = next;
                self.scale_bits = scale.to_bits();
            }
            SendMessageW(self.hwnd, WM_SETREDRAW, Some(WPARAM(0)), None);
            SendMessageW(self.hwnd, LB_RESETCONTENT, None, None);
            let mut stack = [0u16; 260];
            for path in &self.paths {
                let mut len = 0usize;
                for unit in path.encode_utf16() {
                    if len + 1 < stack.len() {
                        stack[len] = unit;
                    }
                    len += 1;
                }
                if len < stack.len() {
                    stack[len] = 0;
                    SendMessageW(self.hwnd, LB_ADDSTRING, None, Some(LPARAM(stack.as_ptr() as isize)));
                } else {
                    let wide = shelldata::wide(path);
                    SendMessageW(self.hwnd, LB_ADDSTRING, None, Some(LPARAM(wide.as_ptr() as isize)));
                }
            }
            SendMessageW(self.hwnd, WM_SETREDRAW, Some(WPARAM(1)), None);
            set_state(self.hwnd, 0, false);
        }
        self.place(owner, scale, width);
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn hide(&mut self) -> bool {
        if !self.visible {
            return false;
        }
        self.visible = false;
        self.history = false;
        set_state(self.hwnd, 0, false);
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        true
    }

    fn place(&self, owner: HWND, scale: f32, width: f32) {
        let mut origin = POINT {
            x: (layout::ADDR_X * scale).round() as i32,
            y: ((layout::BOX_TOP + layout::BOX_H + GAP_DIP) * scale).round() as i32,
        };
        let w = ((layout::search_left(width) - layout::ADDR_X - 8.0) * scale).round() as i32;
        let row = (ROW_DIP * scale).round() as i32;
        let h = row * self.paths.len().min(MAX_SUGGESTIONS) as i32;
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(owner, &mut origin);
            SendMessageW(self.hwnd, LB_SETITEMHEIGHT, None, Some(LPARAM(row as isize)));
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOP), origin.x, origin.y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    fn current(&self) -> Option<usize> {
        let index = unsafe { SendMessageW(self.hwnd, LB_GETCURSEL, None, None) }.0;
        usize::try_from(index).ok()
    }
}

impl Drop for DropDown {
    fn drop(&mut self) {
        // SAFETY: the list and its font are ours.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = DeleteObject(self.font.into());
        }
    }
}

unsafe extern "system" fn popup_input(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, owner: usize) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => {
                let mut all = RECT::default();
                let _ = GetClientRect(hwnd, &mut all);
                fill(HDC(wp.0 as _), &all, false);
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                let hit = SendMessageW(hwnd, LB_ITEMFROMPOINT, None, Some(lp)).0 as usize;
                let row = if hit >> 16 == 0 { hit as isize + 1 } else { 0 };
                let prev = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                if prev & 1 == 0 {
                    let mut leave = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut leave);
                }
                set_state(hwnd, row, true);
            }
            WM_MOUSELEAVE => set_state(hwnd, 0, false),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            // The default list box moves keyboard focus on button down.
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => return LRESULT(0),
            WM_LBUTTONUP => {
                let hit = SendMessageW(hwnd, LB_ITEMFROMPOINT, None, Some(lp)).0 as usize;
                if hit >> 16 == 0 {
                    let _ = PostMessageW(Some(HWND(owner as _)), MSG_PICK, WPARAM(hwnd.0 as usize), LPARAM(hit as isize));
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

/// Packs the hovered row (1-based, upper bits) and leave-tracking flag (bit 0) in GWLP_USERDATA.
fn set_state(hwnd: HWND, row: isize, tracking: bool) {
    let next = (row << 1) | isize::from(tracking);
    // SAFETY: our own list box, whose user data nothing else uses.
    unsafe {
        let prev = SetWindowLongPtrW(hwnd, GWLP_USERDATA, next);
        if (prev >> 1) != row {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

fn fill(dc: HDC, area: &RECT, hot: bool) {
    BRUSHES.with(|slot| {
        let mut slot = slot.borrow_mut();
        let brushes = slot.get_or_insert_with(Brushes::new);
        // SAFETY: paints with a cached brush owned by this thread.
        unsafe { FillRect(dc, area, if hot { brushes.hot } else { brushes.back }) };
    });
}

/// Paints a row of the list, which asks its owner for it.
pub fn draw_row(row: &DRAWITEMSTRUCT) {
    if row.itemID == u32::MAX {
        return;
    }
    // SAFETY: draws in the context the list gives, which it takes back as it was.
    unsafe {
        let len = SendMessageW(row.hwndItem, LB_GETTEXTLEN, Some(WPARAM(row.itemID as usize)), None).0.max(0) as usize;
        let mut stack = [0u16; 260];
        let mut heap = Vec::new();
        let text: &mut [u16] = if len < stack.len() {
            SendMessageW(row.hwndItem, LB_GETTEXT, Some(WPARAM(row.itemID as usize)), Some(LPARAM(stack.as_mut_ptr() as isize)));
            &mut stack[..len]
        } else {
            heap.resize(len + 1, 0);
            SendMessageW(row.hwndItem, LB_GETTEXT, Some(WPARAM(row.itemID as usize)), Some(LPARAM(heap.as_mut_ptr() as isize)));
            &mut heap[..len]
        };
        let hot = row.itemState.0 & ODS_SELECTED.0 != 0 || (GetWindowLongPtrW(row.hwndItem, GWLP_USERDATA) >> 1) == row.itemID as isize + 1;
        fill(row.hDC, &row.rcItem, hot);
        let inset = ((row.rcItem.bottom - row.rcItem.top) as f32 * INSET_DIP / ROW_DIP) as i32;
        let mut at = RECT { left: row.rcItem.left + inset, right: row.rcItem.right - inset, ..row.rcItem };
        let saved = SaveDC(row.hDC);
        SetBkMode(row.hDC, TRANSPARENT);
        SetTextColor(row.hDC, TEXT);
        DrawTextW(row.hDC, text, &mut at, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_PATH_ELLIPSIS);
        let _ = RestoreDC(row.hDC, saved);
    }
}

type Reply = (usize, Vec<String>);
struct Completion {
    send: mpsc::Sender<(usize, String)>,
    result: Arc<Mutex<Option<Reply>>>,
}

impl Completion {
    fn new(owner: HWND, latest: Arc<AtomicUsize>) -> std::io::Result<Self> {
        let (send, receive) = mpsc::channel::<(usize, String)>();
        let result = Arc::new(Mutex::new(None));
        let reply = result.clone();
        let owner = owner.0 as usize;
        std::thread::Builder::new().name("files-address".into()).spawn(move || {
            while let Ok(first) = receive.recv() {
                let (request, text) = receive.try_iter().last().unwrap_or(first);
                if latest.load(Ordering::Acquire) != request {
                    continue;
                }
                let Some(paths) = suggestions(&text, || latest.load(Ordering::Acquire) != request) else {
                    continue;
                };
                *reply.lock().unwrap() = Some((request, paths));
                unsafe { let _ = PostMessageW(Some(HWND(owner as _)), MSG_COMPLETE, WPARAM(0), LPARAM(0)); }
            }
        })?;
        Ok(Self { send, result })
    }
}

fn suggestions(text: &str, cancelled: impl FnMut() -> bool) -> Option<Vec<String>> {
    let Some((parent, prefix)) = completion_query(text) else { return Some(Vec::new()) };
    let Ok(items) = std::fs::read_dir(parent) else { return Some(Vec::new()) };
    let names = items.flatten().filter_map(|item| item.file_name().into_string().ok());
    collect_suggestions(parent, prefix, MAX_SUGGESTIONS, SCAN_CAP, names, cancelled)
}
