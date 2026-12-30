//! Each Files window has its own STA for native view calls. The bus thread dispatches jobs.

use super::opening::{Opening, Origin, Watch};
use super::{frame, gfx, inbox::{Inbox, Receiver}, log, place, shell, shellwindows, ui_language};
use crate::placement::Placement;
use crate::start_folder::StartFolder;
use shell::Pidl;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::UI::Shell::ILIsEqual;
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum Destination {
    Start(StartFolder),
    Path(String, bool),
    Folder(Pidl),
}

pub struct Open {
    pub destination: Destination,
    pub placement: Placement,
    pub requested: Instant,
    pub queued_ms: u32,
}

enum Job {
    Show(Open),
    Close,
}

#[derive(Clone)]
struct Window {
    inbox: Arc<Inbox<Job>>,
    ready: Arc<AtomicBool>,
    folder: Arc<Mutex<Option<String>>>,
    spare_for: Option<StartFolder>,
}

struct Sessions {
    open: Vec<Window>,
    spare: Option<Window>,
    offset: u8,
    closing: bool,
}

pub struct Windows {
    cmd: isize,
    sessions: Mutex<Sessions>,
}

thread_local! {
    static OWNER: RefCell<Weak<Windows>> = const { RefCell::new(Weak::new()) };
}

pub fn open_folder(place: Pidl, at: Option<(i32, i32)>) {
    OWNER.with(|owner| {
        if let Some(owner) = owner.borrow().upgrade() {
            let placement = at.map_or_else(|| Placement::Center(Some(place::launch_monitor())), |(x, y)| Placement::At(x, y));
            owner.open(Open { destination: Destination::Folder(place), placement, requested: Instant::now(), queued_ms: 0 });
        }
    });
}

impl Windows {
    pub fn new(cmd: HWND) -> Arc<Self> {
        Arc::new(Self {
            cmd: cmd.0 as isize,
            sessions: Mutex::new(Sessions { open: Vec::new(), spare: None, offset: 0, closing: false }),
        })
    }

    pub fn prewarm(self: &Arc<Self>) {
        let start = shell::start_folder();
        let mut state = self.sessions.lock().unwrap();
        if state.closing || state.spare.as_ref().is_some_and(|spare| {
            spare.spare_for == Some(start) && !spare.inbox.closed()
        }) {
            return;
        }
        state.retire_spare();
        let at = state.position();
        state.spare = self.spawn(at, None, Some(start));
    }

    pub fn open(self: &Arc<Self>, request: Open) -> bool {
        let mut state = self.sessions.lock().unwrap();
        if state.closing {
            return false;
        }
        state.open.retain(|window| !window.inbox.closed());
        let mut request = request;
        let start = match request.destination {
            Destination::Start(start) => Some(start),
            Destination::Path(..) | Destination::Folder(_) => None,
        };
        if start.is_some() && state.spare.as_ref().is_some_and(|spare| spare.spare_for != start) {
            state.retire_spare();
        }
        // Any centered or explicit-point open (Win+E, desktop folder click, Show in folder, Ctrl+N)
        // can reuse the ready spare, avoiding thread, HWND, DComp, DWrite, and ExplorerBrowser init.
        if !matches!(request.placement, Placement::Restored)
            && let Some(spare) = state.spare.take_if(|spare| {
                spare.spare_for.is_some_and(|on| on.serves(spare.ready.load(Ordering::Acquire), start))
            })
        {
            match spare.inbox.try_send(Job::Show(request)) {
                Ok(()) => {
                    state.open.push(spare);
                    drop(state);
                    let _ = unsafe { PostMessageW(Some(HWND(self.cmd as _)), super::MSG_REARM_SPARE, WPARAM(0), LPARAM(0)) };
                    return true;
                }
                Err(Job::Show(returned)) => request = returned,
                Err(Job::Close) => unreachable!(),
            }
        }
        let cascade = state.position();
        let at = request.placement.origin(cascade);
        if let Some(window) = self.spawn(at, Some(request), None) {
            state.open.push(window);
        }
        false
    }

    fn prune_closed(&self) {
        if let Ok(mut state) = self.sessions.lock() {
            state.open.retain(|window| !window.inbox.closed());
        }
    }

    pub fn folders_for_reload(&self) -> Vec<String> {
        let mut state = self.sessions.lock().unwrap();
        state.closing = true;
        state.open.iter().filter(|window| !window.inbox.closed())
            .filter_map(|window| window.folder.lock().unwrap().clone()).collect()
    }

