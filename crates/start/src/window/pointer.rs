//! Keeps the target pressed by the pointer across asynchronous list updates.

use super::{activate, with};
use crate::layout::Hit;
use crate::scene::{Act, RecKind, Start, View};
use crate::search::{self, Kind, Row};
use std::cell::RefCell;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture};

#[derive(PartialEq, Eq)]
enum Item {
    Control,
    App(String),
    Recent(RecKind),
    Result(Kind, String, Act),
    Page(usize),
}

type Target = (View, Hit, Item);

thread_local! {
    static PRESSED: RefCell<Option<Target>> = const { RefCell::new(None) };
}

fn result(s: &Start, hit: search::Hit, action: Act) -> Option<Item> {
    let id = match hit.kind {
        Kind::App => &s.apps.get(hit.index)?.aumid,
        Kind::Setting => &s.settings.get(hit.index)?.link,
        Kind::File | Kind::Folder => &s.found.files.get(hit.index)?.path,
        Kind::Calc => &s.found.calc.as_ref()?.0,
    };
    Some(Item::Result(hit.kind, id.clone(), action))
}

fn target(s: &Start, x: f32, y: f32) -> Option<Target> {
    if !s.shown {
        return None;
    }
    let hit = s.hit(x, y);
    let item = match hit {
        Hit::None | Hit::Search => return None,
        Hit::Tile(i) => Item::App(s.apps.get(s.tile_app(i)?)?.aumid.clone()),
        Hit::Row(i) if s.view == View::Search => {
            let Row::Item(found) = *s.found.rows.get(i)? else {
                return None;
            };
            result(s, found, s.actions_of(found).first().copied()?)?
        }
        Hit::Row(i) => Item::App(s.apps.get(s.row_app(i)?)?.aumid.clone()),
        Hit::Rec(i) => Item::Recent(s.recs.get(i)?.kind.clone()),
        Hit::Action(i) => result(s, s.selected()?, *s.actions().get(i)?)?,
        Hit::PageDot(_) => Item::Page(s.pages()),
        _ => Item::Control,
    };
    Some((s.view, hit, item))
}

pub(super) fn press(hwnd: HWND, x: f32, y: f32) {
    let pressed = with(|s| target(s, x, y)).flatten();
    if PRESSED.with(|p| {
        let capture = pressed.is_some();
        p.replace(pressed);
        capture
    }) {
        // SAFETY: captures primary-button movement for the Start window on this thread.
        unsafe { SetCapture(hwnd) };
    }
}

pub(super) fn release(x: f32, y: f32) {
    let pressed = PRESSED.with(|p| p.take());
    let release = with(|s| target(s, x, y)).flatten();
    let hit = release.as_ref().map(|(_, hit, _)| *hit);
    cancel(super::menu_hwnd());
    if crate::pointer::completes(pressed, release)
        && let Some(hit) = hit
    {
        activate(hit);
    }
}

pub(super) fn lost_capture() {
    PRESSED.with(|p| p.take());
}

pub(super) fn cancel(hwnd: HWND) {
    lost_capture();
    // SAFETY: releases only Start's own capture.
    unsafe {
        if !hwnd.is_invalid() && GetCapture() == hwnd {
            let _ = ReleaseCapture();
        }
    }
}
