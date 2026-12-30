//! Updates from GitHub, only when asked: nothing here runs at sign-in or in the background.
//!
//! - `--update-status`: one line of JSON, what is installed and what is out.
//! - `--update-install <version>`: that release, without a question but Windows' own prompt; each
//!   step goes to `update.json` for the settings window to show.
//! - `--update`: the Start shortcut and the tray menu. Opens the settings window, else asks in
//!   dialogs.
//!
//! The DLLs only an update needs are loaded by it: the guard imports none of them, since it stays
//! in memory for the whole session.

mod json;
pub mod release;
mod verify;

use crate::ui::{self, Icon, tr};
use crate::{install, log};
use release::{Release, SETUP, State};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::core::{GUID, HSTRING, PCWSTR, w};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const API: &str = "api.github.com";
const LATEST: &str = "/repos/klNuno/explorust/releases/latest";
/// Tells the new version's `--setup` that this update started it: it asks and shows nothing.
pub const QUIET: &str = "--update";
const ANSWER_LIMIT: Duration = Duration::from_secs(10);
const DOWNLOAD_LIMIT: Duration = Duration::from_secs(10 * 60);
/// GitHub's answer about one release is some ten kilobytes.
const MOST_ANSWER: usize = 1 << 20;
const FILE_SHARE_READ: u32 = 1;

/// Loads functions of a system DLL into a struct named `$api`.
macro_rules! api {
    ($api:ident, $dll:literal, $($name:ident: fn($($arg:ty),*) -> $ret:ty),* $(,)?) => {
        #[allow(non_snake_case)]
        struct $api { $($name: unsafe extern "system" fn($($arg),*) -> $ret),* }

        impl $api {
            fn load() -> Result<Self, String> {
                use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
                // SAFETY: the types above are the documented signatures; the DLL stays loaded.
                unsafe {
                    let dll = LoadLibraryExW(windows::core::w!($dll), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                        .map_err(|e| format!("{}: {e}", $dll))?;
                    Ok(Self { $($name: std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "system" fn($($arg),*) -> $ret>(
                        GetProcAddress(dll, windows::core::PCSTR(concat!(stringify!($name), "\0").as_ptr()))
                            .ok_or(concat!($dll, " has no ", stringify!($name)))?,
                    )),* })
                }
            }
        }
    };
}
use api;

/// The latest release when it is newer than this one, within [`ANSWER_LIMIT`]. A thread of its own
/// keeps that promise where WinHTTP does not: it looks for a proxy before its timeouts count.
fn latest() -> Result<Option<Release>, String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let answer = || {
            let mut body = Vec::new();
            fetch::get(API, LATEST, ANSWER_LIMIT, |bytes| {
                body.extend_from_slice(bytes);
                if body.len() > MOST_ANSWER { Err("GitHub's answer is too long".into()) } else { Ok(()) }
            })
            .map_err(|e| e.to_string())?;
            release::newer(&String::from_utf8_lossy(&body), VERSION)
        };
        let _ = tx.send(answer());
    });
    rx.recv_timeout(ANSWER_LIMIT).unwrap_or_else(|_| Err("GitHub did not answer in time".into()))
}

pub fn status() -> u32 {
    let answer = latest();
    let failed = answer.is_err();
    if let Err(error) = &answer {
        log::line(&format!("update: status: {error}"));
    }
    // The reader may be gone, which `println!` would panic on.
    let _ = writeln!(std::io::stdout(), "{}", release::status(VERSION, answer));
    failed as u32
}

/// `update.json`, replaced at each step.
struct Report {
    file: PathBuf,
    percent: u8,
    at: Instant,
}

impl Report {
    fn new() -> Self {
        let _ = std::fs::create_dir_all(log::dir());
        Self { file: log::dir().join("update.json"), percent: 0, at: Instant::now() }
    }

    fn write(&mut self, state: State, percent: u8, error: &str) {
        self.percent = percent;
        self.at = Instant::now();
        let next = self.file.with_extension("json.new");
        let text = release::progress(state, percent, error);
        // A program that reads the file without sharing it, a scanner say, refuses its replacement.
        let done = (0..10).any(|i| {
            std::thread::sleep(Duration::from_millis(20 * u64::from(i > 0)));
            std::fs::write(&next, &text).and_then(|()| std::fs::rename(&next, &self.file)).is_ok()
        });
        if !done {
            log::line(&format!("update: {} not written: {text}", self.file.display()));
        }
    }

    /// At most ten times a second.
    fn downloaded(&mut self, percent: u8) {
        if percent != self.percent && self.at.elapsed() >= Duration::from_millis(100) {
            self.write(State::Downloading, percent, "");
        }
    }
}

enum Installed {
    Yes,
    Cancelled,
}

pub fn install(version: &str) -> u32 {
    if release::version(version).is_none() {
        log::line("update: --update-install needs a version, 1.2.3");
        return 2;
    }
    let _lock = match install::update_lock() {
        Ok(lock) => lock,
        // The file is the running update's.
        Err(error) => {
            log::line(&format!("update: {error}"));
            return crate::manage::BUSY;
        }
    };
    let mut report = Report::new();
    report.write(State::Downloading, 0, "");
    log::line(&format!("update: {VERSION} to {version}"));
    let (state, percent, error, code) = match fetch_and_run(version, true, &mut |state, percent| match state {
        State::Downloading => report.downloaded(percent),
        _ => report.write(state, percent, ""),
    }) {
        Ok(Installed::Yes) => (State::Done, 100, String::new(), 0),
        Ok(Installed::Cancelled) => (State::Cancelled, report.percent, String::new(), 1),
        Err(error) => (State::Failed, report.percent, error, 1),
    };
    log::line(&format!("update: {state:?} {error}"));
    report.write(state, percent, &error);
    code
}

