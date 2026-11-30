//! Windows address history, shared by every Files frame.

use super::log;
use crate::address::{HISTORY_LIMIT, remember};
use std::{mem::size_of_val, ptr::null_mut, sync::Mutex};
use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_UNSUPPORTED_TYPE, HANDLE};
use windows::Win32::Storage::FileSystem::{CommitTransaction, CreateTransaction};
use windows::Win32::System::Registry::*;
use windows_core::{PCWSTR, Result, w};

const TYPED_PATHS: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\TypedPaths");
static TYPED_PATHS_LOCK: Mutex<()> = Mutex::new(());

pub fn read() -> Vec<String> {
    let _guard = TYPED_PATHS_LOCK.lock().unwrap();
    match read_committed() {
        Ok(history) => history,
        Err(error) => {
            log::line(&format!("address: cannot read TypedPaths: {error}"));
            Vec::new()
        }
    }
}

fn read_committed() -> Result<Vec<String>> {
    let mut key = Key(HKEY::default());
    let opened = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, TYPED_PATHS, None, KEY_QUERY_VALUE, &mut key.0) };
    if opened == ERROR_FILE_NOT_FOUND {
        return Ok(Vec::new());
    }
    opened.ok()?;
    key.history()
}

pub fn record(path: String) {
    if let Err(error) = try_record(path) {
        log::line(&format!("address: cannot write TypedPaths: {error}"));
    }
}

fn try_record(path: String) -> Result<()> {
    let _guard = TYPED_PATHS_LOCK.lock().unwrap();
    // Dropping the transaction handle rolls back on any write error.
    let tx = Transaction(unsafe { CreateTransaction(null_mut(), null_mut(), 0, 0, 0, 0, PCWSTR::null())? });
    let mut key = Key(HKEY::default());
    unsafe {
        RegCreateKeyTransactedW(
            HKEY_CURRENT_USER, TYPED_PATHS, None, None, REG_OPTION_NON_VOLATILE,
            KEY_QUERY_VALUE | KEY_SET_VALUE, None, &mut key.0, None, tx.0, None,
        ).ok()?;
    }
    let mut history = key.history()?;
    remember(&mut history, path);
    for (index, path) in (1..=HISTORY_LIMIT).zip(history.iter().map(Some).chain(std::iter::repeat(None))) {
        key.write(index, path.map(String::as_str))?;
    }
    unsafe { CommitTransaction(tx.0) }
}

struct Transaction(HANDLE);

impl Drop for Transaction {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Key(HKEY);

impl Key {
    fn history(&self) -> Result<Vec<String>> {
        let mut history = Vec::new();
        for index in 1..=HISTORY_LIMIT {
            let name = shelldata::wide(&format!("url{index}"));
            let name = PCWSTR(name.as_ptr());
            let mut size = 0u32;
            let result = unsafe { RegGetValueW(self.0, None, name, RRF_RT_REG_SZ, None, None, Some(&mut size)) };
            if matches!(result, ERROR_FILE_NOT_FOUND | ERROR_UNSUPPORTED_TYPE) {
                continue;
            }
            result.ok()?;
            let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
            unsafe {
                RegGetValueW(self.0, None, name, RRF_RT_REG_SZ, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size)).ok()?;
            }
            let text = String::from_utf16_lossy(&buffer[..buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len())]);
            if !text.is_empty() {
                history.push(text);
            }
        }
        Ok(history)
    }

    fn write(&self, index: usize, path: Option<&str>) -> Result<()> {
        let name = shelldata::wide(&format!("url{index}"));
        let name = PCWSTR(name.as_ptr());
        unsafe {
            if let Some(path) = path {
                let data = shelldata::wide(path);
                let bytes = std::slice::from_raw_parts(data.as_ptr().cast(), size_of_val(data.as_slice()));
                RegSetValueExW(self.0, name, None, REG_SZ, Some(bytes)).ok()
            } else {
                // Clear any values left by a sparse or duplicated history.
                match RegDeleteValueW(self.0, name) {
                    ERROR_FILE_NOT_FOUND => Ok(()),
                    result => result.ok(),
                }
            }
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }
}
