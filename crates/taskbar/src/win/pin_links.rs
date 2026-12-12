//! Shell Links used by Taskband, and backing shortcuts for desktop pins.

use shelldata::items;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use windows::Win32::Storage::EnhancedStorage::PKEY_Link_Arguments;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistStream, STATFLAG_NONAME,
    STREAM_SEEK_SET,
};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::UI::Shell::{
    IShellItem2, IShellLinkDataList, IShellLinkW, SHCreateMemStream, SIGDN_FILESYSPATH,
    SIGDN_NORMALDISPLAY, SLDF_ALLOW_LINK_TO_LINK, ShellLink,
};
use windows_core::{HSTRING, Interface, PWSTR, Result};

pub(super) fn resolve_link(pidl: &[u8]) -> Option<Vec<u8>> {
    let link: IShellLinkW = shell_link().ok()?;
    let flags: IShellLinkDataList = link.cast().ok()?;
    // SAFETY: this PIDL was parsed by the shell or validated by the Taskband decoder.
    // Allow a link to the backing shortcut itself, as Explorer does in FavoritesResolve.
    unsafe {
        flags.SetFlags(flags.GetFlags().ok()? | SLDF_ALLOW_LINK_TO_LINK.0 as u32).ok()?;
        link.SetIDList(pidl.as_ptr().cast()).ok()?;
    }
    link_bytes(&link)
}

fn shell_link() -> Result<IShellLinkW> {
    // SAFETY: this thread has a COM apartment.
    unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
}

fn link_bytes(link: &IShellLinkW) -> Option<Vec<u8>> {
    let persistence: IPersistStream = link.cast().ok()?;
    // SAFETY: COM stream and local output buffers stay alive through the calls.
    unsafe {
        let stream = SHCreateMemStream(None)?;
        persistence.Save(&stream, false).ok()?;
        let mut stat = Default::default();
        stream.Stat(&mut stat, STATFLAG_NONAME).ok()?;
        let mut bytes = vec![0; usize::try_from(stat.cbSize).ok()?];
        let len = u32::try_from(bytes.len()).ok()?;
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut read = 0;
        stream.Read(bytes.as_mut_ptr().cast(), len, Some(&mut read)).ok().ok()?;
        (read == len).then_some(bytes)
    }
}

pub(super) struct PendingShortcut(Option<PathBuf>);

impl PendingShortcut {
    pub fn create(app: Option<&IShellItem2>, id: &str, target: Option<&str>) -> Option<(Vec<u8>, Self)> {
        let source = app
            .and_then(|item| take(unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }))
            .filter(|path| path.to_ascii_lowercase().ends_with(".lnk") && Path::new(path).is_file());
        let name = app
            .and_then(|item| take(unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }))
            .or_else(|| {
                let path = Path::new(target?);
                Some(path.file_stem()?.to_str()?.to_owned())
            })?;
        let directory = items::local_pin_directory()?;
        fs::create_dir_all(&directory).ok()?;
        let (pending, mut file) = Self::reserve(&directory, &name)?;
        if let Some(source) = source {
            io::copy(&mut File::open(source).ok()?, &mut file).ok()?;
        } else {
            let link = shell_link().ok()?;
            let target = target.filter(|path| Path::new(path).is_absolute())?;
            // SAFETY: writes the target and arguments to a new Shell Link on this COM apartment.
            unsafe {
                link.SetPath(&HSTRING::from(target)).ok()?;
                if let Some(arguments) = app.and_then(|item| take(item.GetString(&PKEY_Link_Arguments))) {
                    link.SetArguments(&HSTRING::from(arguments)).ok()?;
                }
            }
            file.write_all(&link_bytes(&link)?).ok()?;
        }
        file.sync_all().ok()?;
        drop(file);
        let pidl = shortcut_pidl(pending.0.as_ref()?, id)?;
        Some((pidl, pending))
    }

    fn reserve(directory: &Path, name: &str) -> Option<(Self, File)> {
        let clean = name.replace(['<', '>', ':', '"', '/', '\\', '|', '?', '*'], "_");
        let stem: String = clean.chars().filter(|c| !c.is_control()).take(100).collect();
        let stem = stem.trim_matches([' ', '.']);
        let stem = if stem.is_empty() { "App" } else { stem };
        for n in 1..=100 {
            let name = if n == 1 { format!("{stem}.lnk") } else { format!("{stem} ({n}).lnk") };
            let path = directory.join(name);
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => return Some((Self(Some(path)), file)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) if n == 1 && e.raw_os_error() == Some(123) => {}
                Err(_) => return None,
            }
        }
        None
    }

    pub fn keep(mut self) {
        self.0 = None;
    }
}

