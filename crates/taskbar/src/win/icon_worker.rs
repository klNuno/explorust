//! Offloads unpinned button icon reads, HSHELL_REDRAW WM_GETICON probes, and jump list
//! disk/COM reads away from the taskbar's message loop so a hung app or slow shell handler
//! never stalls hover, drag, paint, or tray replies.

use super::actions::Launch;
use super::{jumplist, log, menu, trayhost, window_icon};
use crate::{icon_order, jump};
use shelldata::{Image, items};
use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::mpsc;
use std::thread;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows_core::{PCWSTR, w};

pub const MESSAGE: u32 = WM_APP + 16;

pub struct IconRequest {
    pub key: String,
    pub id: String,
    pub window: Option<isize>,
    pub exe: String,
    pub px: i32,
}

pub struct IconResult {
    pub key: String,
    pub window: Option<isize>,
    pub px: i32,
    pub image: Option<Image>,
    pub source: Option<icon_order::Source>,
    pub ms: u128,
}

pub struct ProbeResult {
    pub window: isize,
    pub key: String,
    pub icon: isize,
}

/// Thread-safe data for one jump list entry; its COM object stays on the STA worker.
pub struct JumpItem {
    pub path: String,
    pub launch: Launch,
}

pub struct JumpRequest {
    pub seq: u64,
    pub slot: usize,
    pub keyboard: bool,
    pub owner: isize,
    /// The foreground window when the list was asked for ([`jump::moved_on`]).
    pub front: isize,
    pub x: i32,
    pub y: i32,
    pub key: String,
    pub app_key: String,
    pub id: String,
    pub exe: String,
    pub pinned_name: Option<String>,
    pub pinned_to_bar: bool,
    pub windows: usize,
    pub px: i32,
    pub pin_request: super::pin_changes::Request,
}

pub struct JumpReady {
    pub seq: u64,
    pub slot: usize,
    pub keyboard: bool,
    pub owner: isize,
    pub front: isize,
    pub x: i32,
    pub y: i32,
    pub key: String,
    pub nodes: Vec<menu::Node>,
    pub items: Vec<JumpItem>,
    pub pinned: usize,
    pub pin_request: super::pin_changes::Request,
}

enum Job {
    Icon(IconRequest),
    Probe { window: isize, key: String },
    Jump(JumpRequest),
    JumpChange {
        seq: u64,
        index: usize,
        change: jumplist::Change,
        reload: Option<JumpRequest>,
    },
}

pub enum Reply {
    Icon(IconResult),
    Probe(ProbeResult),
    Jump(JumpReady),
}

pub struct Worker {
    jobs: mpsc::Sender<Job>,
    replies: mpsc::Receiver<Reply>,
    pending_icons: HashMap<(String, i32), Option<isize>>,
    pending_probes: HashSet<isize>,
    next_jump_seq: u64,
    latest_jump_seq: u64,
}

impl Worker {
    pub fn start(hwnd: HWND) -> io::Result<Self> {
        let (jobs, requests) = mpsc::channel::<Job>();
        let (tx, replies) = mpsc::channel::<Reply>();
        let bar = hwnd.0 as isize;
        thread::Builder::new().name("taskbar-io".into()).spawn(move || {
            // SAFETY: STA COM initialized for shell item / jump list reads on this worker only.
            let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let mut held_jump: Option<(u64, String, Vec<jumplist::Item>)> = None;
            for job in requests {
                let reply = match job {
                    Job::Icon(req) => Some(Reply::Icon(load_icon(req))),
                    Job::Probe { window, key } => {
                        let icon = window_icon::handle(HWND(window as _)).unwrap_or(0);
                        Some(Reply::Probe(ProbeResult { window, key, icon }))
                    }
                    Job::Jump(req) => {
                        let seq = req.seq;
                        let (ready, list_id, items) = load_jump(req);
                        held_jump = Some((seq, list_id, items));
                        Some(Reply::Jump(ready))
                    }
                    Job::JumpChange { seq, index, change, reload } => {
                        let changed = held_jump.as_ref().is_some_and(|(held_seq, list_id, items)| {
                            *held_seq == seq && items.get(index).is_some_and(|item| jumplist::change(list_id, item, change))
                        });
                        if changed && let Some(req) = reload {
                            let next_seq = req.seq;
                            let (ready, list_id, items) = load_jump(req);
                            held_jump = Some((next_seq, list_id, items));
                            Some(Reply::Jump(ready))
                        } else {
                            None
                        }
                    }
                };
                if let Some(reply) = reply {
                    if tx.send(reply).is_err() {
                        break;
                    }
                    // SAFETY: posts a wakeup with no borrowed data to the taskbar.
                    let _ = unsafe { PostMessageW(Some(HWND(bar as _)), MESSAGE, WPARAM(0), LPARAM(0)) };
                }
            }
            drop(held_jump);
            if com {
                // SAFETY: matches CoInitializeEx on this worker thread.
                unsafe { CoUninitialize() };
            }
        })?;
        Ok(Self {
            jobs,
            replies,
            pending_icons: HashMap::new(),
            pending_probes: HashSet::new(),
            next_jump_seq: 0,
            latest_jump_seq: 0,
        })
    }

