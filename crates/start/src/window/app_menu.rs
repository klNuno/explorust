//! Combines Start's pin commands with the actions Windows supplies for an All apps row.

use super::{data, hide, popup, redraw, taskband_watch::Watch, with};
use crate::app_actions::{self, Action};
use crate::{apps, layout::Hit, log, scene::View, sources};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CMF_NORMAL, CMINVOKECOMMANDINFO, GCS_VERBW, IContextMenu, IShellFolder, SEE_MASK_NOASYNC,
    SHBindToParent, SHParseDisplayName,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemID, GetMenuState, GetMenuStringW,
    HMENU, MF_BYPOSITION, MF_DISABLED, MF_GRAYED, SW_SHOWNORMAL,
};
use windows_core::{HSTRING, PCSTR, PSTR, Result};

const FIRST_NATIVE: u32 = 100;
const LAST_NATIVE: u32 = 0x7fff;
const TASKBAR_FALLBACK: u32 = 4;

pub(super) fn show(hit: Hit, x: f32, y: f32) {
    let Some((hwnd, app, pinned, strings, all_apps, taskbar_pin_state)) = with(|s| {
        let index = match hit {
            Hit::Tile(i) => s.tile_app(i),
            Hit::Row(i) => s.row_app(i),
            _ => None,
        }?;
        let app = s.apps.get(index)?;
        let id = app.aumid.clone();
        let pinned = s.pins.iter().position(|p| p.eq_ignore_ascii_case(&id));
        let all_apps = s.view == View::AllApps;
        let taskbar_pin_state = app.taskbar.as_ref().filter(|_| all_apps).and_then(|pin| pin.is_pinned(&id));
        Some((s.hwnd, id, pinned, s.s, all_apps, taskbar_pin_state))
    })
    .flatten() else {
        return;
    };
    let mut items = match pinned {
        Some(0) => vec![(1, strings.unpin)],
        Some(_) => vec![(1, strings.unpin), (2, strings.to_front)],
        None => vec![(3, strings.pin)],
    };
    let native = all_apps
        .then(|| {
            native_actions(hwnd, &app).inspect_err(|error| {
                log::line(&format!("start AppsFolder menu: {app}: {error}"));
            })
        })
        .and_then(Result::ok);
    let actions = native.as_ref().map_or(&[][..], |menu| menu.actions.as_slice());
    let fallback = all_apps
        .then(|| {
            app_actions::taskbar_fallback(actions.iter().map(|&(_, action)| action), taskbar_pin_state)
        })
        .flatten();
    let fallback_label = fallback.map(|action| {
        let resource = match action {
            Action::PinTaskbar => r"@%SystemRoot%\System32\shell32.dll,-5386",
            Action::UnpinTaskbar => r"@%SystemRoot%\System32\shell32.dll,-5387",
            Action::Uninstall => unreachable!(),
        };
        sources::resolve(resource).unwrap_or_else(|| action.label(strings.french).to_owned())
    });
    if !actions.is_empty() || fallback_label.is_some() {
        items.push((0, ""));
        if let Some(label) = &fallback_label {
            items.push((TASKBAR_FALLBACK, label));
        }
        items.extend(
            actions.iter().map(|(id, action)| (*id, action.label(strings.french))),
        );
    }
    let id = popup(x, y, &items, false);
    if id == TASKBAR_FALLBACK && let Some(action) = fallback {
        if bus::taskbar_pin::send(hwnd, &app, action == Action::PinTaskbar) {
            log::line(&format!("start taskbar request {action:?}: {app}"));
            hide(false, "app action");
        } else {
            log::line(&format!("start taskbar request {action:?} failed: {app}"));
        }
        return;
    }
    if let Some(menu) = native
        && let Some(&(_, action)) = menu.actions.iter().find(|(command, _)| *command == id)
    {
        let watch = (action != Action::Uninstall).then(Watch::arm);
        match invoke(&menu.context, hwnd, id) {
            Ok(()) => {
                log::line(&format!("start app action {action:?}: {app}"));
                if let Some(watch) = watch {
                    watch.notify();
                }
                hide(false, "app action");
                data::request();
            }
            Err(error) => log::line(&format!("start app action {action:?} failed: {error}")),
        }
        return;
    }
    if (1..=3).contains(&id) {
        start_pin(id, app);
    }
}

