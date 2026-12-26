//! Filesystem and extension work on an operation STA per window. Only owned paths and PIDLs cross
//! the boundary so a provider cannot block by calling back through the view's COM apartment.

use super::{clipboard, inbox::Inbox, log, shell::{self, Pidl}};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, atomic::{AtomicUsize, Ordering}};
use std::time::Duration;
use windows::Win32::Foundation::{ERROR_TIMEOUT, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::UI::Shell::SHMultiFileProperties;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{Result, w};

pub const MSG_OPERATION: u32 = WM_APP + 0x12B;

pub enum Action {
    /// `text` as typed; `folder` is the one on screen, where a command runs.
    Address { text: String, folder: Option<String>, request: usize },
    RecordAddress(String),
    Delete { items: Vec<Pidl>, results: Option<usize> },
    Paste(PasteTarget, clipboard::Pending),
    NewFolder(Pidl, &'static str),
    Properties(Vec<Pidl>),
}

impl Action {
    fn mutates_files(&self) -> bool {
        matches!(self, Self::Delete { .. } | Self::Paste(..) | Self::NewFolder(..))
    }
}

pub enum Response {
    Address { tab: usize, request: usize, text: String, destination: Result<Pidl> },
    Refresh { tab: usize, folder: Pidl },
    Deleted { tab: usize, results: usize, items: Vec<Pidl> },
    ClipboardTimedOut,
}

struct Job {
    tab: usize,
    action: Action,
    mutation: Option<Mutation>,
}

struct Drain {
    sealed: bool,
    pending: usize,
}

static DRAIN: Mutex<Drain> = Mutex::new(Drain { sealed: false, pending: 0 });
static DRAINED: Condvar = Condvar::new();

// Clipboard tests submit mutations to the same process-wide queue that the drain test seals.
#[cfg(test)]
pub(super) static FILE_OPERATION_TEST_LOCK: Mutex<()> = Mutex::new(());

/// Lives from acceptance through execution, even when the submitting frame closes.
struct Mutation;

impl Mutation {
    fn accept() -> Option<Self> {
        let mut drain = DRAIN.lock().unwrap();
        if drain.sealed {
            return None;
        }
        drain.pending += 1;
        Some(Self)
    }
}

impl Drop for Mutation {
    fn drop(&mut self) {
        let mut drain = DRAIN.lock().unwrap();
        drain.pending -= 1;
        if drain.pending == 0 {
            DRAINED.notify_all();
        }
    }
}

fn seal_for_restart() -> MutexGuard<'static, Drain> {
    let mut drain = DRAIN.lock().unwrap();
    drain.sealed = true;
    if drain.pending != 0 {
        log::line(&format!("restart: waiting for {} accepted file operations", drain.pending));
    }
    drain
}

fn wait_for_pending(drain: MutexGuard<'_, Drain>) {
    drop(DRAINED.wait_while(drain, |state| state.pending != 0).unwrap());
    log::line("restart: accepted file operations finished");
}

/// Run outside all Files STAs so their message pumps keep servicing clipboard and operation calls.
pub fn drain_for_graphics_restart() {
    let drain = seal_for_restart();
    if drain.pending != 0 {
        wait_for_pending(drain);
    }
}

pub fn drain_for_reload(limit: Duration, graphics_lost: impl FnOnce() -> bool) -> bool {
    let drain = seal_for_restart();
    if drain.pending == 0 {
        return true;
    }
    let (mut drain, _) = DRAINED.wait_timeout_while(drain, limit, |state| state.pending != 0).unwrap();
    if drain.pending == 0 {
        log::line("restart: accepted file operations finished");
    } else if graphics_lost() {
        wait_for_pending(drain);
    } else {
        drain.sealed = false;
        return false;
    }
    true
}

pub struct Worker {
    pub id: usize,
    input: Arc<Inbox<Option<Job>>>,
    output: Arc<Mutex<Option<Vec<Response>>>>,
}

pub struct PasteDestination {
    tab: usize,
    target: PasteTarget,
    commands: isize,
    input: Arc<Inbox<Option<Job>>>,
}

#[derive(Clone)]
pub enum PasteTarget {
    Folder(Pidl),
    Selection(Pidl),
}

impl PasteDestination {
    pub fn submit(&self) {
        let Some(mutation) = Mutation::accept() else { return };
        let source = clipboard::snapshot(HWND(self.commands as _));
        if !self.input.send(Some(Job {
            tab: self.tab,
            action: Action::Paste(self.target.clone(), source),
            mutation: Some(mutation),
        })) {
            log::line("Files paste destination closed before submission");
        }
    }
}

impl Worker {
    pub fn new(hwnd: HWND) -> std::io::Result<Self> {
        let input = Arc::new(Inbox::default());
        static NEXT_WORKER: AtomicUsize = AtomicUsize::new(1);
        let id = NEXT_WORKER.fetch_add(1, Ordering::Relaxed);
        let output = Arc::new(Mutex::new(Some(Vec::new())));
        let mut bounds = RECT::default();
        let _ = unsafe { GetWindowRect(hwnd, &mut bounds) };
        let hwnd = hwnd.0 as isize;
        let jobs = input.clone();
        let replies = output.clone();
        std::thread::Builder::new().name("files-operations".into()).spawn(move || run(hwnd, bounds, id, jobs, replies))?;
        Ok(Self { id, input, output })
    }

    pub fn submit(&self, tab: usize, action: Action) {
        let mut mutation = None;
        if action.mutates_files() {
            mutation = Mutation::accept();
            if mutation.is_none() {
                return;
            }
        }
        if !self.input.send(Some(Job { tab, action, mutation })) {
            log::line("Files operation worker is unavailable");
        }
    }

    pub fn take(&self) -> Vec<Response> {
        self.output.lock().unwrap().as_mut().map(std::mem::take).unwrap_or_default()
    }

    pub fn paste_destination(&self, tab: usize, target: PasteTarget, commands: HWND) -> PasteDestination {
        PasteDestination { tab, target, commands: commands.0 as isize, input: self.input.clone() }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.output.lock().unwrap().take();
        // Keep accepted mutations in FIFO order. Work that only serves the closed frame can go.
        self.input.close(None, |job| job.as_ref().is_some_and(|job| {
            job.mutation.is_some() || matches!(job.action, Action::RecordAddress(_))
        }));
    }
}

struct DialogOwner(HWND);

impl DialogOwner {
    fn new(bounds: RECT) -> Result<Self> {
        // Independent, hidden top-level window on the operation STA. Using the frame as an
        // owner would also destroy this window on close, before accepted work has drained.
        unsafe { CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), w!(""), WS_POPUP,
            bounds.left, bounds.top, 0, 0, None, None, None, None).map(Self) }
    }
}