    pub fn shutdown(&self) {
        let mut state = self.sessions.lock().unwrap();
        state.closing = true;
        state.retire_spare();
        for window in state.open.drain(..) {
            window.inbox.stop(Job::Close);
        }
    }

    fn spawn(self: &Arc<Self>, at: (i32, i32), request: Option<Open>, spare_for: Option<StartFolder>) -> Option<Window> {
        let window = Window {
            inbox: Arc::new(Inbox::default()),
            ready: Arc::new(AtomicBool::new(false)),
            folder: Arc::new(Mutex::new(None)),
            spare_for,
        };
        let worker = window.clone();
        let owner = Arc::downgrade(self);
        let cmd = self.cmd;
        if let Err(error) = std::thread::Builder::new().name("files-view".into()).spawn(move || {
            run(owner, cmd, worker, request, at);
        }) {
            log::line(&format!("could not start a Files view thread: {error}"));
            return None;
        }
        Some(window)
    }
}

impl Sessions {
    fn retire_spare(&mut self) {
        if let Some(spare) = self.spare.take() {
            spare.inbox.stop(Job::Close);
        }
    }

    fn position(&mut self) -> (i32, i32) {
        let n = i32::from(self.offset);
        self.offset = (self.offset + 1) % 6;
        (60 + 28 * n, 30 + 28 * n)
    }
}

struct Ole;

