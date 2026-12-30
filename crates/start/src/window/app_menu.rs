//! Combines Start's pin commands with the actions Windows supplies for an app.

use super::{data, flyout, hide, redraw, taskband_watch::Watch, with};
use crate::app_actions::{self, Action};
use crate::layout::{Hit, flyout::At};
use crate::scene::{Choice, GLYPH_PIN, GLYPH_UNPIN};
use crate::{apps, log, sources};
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
const UNPIN: u32 = 1;
const TO_FRONT: u32 = 2;
const PIN: u32 = 3;
const TASKBAR_FALLBACK: u32 = 4;
const GLYPH_TO_FRONT: &str = "\u{E898}";

pub(super) fn show(hit: Hit, x: f32, y: f32, keyboard: bool) {
    let Some((hwnd, app, pinned, strings, taskbar_pin_state)) = with(|s| {
        let index = match hit {
            Hit::Tile(i) => s.tile_app(i),
            Hit::Row(i) => s.row_app(i),
            _ => None,
        }?;
        let app = s.apps.get(index)?;
        let id = app.aumid.clone();
        let pinned = s.pins.iter().position(|p| p.eq_ignore_ascii_case(&id));
        let taskbar_pin_state = app.taskbar.as_ref().and_then(|pin| pin.is_pinned(&id));
        Some((s.hwnd, id, pinned, s.s, taskbar_pin_state))
    })
    .flatten() else {
        return;
    };
    let mut choices = match pinned {
        None => vec![Choice::new(PIN, GLYPH_PIN, strings.pin)],
        Some(_) => vec![Choice::new(UNPIN, GLYPH_UNPIN, strings.unpin)],
    };
    if pinned.is_some_and(|at| at > 0) {
        choices.push(Choice::new(TO_FRONT, GLYPH_TO_FRONT, strings.to_front));
    }
    let own = choices.len();
    let native = native_actions(hwnd, &app)
        .inspect_err(|error| log::line(&format!("start AppsFolder menu: {app}: {error}")))
        .ok();
    let actions = native.as_ref().map_or(&[][..], |menu| menu.actions.as_slice());
    let fallback = app_actions::taskbar_fallback(actions.iter().map(|&(_, action)| action), taskbar_pin_state);
    if let Some(action) = fallback {
        let resource = match action {
            Action::PinTaskbar => r"@%SystemRoot%\System32\shell32.dll,-5386",
            Action::UnpinTaskbar => r"@%SystemRoot%\System32\shell32.dll,-5387",
            Action::Uninstall => unreachable!(),
        };
        let name = sources::resolve(resource).unwrap_or_else(|| action.label(strings.french).to_owned());
        choices.push(Choice::new(TASKBAR_FALLBACK, action.glyph(), name));
    }
    choices.extend(actions.iter().map(|&(id, action)| Choice::new(id, action.glyph(), action.label(strings.french))));
    if let Some(first) = choices.get_mut(own) {
        first.apart = true;
    }
    flyout::open(At::Point(x, y), choices, keyboard, move |id| match id {
        UNPIN | TO_FRONT | PIN => start_pin(id, app),
        TASKBAR_FALLBACK => {
            if let Some(action) = fallback {
                pin_to_taskbar(hwnd, &app, action);
            }
        }
        _ => {
            if let Some(menu) = native {
                run_native(hwnd, &app, &menu, id);
            }
        }
    });
}

fn pin_to_taskbar(hwnd: HWND, app: &str, action: Action) {
    if bus::taskbar_pin::send(hwnd, app, action == Action::PinTaskbar) {
        log::line(&format!("start taskbar request {action:?}: {app}"));
        hide(false, "app action");
    } else {
        log::line(&format!("start taskbar request {action:?} failed: {app}"));
    }
}

fn run_native(hwnd: HWND, app: &str, menu: &NativeMenu, id: u32) {
    let Some(&(_, action)) = menu.actions.iter().find(|(command, _)| *command == id) else { return };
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
}

fn start_pin(id: u32, app: String) {
    let pins = with(|s| {
        let highlighted = s.highlighted_app();
        let before = s.pins.len();
        s.pins.retain(|p| !p.eq_ignore_ascii_case(&app));
        let change = match id {
            TO_FRONT => {
                s.pins.insert(0, app.clone());
                "moved to front"
            }
            PIN => {
                s.pins.push(app.clone());
                "pinned"
            }
            _ => "unpinned",
        };
        log::line(&format!(
            "pins: {change} {app} ({before} -> {})",
            s.pins.len()
        ));
        s.highlight_again(highlighted);
        s.pins.clone()
    });
    if let Some(pins) = pins {
        super::search::background("save pins", move || {
            apps::save_pins(&pins);
            Ok(())
        });
    }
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