    pub fn request_icon(&mut self, req: IconRequest) {
        let k = (req.key.clone(), req.px);
        if self.pending_icons.get(&k) == Some(&req.window) {
            return;
        }
        let win = req.window;
        if self.jobs.send(Job::Icon(req)).is_ok() {
            self.pending_icons.insert(k, win);
        }
    }

    pub fn probe_window_icon(&mut self, window: isize, key: String) {
        if !self.pending_probes.insert(window) {
            return;
        }
        if self.jobs.send(Job::Probe { window, key }).is_err() {
            self.pending_probes.remove(&window);
        }
    }

    pub fn request_jump(&mut self, mut req: JumpRequest) -> u64 {
        self.next_jump_seq += 1;
        let seq = self.next_jump_seq;
        req.seq = seq;
        self.latest_jump_seq = seq;
        let _ = self.jobs.send(Job::Jump(req));
        seq
    }

    pub fn request_jump_change(&mut self, seq: u64, index: usize, change: jumplist::Change, mut reload: Option<JumpRequest>) {
        if let Some(req) = reload.as_mut() {
            self.next_jump_seq += 1;
            req.seq = self.next_jump_seq;
            self.latest_jump_seq = req.seq;
        }
        let _ = self.jobs.send(Job::JumpChange { seq, index, change, reload });
    }

    pub fn cancel_jump(&mut self) {
        self.next_jump_seq += 1;
        self.latest_jump_seq = self.next_jump_seq;
    }

    pub fn receive(&mut self) -> Option<Reply> {
        while let Ok(reply) = self.replies.try_recv() {
            match &reply {
                Reply::Icon(r) => {
                    let k = (r.key.clone(), r.px);
                    if self.pending_icons.get(&k) == Some(&r.window) {
                        self.pending_icons.remove(&k);
                    }
                    return Some(reply);
                }
                Reply::Probe(p) => {
                    self.pending_probes.remove(&p.window);
                    return Some(reply);
                }
                Reply::Jump(j) => {
                    if j.seq != self.latest_jump_seq {
                        continue;
                    }
                    return Some(reply);
                }
            }
        }
        None
    }
}

fn load_icon(req: IconRequest) -> IconResult {
    let t = Instant::now();
    let aumid = !req.key.contains('\\');
    let found = icon_order::sources(false, aumid).iter().find_map(|&source| {
        match source {
            icon_order::Source::Pin => None,
            icon_order::Source::AppsFolder => {
                items::apps_folder_item(&req.id).and_then(|i| shelldata::icons::icon_for_item(&i, req.px))
            }
            icon_order::Source::Window => req
                .window
                .and_then(|h| window_icon::handle(HWND(h as _)))
                .and_then(|icon| trayhost::icon_image(icon, req.px)),
            icon_order::Source::Exe => shelldata::icons::icon_for_path(&req.exe, req.px),
        }
        .map(|image| (image, source))
    });
    let (image, source) = match found {
        Some((img, src)) => (Some(img), Some(src)),
        None => (None, None),
    };
    IconResult {
        key: req.key,
        window: req.window,
        px: req.px,
        image,
        source,
        ms: t.elapsed().as_millis(),
    }
}

