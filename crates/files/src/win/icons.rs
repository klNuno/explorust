//! Fetches 16 px folder icons off the window thread and keeps a bounded per-frame PIDL cache so
//! Back, Forward, and repeated folders never block navigation on shell icon extraction.

use super::{log, shell::{self, Pidl}};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, mpsc};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const MSG_ICON: u32 = WM_APP + 0x132;
const CACHE_LIMIT: usize = 64;

pub struct Ready {
    pub tab: usize,
    pub place: Pidl,
    pub image: (u32, u32, Vec<u8>),
}

pub struct Worker {
    send: mpsc::Sender<(usize, Pidl)>,
    ready: Arc<Mutex<Vec<Ready>>>,
}

impl Worker {
    pub fn new(hwnd: HWND) -> std::io::Result<Self> {
        let (send, recv) = mpsc::channel::<(usize, Pidl)>();
        let ready = Arc::new(Mutex::new(Vec::new()));
        let out = Arc::clone(&ready);
        let hwnd = hwnd.0 as isize;
        std::thread::Builder::new().name("files-icons".into()).spawn(move || {
            let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok();
            if let Err(error) = &com {
                log::line(&format!("Files icon worker COM init failed: {error}"));
            }
            while let Ok(first) = recv.recv() {
                // Keep only the latest requested place per tab when navigating rapidly.
                let mut latest: Vec<(usize, Pidl)> = vec![first];
                for (tab, place) in recv.try_iter() {
                    if let Some(slot) = latest.iter_mut().find(|(t, _)| *t == tab) {
                        slot.1 = place;
                    } else {
                        latest.push((tab, place));
                    }
                }
                if com.is_err() {
                    continue;
                }
                let mut posted = false;
                for (tab, place) in latest {
                    let Some(item) = place.item().ok() else { continue };
                    let Some(image) = shell::icon(&item, 16) else { continue };
                    out.lock().unwrap().push(Ready { tab, place, image });
                    posted = true;
                }
                if posted {
                    let _ = unsafe { PostMessageW(Some(HWND(hwnd as _)), MSG_ICON, WPARAM(0), LPARAM(0)) };
                }
            }
            if com.is_ok() {
                unsafe { CoUninitialize() };
            }
        })?;
        Ok(Self { send, ready })
    }

    pub fn request(&self, tab: usize, place: Pidl) {
        let _ = self.send.send((tab, place));
    }

    pub fn take_all(&self) -> Vec<Ready> {
        std::mem::take(&mut *self.ready.lock().unwrap())
    }
}

/// Bounded FIFO cache of uploaded GPU bitmaps keyed by folder PIDL.
pub struct Cache<V> {
    map: HashMap<Pidl, V>,
    order: VecDeque<Pidl>,
}

impl<V> Default for Cache<V> {
    fn default() -> Self {
        Self { map: HashMap::new(), order: VecDeque::new() }
    }
}

impl<V> Cache<V> {
    pub fn get(&self, key: &Pidl) -> Option<&V> {
        self.map.get(key)
    }

    pub fn insert(&mut self, key: Pidl, value: V) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = value;
            return;
        }
        if self.order.len() >= CACHE_LIMIT && let Some(oldest) = self.order.pop_front() {
            self.map.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.map.insert(key, value);
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }
}
