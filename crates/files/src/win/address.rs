//! Native list box for address completion and typed history, without stealing editor focus.

use crate::{address::{HISTORY_LIMIT, completion_query, remember}, layout};
use std::mem::size_of_val;
use std::sync::{Arc, Mutex, mpsc};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{DEFAULT_GUI_FONT, GetStockObject};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{PCWSTR, w};

pub const MSG_COMPLETE: u32 = WM_APP + 0x12E;
pub const MSG_PICK: u32 = WM_APP + 0x12F;
const MAX_SUGGESTIONS: usize = 8;
const ROW_DIP: f32 = 23.0;
const TYPED_PATHS: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\TypedPaths");
static TYPED_PATHS_LOCK: Mutex<()> = Mutex::new(());

pub struct Addresses {
    popup: Option<DropDown>,
    worker: Option<Completion>,
    request: usize,
}

impl Addresses {
    pub fn new() -> Self {
        Self { popup: None, worker: None, request: 0 }
    }

    pub fn close(&mut self) -> bool {
        self.request = self.request.wrapping_add(1);
        self.popup.take().is_some()
    }

    pub fn history(&mut self, owner: HWND, scale: f32, width: f32) {
        if !self.close() {
            self.show(owner, scale, width, read_history());
        }
    }

    pub fn changed(&mut self, owner: HWND, text: String) {
        self.close();
        if completion_query(&text).is_none() {
            return;
        }
        if self.worker.is_none() {
            self.worker = Completion::new(owner).ok();
        }
        if let Some(worker) = &self.worker {
            let _ = worker.send.send((self.request, text));
        }
    }

    pub fn complete(&mut self, owner: HWND, scale: f32, width: f32) {
        let response = self.worker.as_ref().and_then(|w| w.result.lock().unwrap().take());
        if let Some((_, paths)) = response.filter(|(request, _)| *request == self.request) {
            self.show(owner, scale, width, paths);
        }
    }

    pub fn step(&mut self, down: bool) -> bool {
        let Some(popup) = &self.popup else { return false };
        let index = popup.current().map_or_else(
            || if down { 0 } else { popup.paths.len() - 1 },
            |i| if down { (i + 1).min(popup.paths.len() - 1) } else { i.saturating_sub(1) },
        );
        unsafe { SendMessageW(popup.hwnd, LB_SETCURSEL, Some(WPARAM(index)), None) };
        true
    }

    pub fn selected(&self) -> Option<&str> {
        let popup = self.popup.as_ref()?;
        popup.paths.get(popup.current()?).map(String::as_str)
    }

    pub fn pick(&self, hwnd: usize, index: usize) -> Option<&str> {
        let popup = self.popup.as_ref().filter(|popup| popup.hwnd.0 as usize == hwnd)?;
        popup.paths.get(index).map(String::as_str)
    }

    pub fn place(&self, owner: HWND, scale: f32, width: f32) {
        if let Some(popup) = &self.popup {
            popup.place(owner, scale, width);
        }
    }

    fn show(&mut self, owner: HWND, scale: f32, width: f32, paths: Vec<String>) {
        if !paths.is_empty() {
            self.popup = DropDown::new(owner, scale, width, paths).ok();
        }
    }
}

struct DropDown {
    hwnd: HWND,
    paths: Vec<String>,
}

impl DropDown {
    fn new(owner: HWND, scale: f32, width: f32, paths: Vec<String>) -> windows_core::Result<Self> {
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("LISTBOX"), None,
                WS_POPUP | WS_BORDER | WS_VSCROLL | WINDOW_STYLE(LBS_NOINTEGRALHEIGHT as u32),
                0, 0, 0, 0, Some(owner), None, None, None,
            )?;
            let popup = Self { hwnd, paths };
            if !SetWindowSubclass(hwnd, Some(popup_input), 1, owner.0 as usize).as_bool() {
                return Err(windows_core::Error::empty());
            }
            let _ = SetWindowTheme(hwnd, w!("DarkMode_Explorer"), None);
            let font = GetStockObject(DEFAULT_GUI_FONT);
            SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), None);
            for path in &popup.paths {
                let path = shelldata::wide(path);
                SendMessageW(hwnd, LB_ADDSTRING, None, Some(LPARAM(path.as_ptr() as isize)));
            }
            popup.place(owner, scale, width);
            Ok(popup)
        }
    }

    fn place(&self, owner: HWND, scale: f32, width: f32) {
        let mut origin = POINT {
            x: (layout::ADDR_X * scale).round() as i32,
            y: ((layout::BOX_TOP + layout::BOX_H) * scale).round() as i32,
        };
        let w = ((layout::search_left(width) - layout::ADDR_X - 8.0) * scale).round() as i32;
        let row = (ROW_DIP * scale).round() as i32;
        let h = row * self.paths.len().min(MAX_SUGGESTIONS) as i32 + 2;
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
        unsafe { let _ = DestroyWindow(self.hwnd); }
    }
}

