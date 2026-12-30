//! The live TAP reads its configuration from the same directory as the loader.

use super::rules::Rules;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent};
use windows::core::HSTRING;

pub fn directory() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("explorust")
}

fn read(path: &Path) -> io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn style_text(dir: &Path) -> io::Result<Option<String>> {
    let style = read(&dir.join("settings-style.txt"))?;
    if dir.join("settings-xaml-dump").try_exists()? {
        Ok(Some(format!("{}\n!dump\n", style.unwrap_or_default())))
    } else {
        Ok(style)
    }
}

pub fn live_rules(dir: &Path) -> io::Result<Rules> {
    let switches = read(&dir.join("parts-off.txt"))?.unwrap_or_default();
    if crate::target::switched_off(&switches) || super::switched_off(&switches) {
        return Ok(Rules::default());
    }
    Ok(Rules::parse(&style_text(dir)?.unwrap_or_default()))
}

const WATCHED_FILES: &[&[u8]] = &[
    b"settings-style.txt",
    b"parts-off.txt",
    b"settings-xaml-dump",
];

fn is_config_change(mut bytes: &[u8]) -> bool {
    // Empty payload means the kernel change buffer overflowed: treat as changed.
    if bytes.is_empty() {
        return true;
    }
    while bytes.len() >= 12 {
        let next = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        let size = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        if let Some(name) = bytes.get(12..12 + size) {
            for &expected in WATCHED_FILES {
                if size == expected.len() * 2
                    && name
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .zip(expected)
                        .all(|(wide, &ascii)| wide[1] == 0 && wide[0].eq_ignore_ascii_case(&ascii))
                {
                    return true;
                }
            }
        }
        if next < 12 || next > bytes.len() {
            break;
        }
        bytes = &bytes[next..];
    }
    false
}

/// Watches the explorust data directory by filename so log writes do not wake Settings to re-parse.
pub struct Changes {
    dir: HANDLE,
    event: HANDLE,
    overlapped: Box<OVERLAPPED>,
    buffer: Box<[u32; 512]>,
    armed: bool,
}

impl Changes {
    pub fn new(dir: &Path) -> Option<Self> {
        let path = HSTRING::from(dir.as_os_str());
        // SAFETY: directory handle opened for overlapped change notifications; closed on Drop.
        let dir_handle = unsafe {
            CreateFileW(
                &path,
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )
            .ok()?
        };
        // SAFETY: unnamed manual-reset event used for OVERLAPPED::hEvent; closed on Drop.
        let event = match unsafe { CreateEventW(None, true, false, None) } {
            Ok(e) => e,
            Err(_) => {
                unsafe { let _ = CloseHandle(dir_handle); }
                return None;
            }
        };
        let mut overlapped = Box::new(OVERLAPPED::default());
        overlapped.hEvent = event;
        let mut changes = Self {
            dir: dir_handle,
            event,
            overlapped,
            buffer: Box::new([0u32; 512]),
            armed: false,
        };
        if !changes.arm() {
            return None;
        }
        Some(changes)
    }

    pub fn handle(&self) -> HANDLE {
        self.event
    }

    fn arm(&mut self) -> bool {
        // SAFETY: reset the manual-reset event and re-arm overlapped ReadDirectoryChangesW on
        // pinned heap storage (`self.overlapped`, `self.buffer`).
        unsafe {
            let _ = ResetEvent(self.event);
            *self.overlapped = OVERLAPPED {
                hEvent: self.event,
                ..Default::default()
            };
            let ok = ReadDirectoryChangesW(
                self.dir,
                self.buffer.as_mut_ptr().cast(),
                size_of_val(&*self.buffer) as u32,
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
                None,
                Some(&mut *self.overlapped),
                None,
            )
            .is_ok();
            self.armed = ok;
            ok
        }
    }

    /// Consumes a signaled notification, re-arms the watch, and reports whether a config file changed.
    pub fn poll(&mut self) -> Result<bool, ()> {
        let mut size = 0u32;
        // SAFETY: event was signaled by the completed overlapped ReadDirectoryChangesW.
        unsafe {
            if GetOverlappedResult(self.dir, &*self.overlapped, &mut size, false).is_err() {
                self.armed = false;
                return Err(());
            }
            self.armed = false;
            let bytes = std::slice::from_raw_parts(self.buffer.as_ptr().cast::<u8>(), size as usize);
            let relevant = is_config_change(bytes);
            if !self.arm() {
                return Err(());
            }
            Ok(relevant)
        }
    }
}

impl Drop for Changes {
    fn drop(&mut self) {
        // SAFETY: cancel any in-flight overlapped read and wait for completion before freeing
        // `self.overlapped` and `self.buffer`, then close both handles.
        unsafe {
            if self.armed {
                let _ = CancelIoEx(self.dir, Some(&*self.overlapped));
                let mut size = 0u32;
                let _ = GetOverlappedResult(self.dir, &*self.overlapped, &mut size, true);
                self.armed = false;
            }
            let _ = CloseHandle(self.dir);
            let _ = CloseHandle(self.event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_config_change;

    fn notify_record(name: &str, has_next: bool) -> Vec<u8> {
        let utf16: Vec<u16> = name.encode_utf16().collect();
        let name_bytes = (utf16.len() * 2) as u32;
        let raw_len = 12 + name_bytes as usize;
        let padded = (raw_len + 3) & !3;
        let next = if has_next { padded as u32 } else { 0 };
        let mut buf = Vec::with_capacity(padded);
        buf.extend_from_slice(&next.to_le_bytes());
        buf.extend_from_slice(&3u32.to_le_bytes()); // FILE_ACTION_MODIFIED
        buf.extend_from_slice(&name_bytes.to_le_bytes());
        for u in utf16 {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf.resize(padded, 0);
        buf
    }

    #[test]
    fn filters_log_writes_and_keeps_config_files() {
        assert!(!is_config_change(&notify_record("shell.log", false)));
        assert!(!is_config_change(&notify_record("inject.log", false)));
        assert!(is_config_change(&notify_record("settings-style.txt", false)));
        assert!(is_config_change(&notify_record("SETTINGS-STYLE.TXT", false)));
        assert!(is_config_change(&notify_record("parts-off.txt", false)));
        assert!(is_config_change(&notify_record("settings-xaml-dump", false)));
        assert!(is_config_change(&[]));

        let mut batch = notify_record("shell.log", true);
        batch.extend_from_slice(&notify_record("parts-off.txt", false));
        assert!(is_config_change(&batch));
    }
}