fn shortcut_pidl(path: &Path, id: &str) -> Option<Vec<u8>> {
    let (mut parent, mut child) = items::LocalPinFolder::taskbar()?.parse_shortcut(path.file_name()?)?;
    // A TaskBar shortcut contributes one SHITEMID. Each extension points back to the
    // first extension, BEEF0004, using the offset at the end of the filesystem item.
    let size = child.len().checked_sub(2)?;
    if usize::from(u16::from_le_bytes(child.get(..2)?.try_into().ok()?)) != size {
        return None;
    }
    child.truncate(size);
    let first_extension = u16::from_le_bytes(child.get(size.checked_sub(2)?..)?.try_into().ok()?);
    let offset = usize::from(first_extension);
    if child.get(offset + 4..offset + 8)? != b"\x04\x00\xef\xbe" {
        return None;
    }

    // SAFETY: reads the current time without accessing any caller memory.
    let pinned = unsafe { GetSystemTimeAsFileTime() };
    let time = (u64::from(pinned.dwHighDateTime) << 32) | u64::from(pinned.dwLowDateTime);
    append_extension(&mut child, 0x002b, first_extension, &time.to_le_bytes())?;
    // A window without an AUMID is grouped by its executable path.
    if !id.is_empty() && !Path::new(id).is_absolute() {
        append_string_extension(&mut child, 0x001d, first_extension, id)?;
    }
    append_string_extension(&mut child, 0x001e, first_extension, "UserPinned")?;
    let size = u16::try_from(child.len()).ok()?;
    child[..2].copy_from_slice(&size.to_le_bytes());

    parent.truncate(parent.len().checked_sub(2)?);
    parent.extend_from_slice(&child);
    parent.extend_from_slice(&[0, 0]);
    Some(parent)
}

fn append_string_extension(child: &mut Vec<u8>, kind: u16, first: u16, text: &str) -> Option<()> {
    let data: Vec<u8> = [2].into_iter().chain(text.encode_utf16()).chain([0]).flat_map(u16::to_le_bytes).collect();
    append_extension(child, kind, first, &data)
}

fn append_extension(child: &mut Vec<u8>, kind: u16, first: u16, data: &[u8]) -> Option<()> {
    let size = u16::try_from(data.len() + 10).ok()?;
    for field in [size, 0, kind, 0xbeef] {
        child.extend_from_slice(&field.to_le_bytes());
    }
    child.extend_from_slice(data);
    child.extend_from_slice(&first.to_le_bytes());
    Some(())
}

impl Drop for PendingShortcut {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

fn take(value: Result<PWSTR>) -> Option<String> {
    let value = value.ok()?;
    if value.is_null() {
        return None;
    }
    // SAFETY: shell item names use the COM allocator.
    unsafe {
        let name = value.to_string().ok();
        CoTaskMemFree(Some(value.0.cast()));
        name.filter(|name| !name.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

    #[test]
    fn desktop_pin_uses_explorers_character_map_format() {
        const ID: &str = r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\charmap.exe";
        // Stable bytes from Explorer's Character Map pin on Windows 11. The remaining fields
        // include file times, filesystem IDs, and offsets into the variable shortcut name.
        const USER_PINNED_ROOT: [u8; 18] = [
            0x1f, 0x80, 0xc8, 0x27, 0x34, 0x1f, 0x10, 0x5c, 0x10, 0x42, 0xaa, 0x03,
            0x2e, 0xe4, 0x52, 0x87, 0xd6, 0x68,
        ];
        let extension = |prefix: &[u8], text: &str| {
            prefix.iter().copied().chain(
                text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes)
            ).collect::<Vec<u8>>()
        };
        let app_id = extension(b"\x72\0\0\0\x1d\0\xef\xbe\x02\0", ID);
        let origin = extension(b"\x22\0\0\0\x1e\0\xef\xbe\x02\0", "UserPinned");

        // SAFETY: this test runs on its own thread and all COM objects are local to it.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }
        let _apartment = Apartment;
        // A service account may have no AppsFolder entry for Character Map. Exercise
        // the same pin format through the path-based shortcut in that case.
        let item = items::apps_folder_item(ID).map(|app| app.cast::<IShellItem2>().unwrap());
        let target = match &item {
            Some(app) => items::link_target(app).unwrap(),
            None => format!(r"{}\System32\charmap.exe", std::env::var("SystemRoot").unwrap()).to_ascii_lowercase(),
        };
        let (favorite, shortcut) = PendingShortcut::create(item.as_ref(), ID, Some(&target)).unwrap();
        let path = shortcut.0.as_ref().unwrap();
        let folder = items::LocalPinFolder::taskbar().unwrap();
        assert!(folder.contains(&favorite));
        assert!(folder.contains(&items::parse_pidl(path.to_str().unwrap()).unwrap()));
        let pin = items::resolve_pin(favorite.clone()).unwrap();
        assert_eq!(pin.target.as_deref(), Some(target.as_str()));
        assert_eq!(items::local_shortcut(&favorite).unwrap().path, path.to_str().unwrap());
        let resolve = resolve_link(&favorite).unwrap();
        let flags = u32::from_le_bytes(resolve[20..24].try_into().unwrap());
        assert_eq!(flags & 0x0080_0003, 0x0080_0003);
        let size = usize::from(u16::from_le_bytes(resolve[76..78].try_into().unwrap()));
        for pidl in [&favorite[..], &resolve[78..78 + size]] {
            assert_eq!(pidl[2..20], USER_PINNED_ROOT);
            assert!(pidl.windows(app_id.len()).any(|bytes| bytes == app_id));
            assert!(pidl.windows(origin.len()).any(|bytes| bytes == origin));
        }
    }
}
