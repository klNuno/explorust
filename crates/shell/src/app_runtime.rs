//! Windows' own app host, `ShellAppRuntime.exe`, for a session where `uwp-host` cannot run. It
//! registers the desktop window, runs the immersive shell and shows Store apps, Settings and quick
//! settings, with no taskbar, Start or desktop of its own. It outlives whoever starts it, so it
//! runs in a job that ends it with explorust, however explorust ends.

use crate::app_host::WINDOWS_HOST;
use crate::{log, signature};
use std::fs::OpenOptions;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows::Win32::System::JobObjects::{
    CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST, PROCESS_INFORMATION, STARTUPINFOEXW, UpdateProcThreadAttribute,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetShellWindow, GetWindowThreadProcessId};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

/// How long the desktop window of the host before it may take to go.
const VACANT: Duration = Duration::from_secs(5);
/// A window its immersive shell makes a quarter of a second after the desktop window. An app
/// opened before that never gets a frame. Undocumented, so nothing depends on it: a wait of at
/// most `SETTLE`.
const IMMERSIVE_WINDOW: PCWSTR = w!("EdgeUiInputTopWndClass");
const SETTLE: Duration = Duration::from_secs(3);
/// How long a stopped runtime may take to end; under `launch_timing::RUNTIME_END`.
const ENDS_IN: Duration = Duration::from_secs(3);

pub struct Runtime {
    /// Closing the last handle ends the runtime: this one is ours alone, and never inherited.
    job: OwnedHandle,
    process: OwnedHandle,
}

impl Runtime {
    /// Starts it and waits until it owns the desktop window, at most `limit`, and takes apps.
    pub fn start(limit: Duration) -> Result<Self, String> {
        let started = Instant::now();
        let path = system_directory()?.join(WINDOWS_HOST);
        // Held open until the process exists, so what was checked is what runs.
        let file = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(&path).map_err(|e| format!("open: {e}"))?;
        signature::windows_component(&file, &path)?;
        let checked = started.elapsed().as_millis();
        while desktop_owner() != 0 {
            if started.elapsed() >= VACANT {
                return Err(format!("pid {} already holds the desktop window", desktop_owner()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let (runtime, pid) = Self::spawn(&path)?;
        drop(file);
        while desktop_owner() != pid {
            if let Some(code) = runtime.exited() {
                return Err(format!("ended at its start, code {code:#x}"));
            }
            if started.elapsed() >= limit {
                return Err(format!("no desktop window after {} s", limit.as_secs()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let desktop = started.elapsed();
        let settled = (desktop + SETTLE).min(limit);
        while !has_window(pid, IMMERSIVE_WINDOW) && started.elapsed() < settled {
            std::thread::sleep(Duration::from_millis(20));
        }
        log::line(&format!(
            "app runtime: pid {pid} holds the desktop window after {} ms (signature {checked} ms), its immersive shell {}",
            desktop.as_millis(),
            if has_window(pid, IMMERSIVE_WINDOW) { format!("after {} ms", started.elapsed().as_millis()) } else { "not seen".into() },
        ));
        Ok(runtime)
    }

    fn spawn(path: &std::path::Path) -> Result<(Self, u32), String> {
        let mut command: Vec<u16> = format!("\"{}\"", path.display()).encode_utf16().chain([0]).collect();
        let mut info = PROCESS_INFORMATION::default();
        // SAFETY: the job and the attribute storage outlive CreateProcessW, which puts the process
        // in the job before it runs. The returned handles are owned here alone.
        unsafe {
            let job = owned(CreateJobObjectW(None, PCWSTR::null()).map_err(|e| format!("job: {e}"))?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            // Only the runtime ends with us: what it starts (apps at sign-in) belongs to the user.
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
            SetInformationJobObject(raw(&job), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32)
                .map_err(|e| format!("job limits: {e}"))?;
            let handle = raw(&job);
            let mut bytes = 0;
            let _ = InitializeProcThreadAttributeList(None, 1, None, &mut bytes);
            let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(Some(list), 1, None, &mut bytes).map_err(|e| format!("attribute list: {e}"))?;
            let mut startup = STARTUPINFOEXW { lpAttributeList: list, ..Default::default() };
            startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            let made = UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                Some((&raw const handle).cast()),
                size_of::<HANDLE>(),
                None,
                None,
            )
            .and_then(|()| {
                CreateProcessW(
                    &HSTRING::from(path.as_os_str()),
                    Some(PWSTR(command.as_mut_ptr())),
                    None,
                    None,
                    false,
                    EXTENDED_STARTUPINFO_PRESENT,
                    None,
                    PCWSTR::null(),
                    &startup.StartupInfo,
                    &mut info,
                )
            });
            DeleteProcThreadAttributeList(list);
            made.map_err(|e| format!("start: {e}"))?;
            drop(owned(info.hThread));
            Ok((Self { job, process: owned(info.hProcess) }, info.dwProcessId))
        }
    }

    /// Its waitable process handle, signalled when Windows' app host ends.
    pub fn process_handle(&self) -> HANDLE {
        raw(&self.process)
    }

    /// Its exit code once it has ended.
    pub fn exited(&self) -> Option<u32> {
        let mut code = 0;
        // SAFETY: a zero-time wait and a query on the process handle held here.
        unsafe {
            (WaitForSingleObject(raw(&self.process), 0) == WAIT_OBJECT_0).then(|| {
                let _ = GetExitCodeProcess(raw(&self.process), &mut code);
                code
            })
        }
    }
}

impl Drop for Runtime {
    /// The next shell needs the desktop window free, so this waits for the end.
    fn drop(&mut self) {
        // SAFETY: the job holds only the runtime; both handles are still owned.
        unsafe {
            let _ = TerminateJobObject(raw(&self.job), 0);
            let ended = WaitForSingleObject(raw(&self.process), ENDS_IN.as_millis() as u32) == WAIT_OBJECT_0;
            log::line(if ended { "app runtime ended" } else { "app runtime still there after its time to end" });
        }
    }
}

/// The pid behind the session's desktop window, 0 when there is none.
fn desktop_owner() -> u32 {
    let mut pid = 0;
    // SAFETY: a query of the window Windows publishes, null included.
    unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid)) };
    pid
}

/// Whether `pid` has a top-level window of this class.
fn has_window(pid: u32, class: PCWSTR) -> bool {
    let mut window = None;
    // SAFETY: queries of the top-level windows by class; a window that goes ends the search.
    unsafe {
        while let Ok(next) = FindWindowExW(None, window, class, None) {
            let mut owner = 0;
            GetWindowThreadProcessId(next, Some(&mut owner));
            if owner == pid {
                return true;
            }
            window = Some(next);
        }
    }
    false
}

fn system_directory() -> Result<PathBuf, String> {
    let mut path = [0u16; 260];
    // SAFETY: the buffer is writable for its full length.
    let length = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
    if length == 0 || length >= path.len() {
        return Err("no system directory".into());
    }
    Ok(std::ffi::OsString::from_wide(&path[..length]).into())
}

/// Takes ownership of a fresh handle.
unsafe fn owned(handle: HANDLE) -> OwnedHandle {
    // SAFETY: the caller hands over a handle nothing else closes.
    unsafe { OwnedHandle::from_raw_handle(handle.0) }
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}