impl Drop for DialogOwner {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

fn run(frame: isize, bounds: RECT, id: usize, input: Arc<Inbox<Option<Job>>>, output: Arc<Mutex<Option<Vec<Response>>>>) {
    let receiver = input.attach();
    if let Err(error) = unsafe { OleInitialize(None) } {
        log::line(&format!("Files operation OLE initialization failed: {error}"));
        return;
    }
    let frame = HWND(frame as _);
    let owner = match DialogOwner::new(bounds) {
        Ok(owner) => {
            log::line(&format!("Files operation dialog owner for frame {:#x}: {:#x}", frame.0 as usize, owner.0.0 as usize));
            Some(owner)
        }
        Err(error) => {
            log::line(&format!("Files operation dialog owner failed: {error}"));
            None
        }
    };
    let operation_owner = owner.as_ref().map_or(HWND::default(), |owner| owner.0);
    let mut msg = MSG::default();
    'pump: loop {
        while let Some(job) = receiver.next() {
            let Some(job) = job else { break 'pump };
            if let Some(response) = perform(operation_owner, job) && let Some(responses) = output.lock().unwrap().as_mut() {
                responses.push(response);
                let _ = unsafe { PostMessageW(Some(frame), MSG_OPERATION, WPARAM(id), LPARAM(0)) };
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
    drop(owner);
    unsafe { OleUninitialize() };
}

fn with_dialog_owner<T>(owner: HWND, operation: impl FnOnce() -> T) -> T {
    let foreground = unsafe { GetForegroundWindow() };
    let result = operation();
    // The copy engine can explicitly hand focus to its owner after closing a prompt.
    // Restore the previous window only when the hidden owner actually has focus.
    unsafe {
        if !owner.is_invalid() && foreground != owner && GetForegroundWindow() == owner
            && IsWindowVisible(foreground).as_bool()
        {
            let _ = SetForegroundWindow(foreground);
        }
    }
    result
}

/// What the address box names: a place inside the folder on screen, else an absolute one. A bare
/// name read alone would be the desktop's.
fn address_item(text: &str, folder: Option<&str>) -> Result<Pidl> {
    let inside = folder.map(|folder| std::path::Path::new(folder).join(text)).filter(|path| !text.is_empty() && path.exists());
    inside.map_or_else(|| Pidl::parse_result(text), |path| Pidl::parse_result(&path.to_string_lossy()))
}

fn perform(owner: HWND, job: Job) -> Option<Response> {
    let Job { tab, action, mutation: _mutation } = job;
    let (verb, result, refresh) = match action {
        Action::Address { text: typed, folder, request } => {
            let typed = shell::expand_variables(&typed);
            let text = typed.trim_matches('"').to_owned();
            let destination = match address_item(&text, folder.as_deref()) {
                Ok(item) => item.item().and_then(|target| match shell::folder_target(&target) {
                    Some(folder) => Ok(Some(folder)),
                    None => shell::open_item(owner, &item).map(|()| None),
                }),
                Err(_) => {
                    // Windows tells the user itself what it could not find or start.
                    let run = shell::run_command(owner, &typed, folder.as_deref());
                    log::line(&format!("address: {typed:?} run as a command: {run:?}"));
                    if run.is_err() {
                        return None;
                    }
                    Ok(None)
                }
            };
            match destination {
                Ok(None) => {
                    super::typed_paths::record(text);
                    return None;
                }
                Ok(Some(folder)) => return Some(Response::Address { tab, request, text, destination: Ok(folder) }),
                Err(error) => {
                    log::line(&format!("address: navigation failed for {text:?} (HRESULT {:#010x}): {error}", error.code().0 as u32));
                    return Some(Response::Address { tab, request, text, destination: Err(error) });
                }
            }
        }
        Action::RecordAddress(text) => {
            super::typed_paths::record(text);
            return None;
        }
        Action::Delete { items, results } => {
            let result = with_dialog_owner(owner, || shell::delete_items(owner, &items));
            log::line(&format!("command Delete: {result:?} (operation STA)"));
            return results.filter(|_| result.is_ok()).map(|results| Response::Deleted { tab, results, items });
        }
        Action::Paste(target, source) => {
            let mut source = match source.wait() {
                Ok(source) => source,
                Err(error) if error.code() == ERROR_TIMEOUT.to_hresult() => {
                    log::line("command Paste: clipboard snapshot timed out (operation STA)");
                    return Some(Response::ClipboardTimedOut);
                }
                Err(error) => {
                    log::line(&format!("command Paste: {error} (operation STA)"));
                    return None;
                }
            };
            let result = with_dialog_owner(owner, || match &target {
                PasteTarget::Folder(folder) => shell::paste(owner, folder, &mut source),
                PasteTarget::Selection(selection) => shell::paste_into(owner, selection, &mut source),
            });
            let refresh = match target {
                PasteTarget::Folder(folder) => Some(folder),
                PasteTarget::Selection(_) => None,
            };
            ("Paste", result, refresh)
        }
        Action::NewFolder(folder, name) => {
            let result = with_dialog_owner(owner, || {
                folder.item().and_then(|item| shell::new_folder(owner, &item, name))
            });
            ("New", result, Some(folder))
        }
        Action::Properties(items) => {
            let result = shell::data_object(&items).and_then(|data| unsafe { SHMultiFileProperties(&data, 0) });
            ("Properties", result, None)
        }
    };
    log::line(&format!("command {verb}: {result:?} (operation STA)"));
    refresh.filter(|_| result.is_ok()).map(|folder| Response::Refresh { tab, folder })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf, time::Instant};

    struct Fixture(PathBuf);

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn graphics_restart_waits_for_accepted_paste_and_new_folder_after_window_closes() {
        let _lock = FILE_OPERATION_TEST_LOCK.lock().unwrap_or_else(|lock| lock.into_inner());
        let dir = std::env::temp_dir().join(format!("explorust-files-drain-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let fixture = Fixture(dir);
        let source_path = fixture.0.join("move.txt");
        let target_path = fixture.0.join("target");
        fs::write(&source_path, "move me").unwrap();
        fs::create_dir(&target_path).unwrap();
        let (source, target) = unsafe {
            OleInitialize(None).unwrap();
            let source = Pidl::parse_result(source_path.to_str().unwrap());
            let target = Pidl::parse_result(target_path.to_str().unwrap());
            OleUninitialize();
            (source.unwrap(), target.unwrap())
        };
        let frame = DialogOwner::new(RECT::default()).unwrap();
        let worker = Worker::new(frame.0).unwrap();
        let (release, pending) = std::sync::mpsc::channel();
        worker.submit(1, Action::Paste(PasteTarget::Folder(target.clone()), clipboard::Pending::Fixture(pending)));
        worker.submit(1, Action::NewFolder(target, "queued folder"));
        drop(worker);
        drop(frame);

        assert!(!drain_for_reload(Duration::ZERO, || false));
        drop(Mutation::accept().expect("a cancelled reload must accept new file operations"));

        let (done, drained) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drain_for_graphics_restart();
            assert!(Mutation::accept().is_none(), "a completed drain must stay sealed");
            // Reopen the static test process's gate for other tests.
            DRAIN.lock().unwrap().sealed = false;
            done.send(()).unwrap();
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while !DRAIN.lock().unwrap().sealed && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(DRAIN.lock().unwrap().sealed, "recovery must wait for the accepted paste");
        assert!(Mutation::accept().is_none(), "recovery must seal the queue before waiting");
        release.send(clipboard::Source::test_cut(vec![source])).unwrap_or_else(|_| panic!("operation worker exited before draining"));
        drained.recv_timeout(Duration::from_secs(10)).unwrap();

        let moved = target_path.join("move.txt");
        let created = target_path.join("queued folder");
        assert!(created.is_dir(), "queued New Folder did not finish");
        assert!(!source_path.exists(), "Paste did not move the accepted selection");
        assert_eq!(fs::read_to_string(moved).unwrap(), "move me");
    }

    #[test]
    fn graphics_loss_keeps_an_expired_reload_sealed() {
        let _lock = FILE_OPERATION_TEST_LOCK.lock().unwrap_or_else(|lock| lock.into_inner());
        let mutation = Mutation::accept().unwrap();
        let (expired, wait_for_expiry) = std::sync::mpsc::channel();
        let drain = std::thread::spawn(move || {
            drain_for_reload(Duration::ZERO, || {
                expired.send(()).unwrap();
                true
            })
        });

        wait_for_expiry.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(Mutation::accept().is_none());
        assert!(!drain.is_finished());
        drop(mutation);
        assert!(drain.join().unwrap());
        assert!(Mutation::accept().is_none());
        DRAIN.lock().unwrap().sealed = false;
    }
}