fn reg_dword(path: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut len = 4u32;
    // SAFETY: reads a DWORD into a local.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, path, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut len)) }
        .ok()
        .ok()
        .map(|_| v)
}

fn load_jump(req: JumpRequest) -> (JumpReady, String, Vec<jumplist::Item>) {
    let t = Instant::now();
    let track_docs = reg_dword(w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"), w!("Start_TrackDocs")).unwrap_or(1) != 0;
    let list_id = if req.id.contains('\\') { jumplist::implicit_id(&req.exe) } else { req.id.clone() };
    let files = req.app_key.eq_ignore_ascii_case(crate::task_windows::EXPLORER_KEY);
    let sections = jumplist::sections(&list_id, req.px, track_docs, files);
    let icon = jumplist::app_icon(&req.id, &req.exe, req.px);
    let app = match req.pinned_name {
        Some(name) if !name.is_empty() => name,
        _ => jumplist::app_name(&req.id, &req.exe),
    };
    let input = jump::Input {
        app,
        sections: sections
            .iter()
            .map(|s| jump::Section { title: s.title.clone(), items: s.items.iter().map(|i| i.label.clone()).collect() })
            .collect(),
        pinned_to_bar: req.pinned_to_bar,
        windows: req.windows,
        end_task: reg_dword(w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings"), w!("TaskbarEndTask")).unwrap_or(0) != 0,
    };
    let pinned_items = sections.iter().filter(|s| s.title == jump::Title::Pinned).map(|s| s.items.len()).sum();
    let mut items: Vec<_> = sections.into_iter().flat_map(|s| s.items).collect();
    let bitmap = |image: Image| (image.width, image.height, image.to_premultiplied_bgra());
    let fr = menu::french();
    let mut row = |id: u32, l: String| match items.get_mut((id - jump::ID_ITEM) as usize).and_then(|item| item.icon.take()) {
        Some(image) => menu::Node::Icon(id, l, bitmap(image)),
        None => menu::Node::Item(id, l, '\u{E8A5}'),
    };
    let nodes = jump::build(&input, fr)
        .into_iter()
        .map(|e| match e {
            jump::Entry::Header(h) => menu::Node::Header(h),
            jump::Entry::Destination(id, l, pinned) => menu::Node::Destination(Box::new(row(id, l)), pinned),
            jump::Entry::Item(id, l) if id >= jump::ID_ITEM => row(id, l),
            jump::Entry::Item(id, l) if id == jump::ID_LAUNCH && icon.is_some() => {
                menu::Node::Icon(id, l, bitmap(icon.clone().expect("the app's icon")))
            }
            jump::Entry::Item(id, l) => {
                let glyph = match id {
                    jump::ID_LAUNCH => '\u{E8A7}',
                    jump::ID_UNPIN => '\u{E77A}',
                    jump::ID_PIN => '\u{E718}',
                    jump::ID_CLOSE => '\u{E711}',
                    jump::ID_END_TASK => '\u{E71A}',
                    _ => '\u{E8A7}',
                };
                menu::Node::Item(id, l, glyph)
            }
            jump::Entry::Separator => menu::Node::Separator,
        })
        .collect::<Vec<_>>();
    let send_items = items
        .iter()
        .map(|item| JumpItem { path: item.target.path.clone(), launch: item.launch() })
        .collect();
    log::line(&format!(
        "jump list {} {} (app id {list_id}): {} items, {} entries in {} ms",
        req.slot,
        req.app_key,
        items.len(),
        nodes.len(),
        t.elapsed().as_millis()
    ));
    let ready = JumpReady {
        seq: req.seq,
        slot: req.slot,
        keyboard: req.keyboard,
        owner: req.owner,
        front: req.front,
        x: req.x,
        y: req.y,
        key: req.key,
        nodes,
        items: send_items,
        pinned: pinned_items,
        pin_request: req.pin_request,
    };
    (ready, list_id, items)
}