/// Downloads `version`, checks it, and runs its installer to the end.
fn fetch_and_run(version: &str, quiet: bool, step: &mut dyn FnMut(State, u8)) -> Result<Installed, String> {
    let release = latest()?.filter(|release| release.version == version).ok_or("The release changed. Check again.")?;
    let dir = std::env::temp_dir().join(format!("explorust-{:?}", GUID::new().map_err(|e| e.to_string())?));
    std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let setup = dir.join(SETUP);
    let result = download(&release, &setup, step).and_then(|()| run_verified(&release, &setup, quiet, step));
    // The installer's image may be held a moment longer by a scanner.
    for _ in 0..10 {
        if std::fs::remove_dir_all(&dir).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    result
}

fn download(release: &Release, to: &Path, step: &mut dyn FnMut(State, u8)) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).share_mode(0).open(to).map_err(|e| e.to_string())?;
    let mut got = 0;
    let path = format!("/klNuno/explorust/releases/download/v{}/{SETUP}", release.version);
    fetch::get("github.com", &path, DOWNLOAD_LIMIT, |bytes| {
        got += bytes.len() as u64;
        if got > release.size {
            return Err("The download is larger than the release".into());
        }
        step(State::Downloading, (got * 100 / release.size) as u8);
        file.write_all(bytes).map_err(|e| e.to_string())
    })
    .map_err(|e| e.to_string())?;
    if got == release.size { Ok(()) } else { Err("The download was cut".into()) }
}

fn run_verified(release: &Release, setup: &Path, quiet: bool, step: &mut dyn FnMut(State, u8)) -> Result<Installed, String> {
    step(State::Verifying, 100);
    // Held until the installer runs: nobody can write or replace what was checked.
    let file = std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(setup).map_err(|e| e.to_string())?;
    verify::setup(&file, setup, &release.sha256, &release.version, install::CERT)?;
    step(State::Installing, 100);
    let path = HSTRING::from(setup.as_os_str());
    let folder = setup.parent().map(|dir| HSTRING::from(dir.as_os_str())).unwrap_or_default();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        // Without the window that asked, Windows leaves its prompt behind, blinking in the taskbar.
        hwnd: crate::hotkey::settings_in_front().unwrap_or_default(),
        lpVerb: w!("runas"),
        lpFile: PCWSTR(path.as_ptr()),
        lpParameters: if quiet { PCWSTR(w!("--update").as_ptr()) } else { PCWSTR::null() },
        lpDirectory: PCWSTR(folder.as_ptr()),
        nShow: 1,
        ..Default::default()
    };
    // SAFETY: every string outlives the call; the process handle is waited on and closed.
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            return if e.code() == ERROR_CANCELLED.to_hresult() { Ok(Installed::Cancelled) } else { Err(e.to_string()) };
        }
        if info.hProcess.is_invalid() {
            return Err("The installer did not start".into());
        }
        drop(file);
        let mut code = 1;
        WaitForSingleObject(info.hProcess, INFINITE);
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        log::line(&format!("update: the installer ended with code {code}"));
        // Its own dialogs told the rest.
        if quiet { release::outcome(code).map(|()| Installed::Yes) } else { Ok(Installed::Yes) }
    }
}

pub fn run() -> u32 {
    if let Ok(exe) = std::env::current_exe()
        && let Ok(child) = std::process::Command::new(exe.with_file_name(crate::apps::SETTINGS_EXE)).arg("--update").spawn()
    {
        log::line(&format!("update: settings opened, pid {}", child.id()));
        return 0;
    }
    if let Err(error) = ask() {
        log::line(&format!("update: {error}"));
        ui::tell(
            Icon::Warning,
            tr("Mise à jour impossible", "Could not update explorust"),
            tr("Vérifiez votre connexion et réessayez.", "Check your connection and try again."),
            Some(&error),
        );
        return 1;
    }
    0
}

/// The dialogs of an install without its settings window.
fn ask() -> Result<(), String> {
    let title = tr("Mise à jour d'explorust", "Update explorust");
    let Some(release) = ui::working(title, tr("Recherche sur GitHub.", "Checking GitHub for updates."), latest)? else {
        ui::tell(Icon::Info, tr("explorust est à jour", "explorust is up to date"), VERSION, None);
        return Ok(());
    };
    let choice = ui::choose(
        Icon::Info,
        title,
        &format!("v{VERSION} → v{}", release.version),
        &[(1, tr("Télécharger et ouvrir l'installateur", "Download and open the installer"))],
        true,
        None,
    );
    if choice != 1 {
        return Ok(());
    }
    let _lock = install::update_lock()?;
    ui::working(title, tr("Téléchargement et vérification de la signature.", "Downloading and verifying the signature."), || {
        fetch_and_run(&release.version, false, &mut |_, _| {})
    })
    .map(|_| ())
}
