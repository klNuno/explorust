//! Notification-area icon identities and promotion in the current user's registry.

use crate::tray::{Icon, Notify};
use std::collections::HashMap;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey,
    RegCreateKeyW, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW,
};
use windows::Win32::UI::Shell::{KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath};
use windows_core::{GUID, HSTRING, PCWSTR, PWSTR, w};

const SETTINGS: PCWSTR = w!(r"Control Panel\NotifyIconSettings");
const PRIVATE: PCWSTR = w!(r"Software\explorust\NotificationArea");
const PROMOTED: PCWSTR = w!("IsPromoted");

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Registration {
    Guid([u8; 16]),
    Window(isize, u32),
}

impl Registration {
    fn new(guid: Option<[u8; 16]>, hwnd: isize, uid: u32) -> Self {
        guid.map_or(Self::Window(hwnd, uid), Self::Guid)
    }

    pub fn icon(icon: &Icon) -> Self {
        Self::new(icon.guid, icon.hwnd, icon.uid)
    }

    fn notify(notify: &Notify) -> Self {
        Self::new(notify.guid, notify.hwnd, notify.uid)
    }
}

struct Entry {
    id: String,
    path: String,
    uid: Option<u32>,
    guid: Option<GUID>,
    promoted: bool,
}

struct Identity {
    native: Option<String>,
    stable: String,
}

pub struct Settings {
    entries: Vec<Entry>,
    live: HashMap<Registration, Identity>,
    /// Stable ids of the icons beside the clock, then of those behind the chevron, in order.
    order: Vec<String>,
    overflow_order: Vec<String>,
}

impl Settings {
    pub fn new() -> Self {
        Self {
            entries: entries(),
            live: HashMap::new(),
            order: read_order(w!("Order")),
            overflow_order: read_order(w!("OverflowOrder")),
        }
    }

    pub fn register(&mut self, n: &Notify, path: Option<&str>) -> bool {
        let registration = Registration::notify(n);
        let path = path.map(str::to_lowercase);
        let guid = n.guid.map(win_guid);
        if entry(&self.entries, guid, path.as_deref(), n.uid).is_none() {
            self.entries = entries();
        }
        let native = entry(&self.entries, guid, path.as_deref(), n.uid);
        let stable = match guid {
            Some(guid) => format!("{guid:?}"),
            None => match path {
                Some(path) => format!("{}:{path}", n.uid),
                None => return native.is_some_and(|e| e.promoted),
            },
        };
        let promoted = native.map_or_else(
            || {
                dword(
                    HKEY_CURRENT_USER,
                    PRIVATE,
                    PCWSTR(HSTRING::from(&stable).as_ptr()),
                )
                .unwrap_or(0)
                    != 0
            },
            |e| e.promoted,
        );
        self.live.insert(
            registration,
            Identity {
                native: native.map(|e| e.id.clone()),
                stable,
            },
        );
        promoted
    }

    pub fn retain(&mut self, icons: &[Icon]) {
        self.live
            .retain(|key, _| icons.iter().any(|icon| Registration::icon(icon) == *key));
    }

    fn identity(&self, icon: &Icon) -> Option<&Identity> {
        self.live.get(&Registration::icon(icon))
    }

    /// The stored place of an icon on the bar (`promoted`) or in the flyout, `usize::MAX` when
    /// it has none.
    pub fn order(&self, icon: &Icon, promoted: bool) -> usize {
        let list = if promoted { &self.order } else { &self.overflow_order };
        self.identity(icon)
            .and_then(|id| list.iter().position(|key| key == &id.stable))
            .unwrap_or(usize::MAX)
    }

    /// Stores the bar order (`visible`) and the flyout order (`overflow`) of the shown icons.
    pub fn save_order(&mut self, icons: &[Icon], visible: &[usize], overflow: &[usize]) {
        let ids = |slots: &[usize]| -> Vec<String> {
            slots.iter().filter_map(|&i| self.identity(&icons[i]).map(|id| id.stable.clone())).collect()
        };
        let (bar, flyout) = (ids(visible), ids(overflow));
        crate::tray_drop::merge(&mut self.order, &mut self.overflow_order, bar, flyout);
        if !write_order(w!("Order"), &self.order) || !write_order(w!("OverflowOrder"), &self.overflow_order) {
            super::log::line("tray: could not save notification icon order");
        }
    }

