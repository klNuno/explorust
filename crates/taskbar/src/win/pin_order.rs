//! The pin worker's slot IDs stay fixed while the registry records move.

use shelldata::{items, taskband};
use std::ptr::null_mut;
use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE, WIN32_ERROR};
use windows::Win32::Storage::FileSystem::{CommitTransaction, CreateTransaction};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY, RRF_RT_REG_BINARY,
    RegCloseKey, RegGetValueW, RegOpenKeyExW, RegOpenKeyTransactedW, RegSetValueExW,
};
use windows_core::{PCWSTR, w};

const TASKBAND: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband");
const FAVORITES: PCWSTR = w!("Favorites");
const RESOLVE: PCWSTR = w!("FavoritesResolve");

#[derive(Default)]
pub struct PinOrder {
    pidls: Vec<Vec<u8>>,
}

impl PinOrder {
    pub fn new(pidls: Vec<Vec<u8>>) -> Self {
        Self { pidls }
    }

    pub fn save(&self, ordered: &[usize]) -> bool {
        self.try_save(ordered).is_some()
    }

    fn try_save(&self, ordered: &[usize]) -> Option<()> {
        let pidls = ordered
            .iter()
            .map(|&slot| self.pidls.get(slot).map(Vec::as_slice))
            .collect::<Option<Vec<_>>>()?;
        let live = Key::open(None)?;
        for _ in 0..2 {
            let Some(before) = live.pair() else { continue };
            let Some(after) = before.reordered(&pidls) else {
                continue;
            };
            if (before == after || publish(&live, &before, &after).is_some())
                && live.pair().as_ref() == Some(&after)
            {
                return Some(());
            }
        }
        None
    }
}

/// One snapshot for an insertion or removal. Publishing fails if it became stale.
pub(super) struct PinStore {
    live: Key,
    before: Values,
}

impl PinStore {
    pub fn open() -> Option<Self> {
        let live = Key::open(None)?;
        let before = live.pair()?;
        Some(Self { live, before })
    }

    pub fn pidls(&self) -> Option<Vec<Vec<u8>>> {
        taskband::pin_snapshot(&self.before.favorites)
    }

    pub fn edit(&self, edit: taskband::Edit<'_>) -> Option<()> {
        let resolve = match &self.before.resolve {
            Some(data) => taskband::align_resolve(&self.before.favorites, data, items::pin_identity)?,
            None => {
                let mut data = Vec::new();
                for pidl in self.pidls()? {
                    let link = super::pin_links::resolve_link(&pidl)?;
                    data.extend(taskband::resolve_entry(&link)?);
                }
                data
            }
        };
        let (favorites, resolve) = taskband::edit_pins(&self.before.favorites, &resolve, edit)?;
        let after = Values { favorites, resolve: Some(resolve) };
        if self.before == after {
            return (self.live.pair().as_ref() == Some(&after)).then_some(());
        }
        publish(&self.live, &self.before, &after)
    }
}

#[derive(PartialEq, Eq)]
struct Values {
    favorites: Vec<u8>,
    resolve: Option<Vec<u8>>,
}

impl Values {
    fn reordered(&self, pidls: &[&[u8]]) -> Option<Self> {
        let order = taskband::pin_permutation(&self.favorites, pidls)?;
        let favorites = taskband::permute_favorites(&self.favorites, &order)?;
        let resolve = match &self.resolve {
            Some(data) => Some(taskband::align_resolve(&favorites, data, items::pin_identity)?),
            None => None,
        };
        Some(Self { favorites, resolve })
    }
}

fn publish(live: &Key, before: &Values, after: &Values) -> Option<()> {
    let transaction = Transaction::new()?;
    let staged = Key::open(Some(transaction.0))?;
    staged.write(FAVORITES, &after.favorites)?;
    if let Some(resolve) = &after.resolve {
        staged.write(RESOLVE, resolve)?;
    }
    // After staging, the live handle still sees the committed values. This catches a
    // write between the original read and staging. A write during staging invalidates
    // the transaction, so neither of our values can commit on top of it.
    if live.pair().as_ref() != Some(before) || staged.pair().as_ref() != Some(after) {
        return None;
    }
    // SAFETY: the transaction and its registry handle live until the commit completes.
    unsafe { CommitTransaction(transaction.0) }.ok()
}

struct Transaction(HANDLE);

impl Transaction {
    fn new() -> Option<Self> {
        // SAFETY: default security and isolation, with no caller-supplied GUID or name.
        unsafe { CreateTransaction(null_mut(), null_mut(), 0, 0, 0, 0, PCWSTR::null()) }
            .ok()
            .map(Self)
    }
}

impl Drop for Transaction {
    fn drop(&mut self) {
        // SAFETY: this is our only handle. Closing it rolls back any uncommitted writes.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Key(HKEY);

impl Key {
    fn open(transaction: Option<HANDLE>) -> Option<Self> {
        let mut key = HKEY::default();
        // SAFETY: the output points to a live HKEY, and the key path is null-terminated.
        unsafe {
            match transaction {
                Some(transaction) => RegOpenKeyTransactedW(
                    HKEY_CURRENT_USER,
                    TASKBAND,
                    None,
                    KEY_QUERY_VALUE | KEY_SET_VALUE,
                    &mut key,
                    transaction,
                    None,
                ),
                None => RegOpenKeyExW(HKEY_CURRENT_USER, TASKBAND, None, KEY_QUERY_VALUE, &mut key),
            }
        }
        .ok()
        .ok()?;
        Some(Self(key))
    }

    fn pair(&self) -> Option<Values> {
        Some(Values {
            favorites: self.read(FAVORITES).ok()?.unwrap_or_default(),
            resolve: self.read(RESOLVE).ok()?,
        })
    }

    fn read(&self, name: PCWSTR) -> Result<Option<Vec<u8>>, WIN32_ERROR> {
        // SAFETY: the second call reads into a buffer sized by the first.
        unsafe {
            let mut len = 0;
            let result = RegGetValueW(
                self.0,
                PCWSTR::null(),
                name,
                RRF_RT_REG_BINARY,
                None,
                None,
                Some(&mut len),
            );
            if result == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            if result.is_err() {
                return Err(result);
            }
            let mut data = vec![0u8; len as usize];
            let result = RegGetValueW(
                self.0,
                PCWSTR::null(),
                name,
                RRF_RT_REG_BINARY,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&mut len),
            );
            if result.is_err() {
                return Err(result);
            }
            data.truncate(len as usize);
            Ok(Some(data))
        }
    }

    fn write(&self, name: PCWSTR, data: &[u8]) -> Option<()> {
        // SAFETY: the key is open and the slice supplies the binary data and its length.
        unsafe { RegSetValueExW(self.0, name, None, REG_BINARY, Some(data)) }
            .ok()
            .ok()
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: this is the key opened by Key::open.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}
