//! The pin worker's slot IDs stay fixed while the registry records move.

use shelldata::taskband;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_BINARY, RRF_RT_REG_BINARY, RegGetValueW, RegSetKeyValueW,
};
use windows_core::{PCWSTR, w};

const TASKBAND: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband");
const FAVORITES: PCWSTR = w!("Favorites");
const RESOLVE: PCWSTR = w!("FavoritesResolve");

#[derive(Default)]
pub struct PinOrder {
    pidls: Vec<Vec<u8>>,
    sources: Vec<usize>,
}

impl PinOrder {
    pub fn new(pidls: Vec<Vec<u8>>) -> Self {
        Self {
            sources: (0..pidls.len()).collect(),
            pidls,
        }
    }

    /// Replace only the entries represented by the visible pins, leaving unresolved entries
    /// in their original positions. Reject a stale snapshot rather than overwrite shell changes.
    pub fn save(&mut self, ordered: &[usize]) -> bool {
        self.try_save(ordered).is_some()
    }

    fn try_save(&mut self, ordered: &[usize]) -> Option<()> {
        let mut replacement = ordered.iter().copied();
        let order: Vec<_> = self
            .sources
            .iter()
            .map(|source| {
                if ordered.contains(source) {
                    replacement.next()
                } else {
                    Some(*source)
                }
            })
            .collect::<Option<_>>()?;
        if order == self.sources {
            return Some(());
        }
        let blob = read(FAVORITES).ok()??;
        let current = taskband::pin_pidls(&blob);
        if !current
            .iter()
            .eq(self.sources.iter().map(|&source| &self.pidls[source]))
        {
            return None;
        }
        let permutation = order
            .iter()
            .map(|source| self.sources.iter().position(|existing| existing == source))
            .collect::<Option<Vec<_>>>()?;
        let data = taskband::permute_favorites(&blob, &permutation)?;
        let resolve = read(RESOLVE).ok()?;
        if let Some(original) = &resolve {
            let changed = taskband::permute_resolve(original, &permutation)?;
            write(RESOLVE, &changed).ok().ok()?;
        }
        if write(FAVORITES, &data).is_err() {
            if let Some(original) = &resolve
                && write(RESOLVE, original).is_err()
            {
                super::log::line("could not restore FavoritesResolve after Favorites write failed");
            }
            return None;
        }
        self.sources = order;
        Some(())
    }
}

fn read(name: PCWSTR) -> Result<Option<Vec<u8>>, WIN32_ERROR> {
    // SAFETY: the second call reads into a buffer sized by the first.
    unsafe {
        let mut len = 0;
        let result = RegGetValueW(
            HKEY_CURRENT_USER,
            TASKBAND,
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
            HKEY_CURRENT_USER,
            TASKBAND,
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

fn write(name: PCWSTR, data: &[u8]) -> WIN32_ERROR {
    // SAFETY: the live slice is passed with its exact length.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            TASKBAND,
            name,
            REG_BINARY.0,
            Some(data.as_ptr().cast()),
            data.len() as u32,
        )
    }
}
