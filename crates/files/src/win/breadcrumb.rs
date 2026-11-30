//! Folder targets for the address bar's breadcrumb menus.

use super::{inbox::Inbox, log, menus, shell::{self, Pidl}};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const MSG_CHILDREN: u32 = WM_APP + 0x130;
type Entries = Vec<(String, Pidl)>;

struct Request {
    tab: usize,
    generation: usize,
    parent: Pidl,
}

pub struct Reply {
    pub tab: usize,
    pub generation: usize,
    pub entries: Entries,
}

pub struct Worker {
    requests: Arc<Inbox<Option<Request>>>,
    reply: Arc<Mutex<Option<Reply>>>,
}

impl Worker {
    pub fn new(hwnd: HWND) -> std::io::Result<Self> {
        let requests = Arc::new(Inbox::default());
        let reply = Arc::new(Mutex::new(None));
        let input = requests.clone();
        let output = reply.clone();
        let hwnd = hwnd.0 as usize;
        std::thread::Builder::new().name("files-breadcrumb".into())
            .spawn(move || enumerate(HWND(hwnd as _), &input, &output))?;
        Ok(Self { requests, reply })
    }

    pub fn submit(&self, tab: usize, generation: usize, parent: Pidl) {
        self.requests.replace_pending(Some(Request { tab, generation, parent }));
    }

    pub fn take(&self) -> Option<Reply> {
        self.reply.lock().unwrap().take()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.requests.stop(None);
    }
}

fn enumerate(hwnd: HWND, requests: &Inbox<Option<Request>>, output: &Mutex<Option<Reply>>) {
    let receiver = requests.attach();
    if let Err(error) = unsafe { OleInitialize(None) } {
        log::line(&format!("Files breadcrumb OLE initialization failed: {error}"));
        return;
    }
    let mut msg = MSG::default();
    'pump: loop {
        while let Some(request) = receiver.next() {
            let Some(request) = request else { break 'pump };
            let entries = children(&request.parent);
            if !requests.closed() {
                *output.lock().unwrap() = Some(Reply { tab: request.tab, generation: request.generation, entries });
                let _ = unsafe { PostMessageW(Some(hwnd), MSG_CHILDREN, WPARAM(0), LPARAM(0)) };
            }
        }
        unsafe {
            if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    unsafe { OleUninitialize() };
}

fn children(parent: &Pidl) -> Entries {
    let Ok(item) = parent.item() else { return Vec::new() };
    unsafe {
        let Ok(folder) = item.BindToHandler::<_, IShellFolder>(None, &BHID_SFObject) else { return Vec::new() };
        let mut enumerator = None;
        if folder.EnumObjects(HWND::default(), SHCONTF_FOLDERS.0 as u32, &mut enumerator).is_err() {
            return Vec::new();
        }
        let Some(enumerator) = enumerator else { return Vec::new() };
        let mut children = Vec::new();
        loop {
            let mut ids = [std::ptr::null_mut(); 1];
            let mut fetched = 0;
            if enumerator.Next(&mut ids, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let item = SHCreateItemWithParent::<_, IShellItem>(Some(parent.as_ptr()), &folder, ids[0]);
            CoTaskMemFree(Some(ids[0].cast()));
            if let Ok(item) = item {
                let label = shell::name(&item, SIGDN_NORMALDISPLAY);
                if !label.is_empty() && let Some(id) = Pidl::of(&item) {
                    children.push((label, id));
                }
            }
        }
        children.sort_by_cached_key(|(label, _)| label.to_lowercase());
        children
    }
}

pub fn choose(hwnd: HWND, entries: &[(String, Pidl)], at: POINT) -> Option<&Pidl> {
    let labels: Vec<_> = entries.iter().map(|(label, _)| label.replace('&', "&&")).collect();
    let items: Vec<_> = labels.iter().enumerate().map(|(i, label)| (i as u32 + 1, label.as_str(), false)).collect();
    if items.is_empty() {
        return None;
    }
    let pick = menus::popup(hwnd, &items, at).checked_sub(1)? as usize;
    entries.get(pick).map(|(_, folder)| folder)
}