    pub fn set_promoted(&mut self, icon: &Icon, value: bool) -> bool {
        let Some(id) = self.live.get(&Registration::icon(icon)) else {
            return false;
        };
        let v = u32::from(value).to_le_bytes();
        let ok = match &id.native {
            Some(id) => {
                let path = HSTRING::from(format!(r"Control Panel\NotifyIconSettings\{id}"));
                set_value(PCWSTR(path.as_ptr()), PROMOTED, REG_DWORD.0, &v, false)
            }
            None => {
                let name = HSTRING::from(&id.stable);
                set_value(PRIVATE, PCWSTR(name.as_ptr()), REG_DWORD.0, &v, true)
            }
        };
        if ok
            && let Some(id) = &id.native
            && let Some(e) = self.entries.iter_mut().find(|e| e.id == *id)
        {
            e.promoted = value;
        }
        ok
    }
}

fn entry<'a>(
    entries: &'a [Entry],
    guid: Option<GUID>,
    path: Option<&str>,
    uid: u32,
) -> Option<&'a Entry> {
    entries.iter().find(|e| match guid {
        Some(guid) => e.guid == Some(guid),
        None => e.guid.is_none() && e.uid == Some(uid) && path == Some(e.path.as_str()),
    })
}

fn win_guid(bytes: [u8; 16]) -> GUID {
    GUID::from_values(
        u32::from_le_bytes(bytes[..4].try_into().unwrap()),
        u16::from_le_bytes(bytes[4..6].try_into().unwrap()),
        u16::from_le_bytes(bytes[6..8].try_into().unwrap()),
        bytes[8..].try_into().unwrap(),
    )
}

fn entries() -> Vec<Entry> {
    let mut out = Vec::new();
    // SAFETY: read local registry values and close our open key.
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, SETTINGS, Some(0), KEY_READ, &mut root).is_err() {
            return out;
        }
        for i in 0.. {
            let mut name = [0u16; 64];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(
                root,
                i,
                Some(PWSTR(name.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            let sub = PCWSTR(name.as_ptr());
            let guid = string(root, sub, w!("IconGuid"))
                .and_then(|s| GUID::try_from(s.trim_matches(['{', '}'])).ok());
            let path = string(root, sub, w!("ExecutablePath"))
                .map_or_else(String::new, |p| expand_path(&p));
            out.push(Entry {
                id: String::from_utf16_lossy(&name[..len as usize]),
                path,
                uid: dword(root, sub, w!("UID")),
                guid,
                promoted: dword(root, sub, PROMOTED).unwrap_or(0) != 0,
            });
        }
        let _ = RegCloseKey(root);
    }
    out
}

fn expand_path(path: &str) -> String {
    let Some((folder, suffix)) = path.strip_prefix('{').and_then(|p| p.split_once("}\\")) else {
        return path.to_lowercase();
    };
    let Ok(folder) = GUID::try_from(folder) else {
        return path.to_lowercase();
    };
    // SAFETY: the known-folder string is COM-allocated on success; copy then release it.
    unsafe {
        let Ok(ptr) = SHGetKnownFolderPath(&folder, KF_FLAG_DONT_VERIFY, None) else {
            return path.to_lowercase();
        };
        let base = ptr.to_string().unwrap_or_default();
        CoTaskMemFree(Some(ptr.0.cast()));
        format!(r"{base}\{suffix}").to_lowercase()
    }
}

fn string(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
    // SAFETY: registry buffers have the size returned by the first call.
    unsafe {
        let mut bytes = 0;
        RegGetValueW(root, key, name, RRF_RT_REG_SZ, None, None, Some(&mut bytes))
            .ok()
            .ok()?;
        let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
        RegGetValueW(
            root,
            key,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()
        .ok()?;
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

fn dword(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4;
    let result = unsafe {
        RegGetValueW(
            root,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    result.is_ok().then_some(value)
}

fn set_value(key: PCWSTR, name: PCWSTR, kind: u32, data: &[u8], create: bool) -> bool {
    // SAFETY: fixed per-user keys and a buffer valid for the duration of the call.
    unsafe {
        if create {
            let mut h = HKEY::default();
            if RegCreateKeyW(HKEY_CURRENT_USER, key, &mut h).is_err() {
                return false;
            }
            let _ = RegCloseKey(h);
        }
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            kind,
            Some(data.as_ptr().cast()),
            data.len() as u32,
        )
        .is_ok()
    }
}

fn read_order(name: PCWSTR) -> Vec<String> {
    string(HKEY_CURRENT_USER, PRIVATE, name)
        .map_or_else(Vec::new, |s| s.lines().map(str::to_owned).collect())
}

fn write_order(name: PCWSTR, order: &[String]) -> bool {
    let bytes: Vec<u8> = order
        .join("\n")
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    set_value(
        PRIVATE,
        name,
        windows::Win32::System::Registry::REG_SZ.0,
        &bytes,
        true,
    )
}
