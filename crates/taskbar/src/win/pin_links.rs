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
    pub fn create(app: Option<&IShellItem2>, target: Option<&str>) -> Option<(Vec<u8>, Self)> {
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
        let pidl = items::parse_pidl(pending.0.as_ref()?.to_str()?)?;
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