unsafe extern "system" fn popup_input(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, owner: usize) -> LRESULT {
    unsafe {
        match msg {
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

type Reply = (usize, Vec<String>);
struct Completion {
    send: mpsc::Sender<(usize, String)>,
    result: Arc<Mutex<Option<Reply>>>,
}

impl Completion {
    fn new(owner: HWND) -> std::io::Result<Self> {
        let (send, receive) = mpsc::channel::<(usize, String)>();
        let result = Arc::new(Mutex::new(None));
        let reply = result.clone();
        let owner = owner.0 as usize;
        std::thread::Builder::new().name("files-address".into()).spawn(move || {
            while let Ok(first) = receive.recv() {
                let (request, text) = receive.try_iter().last().unwrap_or(first);
                let paths = suggestions(&text);
                *reply.lock().unwrap() = Some((request, paths));
                unsafe { let _ = PostMessageW(Some(HWND(owner as _)), MSG_COMPLETE, WPARAM(0), LPARAM(0)); }
            }
        })?;
        Ok(Self { send, result })
    }
}

fn suggestions(text: &str) -> Vec<String> {
    let Some((parent, prefix)) = completion_query(text) else { return Vec::new() };
    let Ok(items) = std::fs::read_dir(parent) else { return Vec::new() };
    let prefix = prefix.to_lowercase();
    let mut paths: Vec<_> = items.flatten().filter_map(|item| {
        let name = item.file_name().into_string().ok()?;
        name.to_lowercase().starts_with(&prefix).then(|| format!("{parent}{name}"))
    }).take(256).collect();
    paths.sort_unstable_by_key(|path| path.to_lowercase());
    paths.truncate(MAX_SUGGESTIONS);
    paths
}

fn read_history() -> Vec<String> {
    (1..=HISTORY_LIMIT).filter_map(|index| {
        let name = shelldata::wide(&format!("url{index}"));
        let name = PCWSTR(name.as_ptr());
        let mut size = 0u32;
        unsafe { RegGetValueW(HKEY_CURRENT_USER, TYPED_PATHS, name, RRF_RT_REG_SZ, None, None, Some(&mut size)) }
            .ok().ok()?;
        let mut buffer = vec![0u16; size as usize / 2];
        unsafe { RegGetValueW(HKEY_CURRENT_USER, TYPED_PATHS, name, RRF_RT_REG_SZ, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size)) }
            .ok().ok()?;
        let text = String::from_utf16_lossy(&buffer[..buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len())]);
        (!text.is_empty()).then_some(text)
    }).collect()
}

pub fn record(path: String) {
    let _guard = TYPED_PATHS_LOCK.lock().unwrap();
    let mut history = read_history();
    remember(&mut history, path);
    let mut key = HKEY::default();
    unsafe {
        if RegCreateKeyExW(HKEY_CURRENT_USER, TYPED_PATHS, None, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut key, None).is_err() {
            return;
        }
        for (index, path) in history.iter().enumerate() {
            let name = shelldata::wide(&format!("url{}", index + 1));
            let data = shelldata::wide(path);
            let data = std::slice::from_raw_parts(data.as_ptr().cast(), size_of_val(data.as_slice()));
            let _ = RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_SZ, Some(data));
        }
        // A pre-existing duplicate or a sparse list can leave entries beyond the rewritten list.
        for index in (history.len() + 1)..=HISTORY_LIMIT {
            let name = shelldata::wide(&format!("url{index}"));
            let _ = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
        }
        let _ = RegCloseKey(key);
    }
}
