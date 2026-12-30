//! Windows address history, shared by every Files frame.

use super::log;
use crate::address::{HISTORY_LIMIT, remember};
use std::{mem::size_of_val, ptr::null_mut, sync::Mutex};
use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_UNSUPPORTED_TYPE, HANDLE};
use windows::Win32::Storage::FileSystem::{CommitTransaction, CreateTransaction};
use windows::Win32::System::Registry::*;
use windows_core::{PCWSTR, Result, w};

const TYPED_PATHS: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\TypedPaths");
const URL_NAMES: [PCWSTR; HISTORY_LIMIT] = [
    w!("url1"), w!("url2"), w!("url3"), w!("url4"), w!("url5"),
    w!("url6"), w!("url7"), w!("url8"), w!("url9"), w!("url10"),
    w!("url11"), w!("url12"), w!("url13"), w!("url14"), w!("url15"),
    w!("url16"), w!("url17"), w!("url18"), w!("url19"), w!("url20"),
    w!("url21"), w!("url22"), w!("url23"), w!("url24"), w!("url25"),
];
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

/// Empties the history.
pub fn clear() {
    if let Err(error) = change(Vec::clear) {
        log::line(&format!("address: cannot clear TypedPaths: {error}"));
    }
}

pub fn record(path: String) {
    if let Err(error) = change(|history| remember(history, path)) {
        log::line(&format!("address: cannot write TypedPaths: {error}"));
    }
}

fn change(edit: impl FnOnce(&mut Vec<String>)) -> Result<()> {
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
    edit(&mut history);
    for (name, path) in URL_NAMES.iter().copied().zip(history.iter().map(Some).chain(std::iter::repeat(None))) {
        key.write(name, path.map(String::as_str))?;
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
        let mut buffer = Vec::<u16>::new();
        for name in URL_NAMES {
            if let Some(text) = self.read_value(name, &mut buffer)? {
                history.push(text);
            }
        }
        Ok(history)
    }

    fn read_value(&self, name: PCWSTR, buffer: &mut Vec<u16>) -> Result<Option<String>> {
        let mut size = 0;
        let result = unsafe { RegGetValueW(self.0, None, name, RRF_RT_REG_SZ, None, None, Some(&mut size)) };
        if matches!(result, ERROR_FILE_NOT_FOUND | ERROR_UNSUPPORTED_TYPE) {
            return Ok(None);
        }
        result.ok()?;
        loop {
            let capacity = size;
            buffer.resize((size as usize).div_ceil(2), 0);
            let result = unsafe {
                RegGetValueW(self.0, None, name, RRF_RT_REG_SZ, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size))
            };
            if result == ERROR_MORE_DATA && size > capacity {
                continue;
            }
            if matches!(result, ERROR_FILE_NOT_FOUND | ERROR_UNSUPPORTED_TYPE) {
                return Ok(None);
            }
            result.ok()?;
            let units = &buffer[..(size as usize).div_ceil(2)];
            let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
            return Ok((end > 0).then(|| String::from_utf16_lossy(&units[..end])));
        }
    }

    fn write(&self, name: PCWSTR, path: Option<&str>) -> Result<()> {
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
