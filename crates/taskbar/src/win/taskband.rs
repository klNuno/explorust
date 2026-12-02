//! The taskband side of `ITaskbarList3` (see `crate::taskband` for the messages): the bar window
//! is published as `TaskbandHWND` on `Shell_TrayWnd`, and the messages apps send it are turned
//! into per-window progress, overlay badges and tooltips.

use super::{log, trayhost};
use crate::taskband::{self as tb, Progress};
use crate::thumbbar as tbb;
use std::collections::HashMap;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::{SHLockShared, SHUnlockShared};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, MSGFLT_ALLOW, PostMessageW, RegisterWindowMessageW, SetPropW,
};
use windows_core::w;

/// What a message changed, for the bar.
pub enum Change {
    None,
    Redraw,
    /// A window's badge: its image at the overlay size, None to remove it.
    Overlay(isize, Option<shelldata::Image>),
    /// SetActiveAlt or ActivateTab: show this window as the active one.
    Active(isize),
    /// A window's thumbnail toolbar changed.
    ThumbBar(isize),
}

/// A window's thumbnail toolbar: its buttons, their icons by button id, and its image list.
#[derive(Clone, Default)]
pub struct ThumbBar {
    pub buttons: Vec<tbb::Button>,
    pub icons: HashMap<u32, shelldata::Image>,
    pub images: Vec<Option<shelldata::Image>>,
}

impl ThumbBar {
    /// A button's image: its own icon first, else its image list entry.
    pub fn image(&self, b: &tbb::Button) -> Option<&shelldata::Image> {
        self.icons.get(&b.id).or_else(|| self.images.get(b.bitmap? as usize)?.as_ref())
    }
}

#[derive(Default)]
pub struct Taskband {
    pub progress: HashMap<isize, Progress>,
    /// Windows with a badge, and its accessible description.
    pub overlays: HashMap<isize, String>,
    pub tooltips: HashMap<isize, String>,
    pub fullscreen: HashMap<isize, bool>,
    /// The badge images, kept to redraw them after a DPI or display change makes a new scene.
    pub images: HashMap<isize, shelldata::Image>,
    pub thumbbars: HashMap<isize, ThumbBar>,
    button_created: u32,
}

/// Overlay badge size in DIPs.
pub const OVERLAY: f32 = 16.0;