fn start_pin(id: u32, app: String) {
    with(|s| {
        let before = s.pins.len();
        s.pins.retain(|p| !p.eq_ignore_ascii_case(&app));
        let change = match id {
            2 => {
                s.pins.insert(0, app.clone());
                "moved to front"
            }
            3 => {
                s.pins.push(app.clone());
                "pinned"
            }
            _ => "unpinned",
        };
        log::line(&format!(
            "pins: {change} {app} ({before} -> {})",
            s.pins.len()
        ));
        apps::save_pins(&s.pins);
        s.page = s.page.min(s.pages() - 1);
        s.dirty = true;
    });
    redraw();
}

struct Menu(HMENU);

struct NativeMenu {
    context: IContextMenu,
    _menu: Menu,
    actions: Vec<(u32, Action)>,
}

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: destroys the temporary menu and attached submenus on their owner thread.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

fn native_actions(owner: HWND, app: &str) -> Result<NativeMenu> {
    let mut pidl = std::ptr::null_mut();
    let path = HSTRING::from(format!("shell:AppsFolder\\{app}"));
    // SAFETY: the PIDL stays alive through GetUIObjectOf and is freed once we have the COM object.
    unsafe {
        SHParseDisplayName(&path, None, &mut pidl, 0, None)?;
        let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
        let context = SHBindToParent::<IShellFolder>(pidl, Some(&mut child))
            .and_then(|parent| parent.GetUIObjectOf::<IContextMenu>(owner, &[child], None));
        CoTaskMemFree(Some(pidl.cast()));
        let context = context?;
        let menu = Menu(CreatePopupMenu()?);
        context
            .QueryContextMenu(menu.0, 0, FIRST_NATIVE, LAST_NATIVE, CMF_NORMAL)
            .ok()?;
        let mut actions = Vec::new();
        for index in 0..GetMenuItemCount(Some(menu.0)) {
            let id = GetMenuItemID(menu.0, index);
            if !(FIRST_NATIVE..=LAST_NATIVE).contains(&id)
                || GetMenuState(menu.0, index as u32, MF_BYPOSITION) & (MF_DISABLED | MF_GRAYED).0
                    != 0
            {
                continue;
            }
            let mut verb = [0u16; 128];
            let mut label = [0u16; 128];
            let verb = if context
                .GetCommandString(
                    (id - FIRST_NATIVE) as usize,
                    GCS_VERBW,
                    None,
                    PSTR(verb.as_mut_ptr().cast()),
                    verb.len() as u32,
                )
                .is_ok()
            {
                let len = verb.iter().position(|&c| c == 0).unwrap_or(verb.len());
                String::from_utf16_lossy(&verb[..len])
            } else {
                String::new()
            };
            let len = GetMenuStringW(menu.0, index as u32, Some(&mut label), MF_BYPOSITION).max(0)
                as usize;
            let label = String::from_utf16_lossy(&label[..len]);
            if let Some(action) = app_actions::classify(&verb, &label)
                && !actions.iter().any(|&(_, known)| known == action)
            {
                actions.push((id, action));
            }
        }
        Ok(NativeMenu {
            context,
            _menu: menu,
            actions,
        })
    }
}

fn invoke(menu: &IContextMenu, hwnd: HWND, id: u32) -> Result<()> {
    let info = CMINVOKECOMMANDINFO {
        cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
        fMask: SEE_MASK_NOASYNC,
        hwnd,
        lpVerb: PCSTR((id - FIRST_NATIVE) as usize as *const u8),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: invokes the selected command by offset on the same context object that exposed it.
    unsafe { menu.InvokeCommand(&info) }
}
