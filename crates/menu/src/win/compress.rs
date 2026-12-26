//! `Compress to`: Explorer adds it from its own command store, no context menu handler brings it.
//! The commands are Windows' own (zipfldr.dll), run on the selection.

use super::log;
use crate::model::{self, Entry, Kind};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Ole::IObjectWithSite;
use windows::Win32::System::SystemServices::SFGAO_FILESYSTEM;
use windows::Win32::UI::Shell::{ECS_ENABLED, IExplorerCommand, IShellItemArray, SHLoadIndirectString, SIATTRIBFLAGS_AND};
use windows_core::{GUID, HSTRING, IUnknown, Interface};

/// The command and its name in Windows' resources, in Explorer's order.
const COMMANDS: [(GUID, &str); 4] = [
    (GUID::from_u128(0x9C07355E_C50A_45D2_B4A3_0A8235F8047F), "@zipfldr.dll,-10530"),
    (GUID::from_u128(0x21DEF7E5_832F_44D1_9109_E1161753B062), "@zipfldr.dll,-10532"),
    (GUID::from_u128(0x3DA1A190_B430_49F5_86BF_765D29F7B9F0), "@zipfldr.dll,-10534"),
    (GUID::from_u128(0x812EE37B_5065_4C14_B0D1_A2266454B0C1), "@zipfldr.dll,-10536"),
];
const TITLE: &str = "@Windows.UI.FileExplorer.dll,-51797";

fn command(at: usize) -> windows_core::Result<IExplorerCommand> {
    // SAFETY: creates a shell command object on this STA.
    unsafe { CoCreateInstance(&COMMANDS[at].0, None, CLSCTX_INPROC_SERVER) }
}

fn resource(name: &str) -> String {
    let mut text = [0u16; 160];
    // SAFETY: fills a local buffer.
    let read = unsafe { SHLoadIndirectString(&HSTRING::from(name), &mut text, None) };
    let end = text.iter().position(|&c| c == 0).unwrap_or(0);
    if read.is_ok() { String::from_utf16_lossy(&text[..end]) } else { String::new() }
}

/// Whether the items can be compressed: files and folders of the disk that the command takes.
pub fn takes(items: &IShellItemArray) -> bool {
    // SAFETY: shell queries on this STA.
    unsafe {
        items.GetAttributes(SIATTRIBFLAGS_AND, SFGAO_FILESYSTEM).is_ok_and(|found| found.contains(SFGAO_FILESYSTEM))
            && command(0).and_then(|command| command.GetState(items, false)).is_ok_and(|state| state == ECS_ENABLED.0 as u32)
    }
}

/// The row of a selection's menu.
pub fn row() -> Option<Entry> {
    let label = resource(TITLE);
    (!label.is_empty()).then(|| Entry {
        kind: Kind::Submenu,
        label,
        glyph: Some('\u{F012}'),
        enabled: true,
        submenu: model::COMPRESS_MENU,
        ..Default::default()
    })
}

/// The rows of its submenu.
pub fn rows() -> Vec<Entry> {
    let mut rows: Vec<Entry> = (model::COMPRESS_ID..).zip(COMMANDS)
        .map(|(id, (_, name))| Entry { id, label: resource(name), enabled: true, ..Default::default() })
        .collect();
    if let Some(at) = rows.len().checked_sub(1) {
        rows.insert(at, Entry { kind: Kind::Separator, ..Default::default() });
    }
    rows
}

/// What Explorer calls compressing the items to a ZIP file in its command bar, when it can.
pub fn zip_title(items: &IShellItemArray) -> Option<String> {
    // SAFETY: the title is the caller's to free.
    unsafe {
        let title = command(0).and_then(|command| command.GetTitle(items)).ok()?;
        let text = title.to_string().ok();
        CoTaskMemFree(Some(title.0.cast_const().cast()));
        text.filter(|text| !text.is_empty() && takes(items))
    }
}

/// Runs a command by its place in the submenu. `site` lets it select the new file in the view.
pub fn run(at: usize, items: &IShellItemArray, site: Option<&IUnknown>) {
    let done = command(at).and_then(|command| {
        // SAFETY: shell calls on this STA with live objects.
        unsafe {
            let sited = command.cast::<IObjectWithSite>().ok().filter(|_| site.is_some());
            if let Some(sited) = &sited {
                let _ = sited.SetSite(site);
            }
            let done = command.Invoke(items, None);
            if let Some(sited) = &sited {
                let _ = sited.SetSite(None);
            }
            done
        }
    });
    log::line(&format!("compress {at}: {done:?}"));
}
