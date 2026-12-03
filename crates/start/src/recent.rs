//! Recommended's files: Windows' recent items (`FOLDERID_Recent`), newest first, folders and
//! missing targets left out as Windows does.

use crate::apps::{image, take_pwstr};
use crate::recommendations::{Dismissals, RecentKey};
use shelldata::Image;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::MAX_PATH;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::UI::Shell::{
    FOLDERID_Recent, IShellItemImageFactory, IShellLinkW, KF_FLAG_DEFAULT, SHCreateItemFromParsingName,
    SHGetKnownFolderPath, ShellLink,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_core::{HSTRING, Interface, PCWSTR, w};

pub struct Recent {
    pub name: String,
    /// The shortcut in the Recent folder, opened with its default verb.
    pub key: RecentKey,
    pub icon: Option<Image>,
    /// Unix seconds of the last use.
    pub when: i64,
}

/// Settings > Start "Show recommended files..." (`Start_TrackDocs`, on when missing): read at every
/// load, before Start draws its cached rows, and on WM_SETTINGCHANGE.
pub fn tracked() -> bool {
    let mut v = 1u32;
    let mut len = 4u32;
    // SAFETY: reads one DWORD into a local.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"),
            w!("Start_TrackDocs"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as _),
            Some(&mut len),
        )
    };
    read.is_err() || v != 0
}

pub fn load(icon_px: i32, max: usize, dismissed: &Dismissals) -> Vec<Recent> {
    if !tracked() {
        return Vec::new();
    }
    // SAFETY: known folder lookup, the string freed by take_pwstr.
    let dir = match unsafe { SHGetKnownFolderPath(&FOLDERID_Recent, KF_FLAG_DEFAULT, None) } {
        Ok(p) => PathBuf::from(take_pwstr(p)),
        Err(_) => return Vec::new(),
    };
    let mut links: Vec<RecentKey> = std::fs::read_dir(&dir)
        .map(|it| {
            it.flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
                .filter_map(|e| {
                    let t = e.metadata().ok()?.modified().ok()?;
                    let modified = u64::try_from(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos()).ok()?;
                    Some(RecentKey { link: e.path().to_string_lossy().into_owned(), modified })
                })
                .collect()
        })
        .unwrap_or_default();
    links.sort_by_key(|key| std::cmp::Reverse(key.modified));
    let mut out = Vec::new();
    for key in links {
        if out.len() >= max {
            break;
        }
        if dismissed.contains(&key) {
            continue;
        }
        let Some(target) = target(Path::new(&key.link)) else { continue };
        if !target.is_file() {
            continue;
        }
        let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // SAFETY: item creation from a path that exists.
        let icon = unsafe { SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(&HSTRING::from(key.link.as_str()), None) }
            .ok()
            .and_then(|f| image(&f, icon_px));
        let when = (key.modified / 1_000_000_000) as i64;
        out.push(Recent { name, key, icon, when });
    }
    out
}

pub fn load_dismissals() -> Dismissals {
    let path = crate::log::dir().join("start-dismissed-recommendations.json");
    std::fs::read_to_string(path).ok().and_then(|s| Dismissals::from_json(&s)).unwrap_or_default()
}

pub fn save_dismissals(dismissed: &Dismissals) -> std::io::Result<()> {
    let dir = crate::log::dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("start-dismissed-recommendations.json");
    let pending = path.with_extension("tmp");
    std::fs::write(&pending, dismissed.to_json())?;
    if let Err(e) = std::fs::rename(&pending, &path) {
        let _ = std::fs::remove_file(pending);
        return Err(e);
    }
    Ok(())
}

fn target(lnk: &Path) -> Option<PathBuf> {
    // SAFETY: loads a shortcut and reads its target path into a local buffer.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        let w = HSTRING::from(lnk.to_string_lossy().as_ref());
        file.Load(PCWSTR(w.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; MAX_PATH as usize];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        (n > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
    }
}