impl Taskband {
    /// Publishes `hwnd` as the taskband of `tray` and lets lower-integrity apps reach it.
    pub fn publish(tray: HWND, hwnd: HWND, shellhook: u32) -> Taskband {
        // SAFETY: a window property and message filters on our own windows.
        let ok = unsafe {
            for m in tb::ALL.into_iter().chain([shellhook]) {
                let _ = ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, None);
            }
            SetPropW(tray, w!("TaskbandHWND"), Some(HANDLE(hwnd.0))).is_ok()
        };
        // SAFETY: registers a message name.
        let button_created = unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) };
        log::line(&format!("taskband published on Shell_TrayWnd: {ok}, TaskbarButtonCreated {button_created:#x}"));
        Taskband { button_created, ..Default::default() }
    }

    /// Tells a window its button exists, as explorer does: apps wait for it before calling ITaskbarList3.
    pub fn button_created(&self, h: isize) {
        // SAFETY: posting to an app window; a stale handle only fails.
        let _ = unsafe { PostMessageW(Some(HWND(h as _)), self.button_created, WPARAM(0), LPARAM(0)) };
    }

    /// Forgets a window that is gone.
    pub fn forget(&mut self, h: isize) -> bool {
        let a = self.progress.remove(&h).is_some();
        let b = self.overlays.remove(&h).is_some();
        self.tooltips.remove(&h);
        self.fullscreen.remove(&h);
        self.images.remove(&h);
        self.thumbbars.remove(&h);
        a || b
    }

    /// Applies a message `read` took in.
    pub fn apply(&mut self, m: Incoming) -> Change {
        match m {
            Incoming::ProgressValue(h, v) => {
                let p = self.progress.entry(h).or_default();
                p.set_value(v);
                log::line(&format!("progress {h:#x}: {:?} {:.3}", p.state, p.value));
                Change::Redraw
            }
            Incoming::ProgressState(h, state) => {
                let p = self.progress.entry(h).or_default();
                p.set_state(state);
                log::line(&format!("progress {h:#x}: state {state:#x} = {:?}", p.state));
                if !p.shown() {
                    self.progress.remove(&h);
                }
                Change::Redraw
            }
            Incoming::Overlay(h, icon, img) => {
                log::line(&format!("overlay {h:#x}: icon {icon:#x}, {}", if img.is_some() { "drawn" } else { "removed" }));
                match &img {
                    Some(i) => {
                        self.overlays.entry(h).or_default();
                        self.images.insert(h, i.clone());
                    }
                    None => {
                        self.overlays.remove(&h);
                        self.images.remove(&h);
                    }
                }
                Change::Overlay(h, img)
            }
            Incoming::Text { tooltip, h, text } => {
                log::line(&format!("{} {h:#x}: [{text}]", if tooltip { "thumbnail tooltip" } else { "overlay text" }));
                if tooltip {
                    self.tooltips.insert(h, text);
                } else {
                    self.overlays.insert(h, text);
                }
                Change::None
            }
            Incoming::Clip(h, r) => {
                log::line(&format!("thumbnail clip {h:#x}: {}", r.unwrap_or_else(|| "none".into())));
                Change::None
            }
            Incoming::ThumbButtons { add, h, entries, icons } => {
                let Some(entries) = entries else {
                    log::line(&format!("thumbnail toolbar {} {h:#x}: unreadable block", if add { "add" } else { "update" }));
                    return Change::None;
                };
                let bar = self.thumbbars.entry(h).or_default();
                if add {
                    bar.buttons = tbb::add(&entries);
                    bar.icons.clear();
                } else if !tbb::update(&mut bar.buttons, &entries) {
                    log::line(&format!("thumbnail toolbar update {h:#x}: no matching button"));
                    return Change::None;
                }
                for (id, img) in icons {
                    match img {
                        Some(img) => bar.icons.insert(id, img),
                        None => bar.icons.remove(&id),
                    };
                }
                let list: Vec<String> = bar.buttons.iter().map(|b| format!("{}:{:#x}:{}", b.id, b.flags, b.tip)).collect();
                log::line(&format!("thumbnail toolbar {} {h:#x}: {} buttons [{}]", if add { "add" } else { "update" }, bar.buttons.len(), list.join(", ")));
                Change::ThumbBar(h)
            }
            Incoming::ThumbImages(h, images) => {
                log::line(&format!("thumbnail toolbar images {h:#x}: {}", images.as_ref().map_or("unreadable".into(), |i| format!("{} images", i.len()))));
                self.thumbbars.entry(h).or_default().images = images.unwrap_or_default();
                Change::ThumbBar(h)
            }
            Incoming::Fullscreen(w, on) => {
                log::line(&format!("fullscreen {w:#x}: {on}"));
                self.fullscreen.insert(w, on);
                Change::None
            }
            Incoming::ActiveAlt(h) => {
                log::line(&format!("active alt {h:#x}"));
                Change::Active(h)
            }
            Incoming::Tab(msg, wp, lp) => {
                log::line(&format!("tab message {msg:#x}: {wp:#x} {lp:#x}"));
                Change::None
            }
        }
    }
}

/// A taskband message with everything its sender owns copied out: the shared blocks and icon
/// copies are valid only until the send returns, while the bar may be busy in a call of its own
/// (an app's `ThumbBarAddButtons` arrives during the bar's own `WM_GETICON` to that app).
pub enum Incoming {
    ProgressValue(isize, u32),
    ProgressState(isize, u32),
    Overlay(isize, isize, Option<shelldata::Image>),
    Text { tooltip: bool, h: isize, text: String },
    Clip(isize, Option<String>),
    ThumbButtons { add: bool, h: isize, entries: Option<Vec<tbb::Entry>>, icons: Vec<(u32, Option<shelldata::Image>)> },
    ThumbImages(isize, Option<Vec<Option<shelldata::Image>>>),
    Fullscreen(isize, bool),
    ActiveAlt(isize),
    Tab(u32, usize, isize),
}

impl Incoming {
    /// The window the message is about (tabs: 0, they are only logged).
    pub fn window(&self) -> isize {
        match self {
            Incoming::ProgressValue(h, _)
            | Incoming::ProgressState(h, _)
            | Incoming::Overlay(h, _, _)
            | Incoming::Text { h, .. }
            | Incoming::Clip(h, _)
            | Incoming::ThumbButtons { h, .. }
            | Incoming::ThumbImages(h, _)
            | Incoming::Fullscreen(h, _)
            | Incoming::ActiveAlt(h) => *h,
            Incoming::Tab(..) => 0,
        }
    }
}