impl Drop for Ole {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

struct PruneOnExit(Weak<Windows>);

impl Drop for PruneOnExit {
    fn drop(&mut self) {
        if let Some(owner) = self.0.upgrade() {
            owner.prune_closed();
        }
    }
}

fn run(owner: Weak<Windows>, cmd: isize, window: Window, request: Option<Open>, at: (i32, i32)) {
    let _prune = PruneOnExit(owner.clone());
    let jobs = window.inbox.attach();
    OWNER.with(|slot| *slot.borrow_mut() = owner.clone());
    let unserved = serve(cmd, &window, &jobs, request, at);
    if window.spare_for.is_none() {
        return;
    }
    // A spare that could not be prepared may have been asked for meanwhile: a new window takes over.
    let unserved = unserved.or_else(|| jobs.close().into_iter().find_map(|job| match job {
        Job::Show(request) => Some(request),
        Job::Close => None,
    }));
    if let Some((request, owner)) = unserved.zip(owner.upgrade()) {
        log::line("the window being prepared failed: opening a new one");
        owner.open(request);
    }
}

/// One window, from its creation to its end. Returns the request of a spare that cannot take it.
fn serve(cmd: isize, window: &Window, jobs: &Receiver<Job>, request: Option<Open>, at: (i32, i32)) -> Option<Open> {
    if window.inbox.closed() {
        return None;
    }
    if let Err(error) = unsafe { OleInitialize(None) } {
        log::line(&format!("Files view OLE initialization failed: {error}"));
        return None;
    }
    let _ole = Ole;
    let start = Instant::now();
    // A blocking provider can only delay its own window.
    let spare = window.spare_for.map(Destination::Start);
    let destination = request.as_ref().map(|request| &request.destination).or(spare.as_ref())?;
    let (mut place, selection, mut label) = resolve(destination)?;
    if window.inbox.closed() {
        return None;
    }
    let mut _announced = request.as_ref().map(|_| shellwindows::announce(&place));
    let sh = match gfx::Shared::new() {
        Ok(sh) => sh,
        Err(error) => {
            log::line(&format!("Files view graphics initialization failed: {error}"));
            return None;
        }
    };
    frame::init(sh, crate::text::for_language(&ui_language()), HWND(cmd as _));
    let hwnd = match frame::create(&place, at.0, at.1, window.folder.clone()) {
        Ok(hwnd) => hwnd,
        Err(error) => {
            log::line(&format!("opening {label:?} failed: {error}"));
            frame::clear_thread();
            return None;
        }
    };
    if let Some(request) = &request {
        frame::set_opened(hwnd, request.requested);
    }
    if let Some(item) = selection {
        frame::select_after(hwnd, item);
    }
    let mut origin = Origin::New;
    let mut pending = request;
    let mut unserved = None;
    let mut prepared = false;
    let mut watch: Option<Watch> = None;
    let mut msg = MSG::default();
    loop {
        match jobs.next() {
            Some(Job::Show(request)) => {
                // The key press ends the warm-up where it is: what is done is done.
                if watch.take().is_some_and(|watch| watch.is_spare()) {
                    frame::rest(hwnd);
                }
                let Some((target, selection, next_label)) = resolve(&request.destination) else { break };
                label = next_label;
                let same = unsafe { ILIsEqual(place.as_ptr(), target.as_ptr()) }.as_bool();
                if !prepared {
                    if !same {
                        // The folder moved since: a browser in its first navigation takes no other.
                        unserved = Some(request);
                        break;
                    }
                    origin = Origin::Joined;
                    _announced = Some(shellwindows::announce(&target));
                    frame::set_opened(hwnd, request.requested);
                    pending = Some(request);
                } else {
                    origin = Origin::Prepared;
                    // The Shell can consider two ID lists for the same known folder equal even
                    // after redirection. Compare the path the hidden browser actually completed.
                    let target_path = target.item().ok().and_then(|item| shell::fs_path(&item));
                    let prepared_path = frame::location(hwnd).and_then(|(path, _)| path);
                    if same && prepared_path == target_path {
                        frame::restore_panes(hwnd);
                        if let Some(item) = selection {
                            frame::select_after(hwnd, item);
                        }
                        watch = Some(Watch::opening(Opening::show(hwnd, &target, &label, &request, origin)));
                        if window.spare_for == Some(StartFolder::ThisPc) {
                            shell::free_space_changed();
                        }
                    } else {
                        _announced = Some(shellwindows::announce(&target));
                        if !frame::retarget_spare(hwnd, &target, selection, request.requested) {
                            break;
                        }
                        place = target;
                        pending = Some(request);
                        prepared = false;
                    }
                }
            }
            Some(Job::Close) => break,
            None => {}
        }
        if !prepared {
            match frame::prepare(hwnd) {
                frame::Preparation::Waiting => {}
                frame::Preparation::Failed => {
                    if origin == Origin::Joined {
                        unserved = pending.take();
                    }
                    break;
                }
                frame::Preparation::Ready => {
                    prepared = true;
                    if let Some(request) = pending.take() {
                        watch = Some(Watch::opening(Opening::show(hwnd, &place, &label, &request, origin)));
                        _announced = None;
                    } else {
                        window.ready.store(true, Ordering::Release);
                        log::line(&format!("{label} spare prepared in {:.1} ms", start.elapsed().as_secs_f64() * 1000.0));
                        watch = Some(Watch::warm(hwnd));
                    }
                }
            }
        }
        if unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 <= 0 {
            break;
        }
        if !frame::browser_history(&msg) && !frame::middle_click(&msg) && !frame::wheel_zoom(&msg) && !frame::accelerator(&msg) {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if watch.as_mut().is_some_and(|watch| watch.saw(&msg, hwnd)) && let Some(watch) = watch.take() {
            if watch.is_spare() {
                frame::rest(hwnd);
            } else {
                // SAFETY: a message to the command window; the next spare waits for this window.
                let _ = unsafe { PostMessageW(Some(HWND(cmd as _)), super::MSG_REARM_SPARE, WPARAM(1), LPARAM(0)) };
            }
            watch.report(&label, true);
        }
    }
    if let Some(watch) = watch {
        watch.report(&label, false);
    }
    frame::clear_thread();
    unserved
}

fn resolve(destination: &Destination) -> Option<(Pidl, Option<Pidl>, String)> {
    match destination {
        Destination::Start(start) => {
            let folder = shell::open_start_folder(*start)?;
            let label = match start {
                StartFolder::Home => "Home",
                StartFolder::ThisPc => "This PC",
                StartFolder::Downloads => "Downloads",
            };
            Some((folder, None, label.into()))
        }
        Destination::Folder(folder) => Some((folder.clone(), None, folder.display())),
        Destination::Path(path, select) => {
            let item = match Pidl::parse_result(path) {
                Ok(item) => item,
                Err(error) => {
                    log::line(&format!("open {path:?}: navigation failed (HRESULT {:#010x}): {error}", error.code().0 as u32));
                    return None;
                }
            };
            let parent = (*select || !item.is_folder()).then(|| item.parent()).flatten();
            let (folder, selection) = parent.map_or_else(|| (item.clone(), None), |folder| (folder, Some(item.clone())));
            Some((folder, selection, path.clone()))
        }
    }
}
