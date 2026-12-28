//! Notification-area icon identities and promotion in the current user's registry.

use super::log;
use crate::tray::{Icon, Notify};
use crate::tray_commit::{self, Outcome, Store};
use crate::tray_order::{self, Orders};
use crate::{tray_drop, tray_key};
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
    /// Promotions of drops of icons whose stable id another live registration shares: held by
    /// the registration for this session, never stored (`tray_commit::persists`).
    local: HashMap<Registration, bool>,
    /// Keys of the icons beside the clock, then of those behind the chevron, in order, and a
    /// promotion in flight: the stored stable ids, and for this session the keys of icons without
    /// a unique one (`tray_drop::SESSION`, `tray_key`).
    stored: Orders,
}

impl Settings {
    pub fn new() -> Self {
        let read = |name: PCWSTR| string(HKEY_CURRENT_USER, PRIVATE, name);
        let value = HSTRING::from(crate::tray_order::VALUE);
        let stored = crate::tray_order::decode(
            read(PCWSTR(value.as_ptr())).as_deref(),
            read(w!("Order")).as_deref(),
            read(w!("OverflowOrder")).as_deref(),
        );
        Self {
            entries: entries(),
            live: HashMap::new(),
            local: HashMap::new(),
            stored,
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
        let resumed = tray_commit::resume(&self.stored, &stable);
        self.live.insert(
            registration,
            Identity {
                native: native.map(|e| e.id.clone()),
                stable: stable.clone(),
            },
        );
        if let Some(&local) = self.local.get(&registration) {
            return local;
        }
        // A drop cut short before its promotion was stored: finish it now.
        match resumed {
            Some(value) => self.resume(registration, &stable, value).unwrap_or(promoted),
            None => promoted,
        }
    }

    /// Stores the pending promotion of a drop cut short, then the orders without the mark; the
    /// promotion it leaves, `None` when it could not be stored (the mark stays for next time).
    fn resume(&mut self, registration: Registration, stable: &str, value: bool) -> Option<bool> {
        if !self.set_promoted_of(registration, value) {
            log::line("tray: the pending promotion of an interrupted drop could not be stored");
            return None;
        }
        // Only this icon's mark goes: the others wait for their own icons.
        let next = Orders { pending: tray_commit::without(&self.stored.pending, stable), ..self.stored.clone() };
        if write_text(PCWSTR(HSTRING::from(tray_order::VALUE).as_ptr()), &tray_order::encode(&next)) {
            self.stored = next;
        }
        log::line(&format!("tray: finished an interrupted drop (promoted {value})"));
        Some(value)
    }

    pub fn retain(&mut self, icons: &[Icon]) {
        self.live
            .retain(|key, _| icons.iter().any(|icon| Registration::icon(icon) == *key));
    }

    fn identity(&self, icon: &Icon) -> Option<&Identity> {
        self.live.get(&Registration::icon(icon))
    }

    /// The key that orders an icon: its stable id when no other live icon shares it, else a key
    /// for this session (`tray_key`).
    pub fn key(&self, icon: &Icon) -> String {
        let session = match Registration::icon(icon) {
            Registration::Guid(g) => format!("{}{}", tray_drop::SESSION, g.iter().map(|b| format!("{b:02x}")).collect::<String>()),
            Registration::Window(h, u) => format!("{}{h:#x}/{u}", tray_drop::SESSION),
        };
        let stable = self.identity(icon).map(|id| id.stable.as_str());
        let holders = stable.map_or(0, |s| self.live.values().filter(|o| o.stable == s).count());
        tray_key::order_key(stable, holders, session)
    }

    /// The place of an icon on the bar (`promoted`) or in the flyout, `usize::MAX` when it has
    /// none: one list for this session and the next, so an icon that comes back takes its place.
    pub fn order(&self, icon: &Icon, promoted: bool) -> usize {
        let list = if promoted { &self.stored.bar } else { &self.stored.overflow };
        tray_key::rank(list, &self.key(icon), self.identity(icon).map(|id| id.stable.as_str()))
    }

    /// Stores a drop of `icon`: the bar order (`visible`) and the flyout order (`overflow`) of
    /// the shown icons, and its new promotion when it changed area (`tray_commit`). The lists
    /// held here follow what the registry ended up with.
    pub fn save_drop(&mut self, icons: &[Icon], visible: &[usize], overflow: &[usize], icon: &Icon, promoted: Option<bool>) -> Outcome {
        let keys = |slots: &[usize]| -> Vec<String> { slots.iter().map(|&i| self.key(&icons[i])).collect() };
        let (bar, flyout) = (keys(visible), keys(overflow));
        let live: Vec<String> = icons.iter().map(|icon| self.key(icon)).collect();
        let mut next = self.stored.clone();
        // Session keys of icons gone for good (their window died) are dropped.
        for list in [&mut next.bar, &mut next.overflow] {
            list.retain(|k| !k.starts_with(tray_drop::SESSION) || live.contains(k));
        }
        tray_drop::merge(&mut next.bar, &mut next.overflow, bar, flyout);
        let promotion = promoted.map(|value| (self.key(icon), value));
        let old = self.stored.clone();
        let outcome = tray_commit::commit(&mut RegStore { settings: self, icon: Registration::icon(icon) }, &old, &next, promotion.clone());
        self.stored = tray_commit::after(&old, &next, promotion.as_ref(), &outcome);
        if let (Outcome::Saved, Some((key, value))) = (&outcome, &promotion)
            && !tray_commit::persists(key)
        {
            self.local.insert(Registration::icon(icon), *value);
            log::line("tray: the icon shares its id with another registration: its promotion holds for this session only");
        }
        outcome
    }

    fn set_promoted_of(&mut self, registration: Registration, value: bool) -> bool {
        let Some(id) = self.live.get(&registration) else {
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

/// The registry writes of a drop of one icon.
struct RegStore<'a> {
    settings: &'a mut Settings,
    icon: Registration,
}

impl Store for RegStore<'_> {
    fn write_orders(&mut self, text: &str) -> bool {
        write_text(PCWSTR(HSTRING::from(tray_order::VALUE).as_ptr()), text)
    }

    fn promote(&mut self, promoted: bool) -> bool {
        self.settings.set_promoted_of(self.icon, promoted)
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

pub(super) fn string(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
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

fn write_text(name: PCWSTR, text: &str) -> bool {
    let bytes: Vec<u8> = text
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