/// Reads a taskband message while its sender waits; None when `msg` is not one. `overlay_px` is
/// the badge and button icon size.
pub fn read(msg: u32, wp: WPARAM, lp: LPARAM, overlay_px: i32) -> Option<Incoming> {
    let h = wp.0 as isize;
    Some(match msg {
        tb::MSG_PROGRESS_VALUE => Incoming::ProgressValue(h, lp.0 as u32),
        tb::MSG_PROGRESS_STATE => Incoming::ProgressState(h, lp.0 as u32),
        tb::MSG_OVERLAY => Incoming::Overlay(h, lp.0, trayhost::icon_image(lp.0, overlay_px)),
        tb::MSG_OVERLAY_TEXT | tb::MSG_TOOLTIP => Incoming::Text { tooltip: msg == tb::MSG_TOOLTIP, h, text: shared_string(lp.0).unwrap_or_default() },
        tb::MSG_CLIP => Incoming::Clip(
            h,
            shared_bytes(lp.0, 16).filter(|b| b.len() >= 16).map(|b| {
                let i = |k: usize| i32::from_le_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]);
                format!("{},{} {},{}", i(0), i(4), i(8), i(12))
            }),
        ),
        tb::MSG_THUMB_ADD | tb::MSG_THUMB_UPDATE => {
            let entries = shared_bytes(lp.0, 4 + tbb::MAX_BUTTONS * tbb::ENTRY).and_then(|b| tbb::parse(&b));
            // A handle that crossed processes keeps its low 32 bits, sign-extended.
            let icons = entries
                .iter()
                .flatten()
                .filter(|e| e.mask & tbb::THB_ICON != 0)
                .map(|e| (e.id, trayhost::icon_image(e.icon as i32 as isize, overlay_px)))
                .collect();
            Incoming::ThumbButtons { add: msg == tb::MSG_THUMB_ADD, h, entries, icons }
        }
        tb::MSG_THUMB_IMAGES => Incoming::ThumbImages(h, read_image_list(lp.0, overlay_px)),
        tb::MSG_FULLSCREEN => Incoming::Fullscreen(lp.0, wp.0 != 0),
        tb::MSG_ACTIVE_ALT => Incoming::ActiveAlt(lp.0),
        tb::MSG_REGISTER_TAB | tb::MSG_UNREGISTER_TAB | tb::MSG_TAB_ORDER | tb::MSG_TAB_ACTIVE | tb::MSG_TAB_PROPERTIES => Incoming::Tab(msg, wp.0, lp.0),
        _ => return None,
    })
}

/// Up to `max` bytes of an `SHAllocShared` block sent to us, bounded by its mapping.
fn shared_bytes(handle: isize, max: usize) -> Option<Vec<u8>> {
    if handle == 0 {
        return None;
    }
    // SAFETY: the handle was duplicated into this process by SHAllocShared for this message; the
    // read is bounded by the mapped region's size, and the view is unlocked before returning.
    unsafe {
        let p = SHLockShared(HANDLE(handle as _), GetCurrentProcessId());
        if p.is_null() {
            return None;
        }
        let mut mbi = MEMORY_BASIC_INFORMATION::default();
        let n = if VirtualQuery(Some(p), &mut mbi, size_of::<MEMORY_BASIC_INFORMATION>()) != 0 {
            (mbi.RegionSize - (p as usize - mbi.BaseAddress as usize)).min(max)
        } else {
            0
        };
        let out = std::slice::from_raw_parts(p as *const u8, n).to_vec();
        let _ = SHUnlockShared(p);
        Some(out)
    }
}

/// The images of a ThumbBarSetImageList block at `px` square.
fn read_image_list(handle: isize, px: i32) -> Option<Vec<Option<shelldata::Image>>> {
    use windows::Win32::UI::Controls::{ILD_TRANSPARENT, ImageList_Destroy, ImageList_GetIcon, ImageList_GetImageCount, ImageList_Read};
    use windows::Win32::UI::Shell::SHCreateMemStream;
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;
    let head = shared_bytes(handle, 4)?;
    let n = u32::from_le_bytes(head.get(..4)?.try_into().ok()?) as usize;
    let block = shared_bytes(handle, 4 + n.min(16 << 20))?;
    let stream = tbb::image_stream(&block)?;
    // SAFETY: an image list read from a memory stream we own, its icons copied then destroyed.
    unsafe {
        let ims = SHCreateMemStream(Some(stream))?;
        let list = ImageList_Read(&ims);
        if list.is_invalid() {
            return None;
        }
        let images = (0..ImageList_GetImageCount(list))
            .map(|i| {
                let icon = ImageList_GetIcon(list, i, ILD_TRANSPARENT);
                let img = trayhost::icon_image(icon.0 as isize, px);
                if !icon.is_invalid() {
                    let _ = DestroyIcon(icon);
                }
                img
            })
            .collect();
        let _ = ImageList_Destroy(Some(list));
        Some(images)
    }
}

fn shared_string(handle: isize) -> Option<String> {
    let b = shared_bytes(handle, 8192)?;
    let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(tb::wide_string(&units))
}
