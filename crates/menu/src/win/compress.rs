//! `Compress to`: Explorer adds it from its own command store, no context menu handler brings it.
//! The commands are Windows' own, run on the selection.

use super::log;
use crate::model::{self, Entry, Kind};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Ole::IObjectWithSite;
use windows::Win32::System::SystemServices::SFGAO_FILESYSTEM;
use windows::Win32::UI::Shell::{ECF_SEPARATORBEFORE, ECS_ENABLED, IExplorerCommand, IShellItemArray, SIATTRIBFLAGS_AND};
use windows_core::{GUID, IUnknown, Interface, PWSTR, Result};

/// `CLSID_CompressToCommand` of Windows.UI.FileExplorer.dll, whose subcommands are the formats.
const COMPRESS_TO: GUID = GUID::from_u128(0x7AE6900F_6EB0_44A2_9CA1_DB2F7EF352AF);

/// The selection, with the command that compresses it.
pub struct Compress {
    items: IShellItemArray,
    command: IExplorerCommand,
}

fn text(title: Result<PWSTR>) -> String {
    let Ok(title) = title else { return String::new() };
    // SAFETY: the shell gives a string of its allocator, freed once read.
    unsafe {
        let text = title.to_string().unwrap_or_default();
        CoTaskMemFree(Some(title.0.cast_const().cast()));
        text
    }
}

impl Compress {
    /// None for what cannot be compressed, such as a drive or an item off the disk.
    pub fn of(items: &IShellItemArray) -> Option<Compress> {
        // SAFETY: shell queries on this STA.
        unsafe {
            if !items.GetAttributes(SIATTRIBFLAGS_AND, SFGAO_FILESYSTEM).ok()?.contains(SFGAO_FILESYSTEM) {
                return None;
            }
            let command: IExplorerCommand = CoCreateInstance(&COMPRESS_TO, None, CLSCTX_INPROC_SERVER).ok()?;
            let state = command.GetState(items, false).ok()?;
            (state == ECS_ENABLED.0 as u32).then(|| Compress { items: items.clone(), command })
        }
    }

    /// The row of the selection's menu.
    pub fn row(&self) -> Entry {
        // SAFETY: a shell query on this STA.
        let label = text(unsafe { self.command.GetTitle(&self.items) });
        Entry { kind: Kind::Submenu, label, glyph: Some('\u{F012}'), enabled: true, submenu: model::COMPRESS_MENU, ..Default::default() }
    }

    fn formats(&self) -> Vec<IExplorerCommand> {
        let mut found = Vec::new();
        // SAFETY: walks the subcommands one at a time into a local.
        unsafe {
            let Ok(all) = self.command.EnumSubCommands() else { return found };
            loop {
                let mut next = [None];
                if all.Next(&mut next, None).is_err() {
                    break;
                }
                let [Some(command)] = next else { break };
                found.push(command);
            }
        }
        found
    }

    /// The rows of its submenu.
    pub fn rows(&self) -> Vec<Entry> {
        let mut rows = Vec::new();
        for (id, command) in (model::COMPRESS_ID..).zip(self.formats()) {
            // SAFETY: shell queries on this STA.
            let (label, flags) = unsafe { (text(command.GetTitle(&self.items)), command.GetFlags().unwrap_or(0)) };
            if flags & ECF_SEPARATORBEFORE.0 as u32 != 0 {
                rows.push(Entry { kind: Kind::Separator, ..Default::default() });
            }
            rows.push(Entry { id, label, enabled: true, ..Default::default() });
        }
        rows
    }

    /// Runs a format by its place among them; the first is ZIP. `site` lets Windows select the new
    /// file in the view.
    pub fn run(&self, at: usize, site: Option<&IUnknown>) {
        let Some(command) = self.formats().into_iter().nth(at) else { return log::line(&format!("compress: no format {at}")) };
        // SAFETY: shell calls on this STA with live objects.
        let done = unsafe {
            let sited = command.cast::<IObjectWithSite>().ok().filter(|_| site.is_some());
            if let Some(sited) = &sited {
                let _ = sited.SetSite(site);
            }
            command.Invoke(&self.items, None)
        };
        log::line(&format!("compress {at}: {done:?}"));
    }
}
